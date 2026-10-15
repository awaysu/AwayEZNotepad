//! OAuth 2.0 for installed apps: Authorization Code flow with PKCE (S256),
//! `state` verification and a loopback (127.0.0.1) redirect, using the
//! system browser. The app never sees the user's Google password.
//!
//! Access tokens live only in memory; the refresh token is handed to the
//! caller for storage in the OS credential store (see `token_store`).

use super::client::DriveError;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
pub struct OAuthConfig {
    pub client_id: String,
    /// Desktop clients have a "secret" that is not confidential; may be empty.
    pub client_secret: Option<String>,
    pub auth_url: String,
    pub token_url: String,
    pub revoke_url: String,
    pub scope: String,
}

impl OAuthConfig {
    pub fn google(client_id: String, client_secret: Option<String>, scope: &str) -> Self {
        Self {
            client_id,
            client_secret,
            auth_url: super::GOOGLE_AUTH_URL.into(),
            token_url: super::GOOGLE_TOKEN_URL.into(),
            revoke_url: super::GOOGLE_REVOKE_URL.into(),
            scope: scope.into(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthErrorBody {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

struct TokenState {
    access_token: Option<String>,
    expires_at: Instant,
    refresh_token: String,
}

type RefreshTokenSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Holds the refresh token and hands out (auto-refreshed) access tokens.
pub struct GoogleAuth {
    cfg: OAuthConfig,
    http: reqwest::Client,
    state: Mutex<TokenState>,
    on_rotated: Option<RefreshTokenSink>,
}

impl GoogleAuth {
    pub fn new(cfg: OAuthConfig, http: reqwest::Client, refresh_token: String) -> Self {
        Self {
            cfg,
            http,
            state: Mutex::new(TokenState {
                access_token: None,
                expires_at: Instant::now(),
                refresh_token,
            }),
            on_rotated: None,
        }
    }

    /// Seed with an access token obtained during sign-in.
    pub async fn seed_access_token(&self, token: String, expires_in: Option<u64>) {
        let mut st = self.state.lock().await;
        st.access_token = Some(token);
        st.expires_at = Instant::now() + Duration::from_secs(expires_in.unwrap_or(3600));
    }

    /// Called when Google returns a new refresh token (rare rotation).
    pub fn on_refresh_token_rotated(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_rotated = Some(Arc::new(f));
        self
    }

    /// A valid access token; refreshes when missing, expiring within 60 s,
    /// or when `force` is set (after a 401).
    pub async fn access_token(&self, force: bool) -> Result<String, DriveError> {
        let mut st = self.state.lock().await;
        if !force
            && let Some(t) = &st.access_token
            && st.expires_at > Instant::now() + Duration::from_secs(60)
        {
            return Ok(t.clone());
        }
        let mut form = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", st.refresh_token.clone()),
            ("client_id", self.cfg.client_id.clone()),
        ];
        if let Some(s) = &self.cfg.client_secret {
            form.push(("client_secret", s.clone()));
        }
        let resp = self
            .http
            .post(&self.cfg.token_url)
            .form(&form)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| DriveError::Network(format!("token refresh: {e}")))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let err: Option<OAuthErrorBody> = serde_json::from_str(&body).ok();
            return Err(match err {
                // invalid_grant = revoked, expired (7-day testing limit) or password change.
                Some(e) if e.error == "invalid_grant" || e.error == "unauthorized_client" => {
                    DriveError::AuthRequired(format!(
                        "{}: {}",
                        e.error,
                        e.error_description.unwrap_or_default()
                    ))
                }
                _ if status.is_server_error() => {
                    DriveError::Server(status.as_u16(), "token endpoint".into())
                }
                _ => DriveError::AuthRequired(format!("token refresh failed ({status}): {body}")),
            });
        }
        let tr: TokenResponse = serde_json::from_str(&body)
            .map_err(|e| DriveError::Other(format!("bad token response: {e}")))?;
        st.access_token = Some(tr.access_token.clone());
        st.expires_at = Instant::now() + Duration::from_secs(tr.expires_in.unwrap_or(3600));
        if let Some(new_rt) = tr.refresh_token
            && new_rt != st.refresh_token
        {
            st.refresh_token = new_rt.clone();
            if let Some(cb) = &self.on_rotated {
                cb(&new_rt);
            }
        }
        Ok(tr.access_token)
    }

    pub async fn refresh_token(&self) -> String {
        self.state.lock().await.refresh_token.clone()
    }

    /// Revoke the grant at Google (best effort).
    pub async fn revoke(&self) -> Result<(), DriveError> {
        let token = self.refresh_token().await;
        revoke_token(&self.http, &self.cfg.revoke_url, &token).await
    }
}

pub async fn revoke_token(
    http: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<(), DriveError> {
    let resp = http
        .post(url)
        .form(&[("token", token)])
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| DriveError::Network(e.to_string()))?;
    if resp.status().is_success() || resp.status().as_u16() == 400 {
        // 400 = already invalid; either way the grant is gone.
        Ok(())
    } else {
        Err(DriveError::Api(
            resp.status().as_u16(),
            "revoke failed".into(),
        ))
    }
}

/// PKCE verifier (RFC 7636): 64 unreserved characters with ~244 bits of
/// entropy from the OS RNG (via uuid v4).
pub fn new_code_verifier() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn build_auth_url(
    cfg: &OAuthConfig,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
    login_hint: Option<&str>,
) -> String {
    let mut url = url::Url::parse(&cfg.auth_url).expect("valid auth url");
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", &cfg.scope)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", state)
            .append_pair("access_type", "offline")
            // consent: guarantees a refresh token; select_account: allows switching accounts.
            .append_pair("prompt", "consent select_account")
            .append_pair("include_granted_scopes", "true");
        if let Some(h) = login_hint {
            q.append_pair("login_hint", h);
        }
    }
    url.to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    #[error("OAuth client is not configured (see docs/GOOGLE_DRIVE_SETUP.md)")]
    NotConfigured,
    #[error("sign-in was cancelled")]
    Cancelled,
    #[error("sign-in timed out")]
    TimedOut,
    #[error("Google returned an error: {0}")]
    Denied(String),
    #[error("state mismatch: possible CSRF, sign-in aborted")]
    StateMismatch,
    #[error(
        "Google Drive permission was not granted; please allow access to the files AwayEZNotepad creates"
    )]
    ScopeNotGranted,
    #[error("no refresh token was returned; please try again")]
    NoRefreshToken,
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Http(String),
}

/// Run the interactive sign-in: opens the system browser and waits for the
/// loopback redirect. `cancel` aborts the wait.
pub async fn interactive_sign_in(
    cfg: &OAuthConfig,
    http: &reqwest::Client,
    open_browser: impl FnOnce(&str) -> std::io::Result<()>,
    cancel: tokio::sync::oneshot::Receiver<()>,
    timeout: Duration,
) -> Result<TokenResponse, SignInError> {
    if cfg.client_id.trim().is_empty() {
        return Err(SignInError::NotConfigured);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| SignInError::Io(format!("cannot open loopback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| SignInError::Io(e.to_string()))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}");
    let verifier = new_code_verifier();
    let state = uuid::Uuid::new_v4().simple().to_string();
    let url = build_auth_url(cfg, &redirect_uri, &code_challenge(&verifier), &state, None);
    open_browser(&url).map_err(|e| SignInError::Io(format!("cannot open browser: {e}")))?;

    let code = tokio::select! {
        r = wait_for_code(&listener, &state) => r?,
        _ = cancel => return Err(SignInError::Cancelled),
        _ = tokio::time::sleep(timeout) => return Err(SignInError::TimedOut),
    };
    exchange_code(cfg, http, &code, &redirect_uri, &verifier).await
}

async fn wait_for_code(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<String, SignInError> {
    loop {
        let (mut sock, _) = listener
            .accept()
            .await
            .map_err(|e| SignInError::Io(e.to_string()))?;
        let mut buf = vec![0u8; 8192];
        let n = match tokio::time::timeout(Duration::from_secs(10), sock.read(&mut buf)).await {
            Ok(Ok(n)) => n,
            _ => continue,
        };
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = req
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let parsed = url::Url::parse(&format!("http://127.0.0.1{target}")).ok();
        let params: std::collections::HashMap<String, String> = parsed
            .map(|u| u.query_pairs().into_owned().collect())
            .unwrap_or_default();
        if !params.contains_key("code") && !params.contains_key("error") {
            // favicon or other noise
            let _ = respond(&mut sock, 404, "Not found").await;
            continue;
        }
        if params.get("state").map(String::as_str) != Some(expected_state) {
            let _ = respond(&mut sock, 400, PAGE_FAIL).await;
            return Err(SignInError::StateMismatch);
        }
        if let Some(err) = params.get("error") {
            let _ = respond(&mut sock, 200, PAGE_FAIL).await;
            return Err(SignInError::Denied(err.clone()));
        }
        let _ = respond(&mut sock, 200, PAGE_OK).await;
        return Ok(params["code"].clone());
    }
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>AwayEZNotepad</title>\
<body style=\"font-family:sans-serif;padding:3em\"><h2>AwayEZNotepad</h2>\
<p>Signed in. You can close this tab and return to AwayEZNotepad.</p>\
<p>登入完成，請關閉此分頁並回到 AwayEZNotepad。</p></body>";
const PAGE_FAIL: &str = "<!doctype html><meta charset=utf-8><title>AwayEZNotepad</title>\
<body style=\"font-family:sans-serif;padding:3em\"><h2>AwayEZNotepad</h2>\
<p>Sign-in was not completed. Return to AwayEZNotepad to try again.</p>\
<p>登入未完成，請回到 AwayEZNotepad 重試。</p></body>";

async fn respond(sock: &mut tokio::net::TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let reason = if code == 200 { "OK" } else { "Error" };
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(resp.as_bytes()).await?;
    sock.shutdown().await
}

pub async fn exchange_code(
    cfg: &OAuthConfig,
    http: &reqwest::Client,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<TokenResponse, SignInError> {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("redirect_uri", redirect_uri.to_string()),
        ("client_id", cfg.client_id.clone()),
        ("code_verifier", verifier.to_string()),
    ];
    if let Some(s) = &cfg.client_secret {
        form.push(("client_secret", s.clone()));
    }
    let resp = http
        .post(&cfg.token_url)
        .form(&form)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| SignInError::Http(e.to_string()))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(SignInError::Http(format!(
            "token exchange failed ({status}): {body}"
        )));
    }
    let tr: TokenResponse =
        serde_json::from_str(&body).map_err(|e| SignInError::Http(e.to_string()))?;
    if let Some(granted) = &tr.scope
        && !granted.split_whitespace().any(|s| s == cfg.scope)
    {
        return Err(SignInError::ScopeNotGranted);
    }
    if tr.refresh_token.is_none() {
        return Err(SignInError::NoRefreshToken);
    }
    Ok(tr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636_example() {
        // RFC 7636 Appendix B
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let v = new_code_verifier();
        assert!(v.len() >= 43 && v.len() <= 128);
    }

    #[test]
    fn auth_url_has_pkce_state_offline() {
        let cfg = OAuthConfig::google(
            "cid".into(),
            None,
            "https://www.googleapis.com/auth/drive.file",
        );
        let u = build_auth_url(&cfg, "http://127.0.0.1:5555", "ch", "st", None);
        let parsed = url::Url::parse(&u).unwrap();
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "st");
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555");
        assert_eq!(q["scope"], "https://www.googleapis.com/auth/drive.file");
    }
}
