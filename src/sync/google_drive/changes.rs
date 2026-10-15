//! Drive `changes` resource for incremental sync.

use super::client::{DriveClient, DriveError};
use super::files::{DriveFile, FILE_FIELDS};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub removed: bool,
    pub file: Option<DriveFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePage {
    #[serde(default)]
    pub changes: Vec<Change>,
    pub next_page_token: Option<String>,
    pub new_start_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartToken {
    start_page_token: String,
}

impl DriveClient {
    pub async fn start_page_token(&self) -> Result<String, DriveError> {
        let r: StartToken = self
            .json(|c| c.get(self.url("/drive/v3/changes/startPageToken")))
            .await?;
        Ok(r.start_page_token)
    }

    pub async fn changes_page(&self, token: &str) -> Result<ChangePage, DriveError> {
        let fields =
            format!("nextPageToken,newStartPageToken,changes(fileId,removed,file({FILE_FIELDS}))");
        self.json(|c| {
            c.get(self.url("/drive/v3/changes")).query(&[
                ("pageToken", token),
                ("pageSize", "1000"),
                ("includeRemoved", "true"),
                ("spaces", "drive"),
                ("fields", fields.as_str()),
            ])
        })
        .await
    }

    /// Fetch every change since `token`. Returns the changes and the token
    /// to use next time.
    pub async fn all_changes_since(
        &self,
        token: &str,
    ) -> Result<(Vec<Change>, String), DriveError> {
        let mut out = Vec::new();
        let mut tok = token.to_string();
        loop {
            let page = self.changes_page(&tok).await?;
            out.extend(page.changes);
            if let Some(next) = page.next_page_token {
                tok = next;
                continue;
            }
            let new_start = page.new_start_page_token.ok_or_else(|| {
                DriveError::Other("changes.list without newStartPageToken".into())
            })?;
            return Ok((out, new_start));
        }
    }
}
