//! HTTP plumbing for Drive: auth header, retry with exponential backoff
//! (429, 5xx, rate-limit 403s, network errors), Retry-After, and a single
//! forced token refresh on 401.

use super::auth::GoogleAuth;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum DriveError {
    #[error("network unavailable: {0}")]
    Network(String),
    #[error("authentication required: {0}")]
    AuthRequired(String),
    #[error("rate limited by Google Drive: {0}")]
    RateLimited(String),
    #[error("Google Drive server error {0}: {1}")]
    Server(u16, String),
    #[error("not found")]
    NotFound,
    #[error("already exists")]
    AlreadyExists,
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("change token expired")]
    InvalidPageToken,
    #[error("Google Drive API error {0}: {1}")]
    Api(u16, String),
    #[error("{0}")]
    Other(String),
}

impl DriveError {
    /// Errors that a later retry may fix (offline, throttled, server busy).
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            DriveError::Network(_) | DriveError::RateLimited(_) | DriveError::Server(..)
        )
    }
    pub fn is_offline(&self) -> bool {
        matches!(self, DriveError::Network(_))
    }
}

#[derive(Clone, Debug)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub request_timeout: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay: Duration::from_millis(1000),
            max_delay: Duration::from_secs(32),
            request_timeout: Duration::from_secs(60),
        }
    }
}

impl RetryPolicy {
    /// Fast policy for tests.
    pub fn fast() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(40),
            request_timeout: Duration::from_secs(10),
        }
    }

    pub fn delay(&self, attempt: u32) -> Duration {
        let exp = self.base_delay.saturating_mul(1u32 << attempt.min(16));
        let capped = exp.min(self.max_delay);
        // Up to 25% jitter, derived from a random uuid.
        let r = (uuid::Uuid::new_v4().as_u128() % 1000) as f64 / 1000.0;
        capped.mul_f64(1.0 + 0.25 * r)
    }
}

#[derive(Deserialize)]
struct ApiErrorBody {
    error: ApiError,
}
#[derive(Deserialize)]
struct ApiError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ApiErrorItem>,
}
#[derive(Deserialize)]
struct ApiErrorItem {
    #[serde(default)]
    reason: String,
}

pub struct DriveClient {
    pub(crate) http: reqwest::Client,
    pub(crate) api_base: String,
    pub(crate) auth: Arc<GoogleAuth>,
    pub(crate) retry: RetryPolicy,
}

impl DriveClient {
    pub fn new(
        http: reqwest::Client,
        api_base: &str,
        auth: Arc<GoogleAuth>,
        retry: RetryPolicy,
    ) -> Self {
        Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            auth,
            retry,
        }
    }

    pub fn auth(&self) -> &Arc<GoogleAuth> {
        &self.auth
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path)
    }

    /// Send a request built by `build`, retrying transient failures.
    pub(crate) async fn send(
        &self,
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, DriveError> {
        let mut refreshed = false;
        let mut attempt = 0u32;
        loop {
            let token = self.auth.access_token(false).await?;
            let result = build(&self.http)
                .bearer_auth(&token)
                .timeout(self.retry.request_timeout)
                .send()
                .await;
            let err = match result {
                Ok(resp) if resp.status().is_success() => return Ok(resp),
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs);
                    let body = resp.text().await.unwrap_or_default();
                    let parsed: Option<ApiErrorBody> = serde_json::from_str(&body).ok();
                    let message = parsed
                        .as_ref()
                        .map(|b| b.error.message.clone())
                        .unwrap_or_else(|| body.chars().take(300).collect());
                    let reasons: Vec<String> = parsed
                        .map(|b| b.error.errors.into_iter().map(|e| e.reason).collect())
                        .unwrap_or_default();
                    match status {
                        401 => {
                            if !refreshed {
                                refreshed = true;
                                self.auth.access_token(true).await?;
                                continue;
                            }
                            return Err(DriveError::AuthRequired(message));
                        }
                        403 if reasons
                            .iter()
                            .any(|r| r == "rateLimitExceeded" || r == "userRateLimitExceeded") =>
                        {
                            (DriveError::RateLimited(message), retry_after)
                        }
                        403 => return Err(DriveError::Forbidden(message)),
                        404 => return Err(DriveError::NotFound),
                        409 => return Err(DriveError::AlreadyExists),
                        410 => return Err(DriveError::InvalidPageToken),
                        400 if message.to_ascii_lowercase().contains("pagetoken")
                            || message.to_ascii_lowercase().contains("page token") =>
                        {
                            return Err(DriveError::InvalidPageToken);
                        }
                        429 => (DriveError::RateLimited(message), retry_after),
                        500..=599 => (DriveError::Server(status, message), retry_after),
                        _ => return Err(DriveError::Api(status, message)),
                    }
                }
                Err(e) => (DriveError::Network(e.to_string()), None),
            };
            let (err, retry_after) = err;
            attempt += 1;
            if attempt >= self.retry.max_attempts {
                return Err(err);
            }
            let delay = retry_after
                .map(|d| d.min(self.retry.max_delay))
                .unwrap_or_else(|| self.retry.delay(attempt - 1));
            log::debug!("drive request failed ({err}); retry {attempt} in {delay:?}");
            tokio::time::sleep(delay).await;
        }
    }

    pub(crate) async fn json<T: serde::de::DeserializeOwned>(
        &self,
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<T, DriveError> {
        let resp = self.send(build).await?;
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| DriveError::Network(e.to_string()))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| DriveError::Other(format!("bad JSON from Drive: {e}")))
    }
}
