//! Drive `files` resource: find/create the app folder, upload (multipart),
//! update, download (`alt=media`), move/rename, trash and list.

use super::client::{DriveClient, DriveError};
use super::{FOLDER_MIME, ROOT_FOLDER_NAME, props};
use crate::sync::database::RemoteItem;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Fields requested for every file.
pub const FILE_FIELDS: &str = "id,name,mimeType,parents,trashed,md5Checksum,size,version,modifiedTime,createdTime,appProperties";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub parents: Vec<String>,
    pub trashed: bool,
    pub md5_checksum: Option<String>,
    /// int64 encoded as string by the API.
    pub size: Option<String>,
    pub version: Option<String>,
    pub modified_time: Option<String>,
    pub created_time: Option<String>,
    pub app_properties: Option<HashMap<String, String>>,
}

impl DriveFile {
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME
    }

    /// Google Docs/Sheets/shortcuts have no downloadable bytes; we skip them.
    pub fn is_supported(&self) -> bool {
        self.is_folder() || !self.mime_type.starts_with("application/vnd.google-apps.")
    }

    pub fn prop(&self, key: &str) -> Option<&str> {
        self.app_properties
            .as_ref()
            .and_then(|p| p.get(key))
            .map(String::as_str)
    }

    pub fn to_item(&self) -> RemoteItem {
        RemoteItem {
            id: self.id.clone(),
            name: self.name.clone(),
            parent_id: self.parents.first().cloned(),
            is_folder: self.is_folder(),
            mime: self.mime_type.clone(),
            md5: self.md5_checksum.clone(),
            size: self.size.as_deref().and_then(|s| s.parse().ok()),
            version: self.version.as_deref().and_then(|s| s.parse().ok()),
            modified: self.modified_time.clone(),
            trashed: self.trashed,
            app_uid: self.prop(props::UID).map(str::to_string),
            device: self.prop(props::DEVICE).map(str::to_string),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct IdList {
    ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct About {
    user: AboutUser,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AboutUser {
    #[serde(default)]
    email_address: String,
    #[serde(default)]
    display_name: String,
}

/// Escape a value for a Drive query string literal.
pub fn q_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Text MIME for notes; other files are uploaded as binary.
pub fn mime_for(name: &str, bytes: &[u8]) -> &'static str {
    if std::str::from_utf8(bytes).is_ok() && !crate::notes::storage::looks_binary(bytes) {
        let _ = name;
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

const BOUNDARY: &str = "awez_boundary_7c1f0e2b9d";

fn multipart_body(metadata: &serde_json::Value, mime: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(bytes.len() + 512);
    body.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(metadata.to_string().as_bytes());
    body.extend_from_slice(format!("\r\n--{BOUNDARY}\r\nContent-Type: {mime}\r\n\r\n").as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

impl DriveClient {
    /// (email, display name) of the signed-in account.
    pub async fn about(&self) -> Result<(String, String), DriveError> {
        let a: About = self
            .json(|c| {
                c.get(self.url("/drive/v3/about"))
                    .query(&[("fields", "user(emailAddress,displayName)")])
            })
            .await?;
        Ok((a.user.email_address, a.user.display_name))
    }

    pub async fn get_file(&self, id: &str) -> Result<DriveFile, DriveError> {
        self.json(|c| {
            c.get(self.url(&format!("/drive/v3/files/{id}")))
                .query(&[("fields", FILE_FIELDS)])
        })
        .await
    }

    /// Candidate app root folders in My Drive (not trashed).
    pub async fn find_root_folders(&self) -> Result<Vec<DriveFile>, DriveError> {
        let q = format!(
            "name = '{}' and mimeType = '{FOLDER_MIME}' and 'root' in parents and trashed = false",
            q_escape(ROOT_FOLDER_NAME)
        );
        self.list_query(&q).await
    }

    pub async fn create_root_folder(&self) -> Result<DriveFile, DriveError> {
        let meta = serde_json::json!({
            "name": ROOT_FOLDER_NAME,
            "mimeType": FOLDER_MIME,
            "parents": ["root"],
            "appProperties": { props::ROOT: "1" },
        });
        self.json(|c| {
            c.post(self.url("/drive/v3/files"))
                .query(&[("fields", FILE_FIELDS)])
                .json(&meta)
        })
        .await
    }

    /// Pre-generate file ids so that a retried create is idempotent: a second
    /// create with the same id fails with 409 instead of duplicating the file.
    pub async fn generate_ids(&self, count: usize) -> Result<Vec<String>, DriveError> {
        let count = count.clamp(1, 1000).to_string();
        let r: IdList = self
            .json(|c| {
                c.get(self.url("/drive/v3/files/generateIds")).query(&[
                    ("count", count.as_str()),
                    ("space", "drive"),
                    ("type", "files"),
                ])
            })
            .await?;
        Ok(r.ids)
    }

    pub async fn create_folder(
        &self,
        id: &str,
        name: &str,
        parent: &str,
        uid: &str,
    ) -> Result<DriveFile, DriveError> {
        let meta = serde_json::json!({
            "id": id,
            "name": name,
            "mimeType": FOLDER_MIME,
            "parents": [parent],
            "appProperties": { props::UID: uid },
        });
        self.json(|c| {
            c.post(self.url("/drive/v3/files"))
                .query(&[("fields", FILE_FIELDS)])
                .json(&meta)
        })
        .await
    }

    /// Upload a new file (multipart) with a pre-generated id.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_file(
        &self,
        id: &str,
        name: &str,
        parent: &str,
        bytes: &[u8],
        uid: &str,
        device: &str,
    ) -> Result<DriveFile, DriveError> {
        let mime = mime_for(name, bytes);
        let meta = serde_json::json!({
            "id": id,
            "name": name,
            "mimeType": mime,
            "parents": [parent],
            "appProperties": { props::UID: uid, props::DEVICE: device },
        });
        let body = multipart_body(&meta, mime, bytes);
        self.json(|c| {
            c.post(self.url("/upload/drive/v3/files"))
                .query(&[("uploadType", "multipart"), ("fields", FILE_FIELDS)])
                .header(
                    reqwest::header::CONTENT_TYPE,
                    format!("multipart/related; boundary={BOUNDARY}"),
                )
                .body(body.clone())
        })
        .await
    }

    /// Replace the content of an existing file (files.update, multipart).
    pub async fn update_content(
        &self,
        id: &str,
        name: &str,
        bytes: &[u8],
        device: &str,
    ) -> Result<DriveFile, DriveError> {
        let mime = mime_for(name, bytes);
        let meta = serde_json::json!({
            "mimeType": mime,
            "appProperties": { props::DEVICE: device },
        });
        let body = multipart_body(&meta, mime, bytes);
        self.json(|c| {
            c.patch(self.url(&format!("/upload/drive/v3/files/{id}")))
                .query(&[("uploadType", "multipart"), ("fields", FILE_FIELDS)])
                .header(
                    reqwest::header::CONTENT_TYPE,
                    format!("multipart/related; boundary={BOUNDARY}"),
                )
                .body(body.clone())
        })
        .await
    }

    /// Rename and/or move (files.update with addParents/removeParents).
    pub async fn move_file(
        &self,
        id: &str,
        new_name: &str,
        add_parent: Option<&str>,
        remove_parent: Option<&str>,
    ) -> Result<DriveFile, DriveError> {
        let mut query: Vec<(&str, String)> = vec![("fields", FILE_FIELDS.to_string())];
        if let Some(p) = add_parent {
            query.push(("addParents", p.to_string()));
        }
        if let Some(p) = remove_parent {
            query.push(("removeParents", p.to_string()));
        }
        let meta = serde_json::json!({ "name": new_name });
        self.json(|c| {
            c.patch(self.url(&format!("/drive/v3/files/{id}")))
                .query(&query)
                .json(&meta)
        })
        .await
    }

    /// Move to Drive trash (recoverable for 30 days). Never hard-deletes.
    pub async fn trash(&self, id: &str) -> Result<DriveFile, DriveError> {
        let meta = serde_json::json!({ "trashed": true });
        self.json(|c| {
            c.patch(self.url(&format!("/drive/v3/files/{id}")))
                .query(&[("fields", FILE_FIELDS)])
                .json(&meta)
        })
        .await
    }

    /// Download file content (`alt=media`).
    pub async fn download(&self, id: &str, max_bytes: u64) -> Result<Vec<u8>, DriveError> {
        let resp = self
            .send(|c| {
                c.get(self.url(&format!("/drive/v3/files/{id}")))
                    .query(&[("alt", "media")])
            })
            .await?;
        if let Some(len) = resp.content_length()
            && len > max_bytes
        {
            return Err(DriveError::Other(format!("file too large ({len} bytes)")));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| DriveError::Network(e.to_string()))?;
        if bytes.len() as u64 > max_bytes {
            return Err(DriveError::Other("file too large".into()));
        }
        Ok(bytes.to_vec())
    }

    pub async fn list_query(&self, q: &str) -> Result<Vec<DriveFile>, DriveError> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        let fields = format!("nextPageToken,files({FILE_FIELDS})");
        loop {
            let mut query: Vec<(&str, String)> = vec![
                ("q", q.to_string()),
                ("fields", fields.clone()),
                ("pageSize", "1000".into()),
                ("spaces", "drive".into()),
            ];
            if let Some(p) = &page {
                query.push(("pageToken", p.clone()));
            }
            let r: FileList = self
                .json(|c| c.get(self.url("/drive/v3/files")).query(&query))
                .await?;
            out.extend(r.files);
            match r.next_page_token {
                Some(p) => page = Some(p),
                None => break,
            }
        }
        Ok(out)
    }

    /// Full recursive listing of everything under `root_id` (not trashed).
    /// Folders are queried in batches with OR-ed parent clauses.
    pub async fn list_tree(&self, root_id: &str) -> Result<Vec<DriveFile>, DriveError> {
        let mut out = Vec::new();
        let mut frontier = vec![root_id.to_string()];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for chunk in frontier.chunks(40) {
                let parents: Vec<String> = chunk
                    .iter()
                    .map(|id| format!("'{}' in parents", q_escape(id)))
                    .collect();
                let q = format!("({}) and trashed = false", parents.join(" or "));
                for f in self.list_query(&q).await? {
                    if f.is_folder() {
                        next.push(f.id.clone());
                    }
                    out.push(f);
                }
            }
            frontier = next;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_layout() {
        let b = multipart_body(&serde_json::json!({"name":"a"}), "text/plain", b"hi");
        let s = String::from_utf8(b).unwrap();
        assert!(s.starts_with(&format!("--{BOUNDARY}\r\n")));
        assert!(s.contains("{\"name\":\"a\"}"));
        assert!(s.ends_with(&format!("\r\nhi\r\n--{BOUNDARY}--\r\n")));
    }

    #[test]
    fn escapes_queries() {
        assert_eq!(q_escape("it's"), "it\\'s");
    }

    #[test]
    fn parses_drive_file() {
        let f: DriveFile = serde_json::from_str(
            r#"{"id":"1","name":"a.txt","mimeType":"text/plain","parents":["p"],
                "md5Checksum":"x","size":"12","version":"7","appProperties":{"awezUid":"u"}}"#,
        )
        .unwrap();
        let it = f.to_item();
        assert_eq!(it.size, Some(12));
        assert_eq!(it.version, Some(7));
        assert_eq!(it.app_uid.as_deref(), Some("u"));
        assert!(f.is_supported());
        let doc = DriveFile {
            mime_type: "application/vnd.google-apps.document".into(),
            ..Default::default()
        };
        assert!(!doc.is_supported());
    }
}
