//! Manual "check for updates" against awaysu.cc. Only runs when the user
//! clicks the button in the About window; sends nothing but the app id,
//! platform and current version.

use crate::APP_VERSION;
use std::time::Duration;

const API: &str = "https://www.awaysu.cc/software/api.php";
const APP_ID: &str = "awayeznotepad";
pub const DOWNLOAD_PAGE: &str = "https://www.awaysu.cc/software/awayeznotepad";

/// Result of a successful check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest: String,
    pub newer: bool,
    pub page_url: String,
    pub notes: String,
}

/// Platform name used by the download site.
pub fn platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// Numeric parts of "2.0.4" (anything after `-`/`+` is ignored).
fn parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// Is `latest` a higher version than `current`?
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (mut a, mut b) = (parts(latest), parts(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Parse the `check_update` JSON response.
pub fn parse(body: &str, current: &str) -> Result<UpdateInfo, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if v.get("ok").and_then(|o| o.as_bool()) != Some(true) {
        let msg = v
            .get("message")
            .or_else(|| v.get("error"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown error");
        return Err(msg.to_string());
    }
    let latest = v
        .get("latest_version")
        .and_then(|s| s.as_str())
        .ok_or("missing latest_version")?
        .to_string();
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let page_url = Some(s("page_url"))
        .filter(|u| u.starts_with("https://"))
        .unwrap_or_else(|| DOWNLOAD_PAGE.to_string());
    Ok(UpdateInfo {
        newer: is_newer(&latest, current),
        latest,
        page_url,
        notes: s("release_notes"),
    })
}

/// Ask the site for the latest version (blocking; call from a background thread).
pub fn check() -> Result<UpdateInfo, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(format!("{}/{}", crate::APP_NAME, APP_VERSION))
            .build()
            .map_err(|e| e.to_string())?;
        let body = client
            .get(API)
            .query(&[
                ("action", "check_update"),
                ("app", APP_ID),
                ("platform", platform()),
                ("version", APP_VERSION),
            ])
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;
        parse(&body, APP_VERSION)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("2.0.5", "2.0.4"));
        assert!(is_newer("2.1", "2.0.9"));
        assert!(is_newer("10.0.0", "9.9.9"));
        assert!(!is_newer("2.0.4", "2.0.4"));
        assert!(!is_newer("2.0", "2.0.0"));
        assert!(!is_newer("2.0.3", "2.0.4"));
        assert!(is_newer("v2.0.5", "2.0.4-beta"));
    }

    #[test]
    fn parse_response() {
        let body = r#"{"ok":true,"latest_version":"2.0.5","page_url":"https://www.awaysu.cc/software/awayeznotepad","release_notes":"v2.0.5\n- fix"}"#;
        let i = parse(body, "2.0.4").unwrap();
        assert!(i.newer);
        assert_eq!(i.latest, "2.0.5");
        assert_eq!(i.notes, "v2.0.5\n- fix");
        let i = parse(body, "2.0.5").unwrap();
        assert!(!i.newer);
        // A non-https page URL falls back to the known download page.
        let body = r#"{"ok":true,"latest_version":"2.0.5","page_url":"javascript:x"}"#;
        assert_eq!(parse(body, "2.0.4").unwrap().page_url, DOWNLOAD_PAGE);
        assert_eq!(
            parse(r#"{"ok":false,"message":"bad"}"#, "1").unwrap_err(),
            "bad"
        );
        assert!(parse("<html>", "1").is_err());
    }

    /// Hits the real site. Run with `cargo test --lib update::tests::live -- --ignored`.
    #[test]
    #[ignore]
    fn live() {
        let i = check().unwrap();
        eprintln!("{i:?}");
        assert!(!i.latest.is_empty());
    }
}
