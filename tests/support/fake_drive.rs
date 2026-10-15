//! In-process fake of the Google Drive v3 REST API + OAuth token endpoint.
//!
//! Implements exactly what AwayEZNotepad uses: files.list (with the query
//! forms the client generates), files.get (+alt=media), files.create
//! (metadata + multipart upload, client-supplied ids, 409 on duplicate id),
//! files.update (metadata + multipart), generateIds, changes.getStartPageToken,
//! changes.list (paginated), about.get and the token endpoint.
//!
//! Fault injection: forced HTTP status codes, "applied but response lost",
//! expiring access tokens, revoked refresh tokens, invalidated page tokens.
#![allow(dead_code, clippy::result_large_err)]

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use md5::{Digest, Md5};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const MY_DRIVE: &str = "my-drive-root";
pub const REFRESH_TOKEN: &str = "test-refresh-token";

#[derive(Clone, Debug)]
pub struct FakeFile {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub parent: String,
    pub trashed: bool,
    pub content: Vec<u8>,
    pub version: i64,
    pub modified: String,
    pub created: String,
    pub app_properties: BTreeMap<String, String>,
}

impl FakeFile {
    fn json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "name": self.name,
            "mimeType": self.mime,
            "parents": [self.parent],
            "trashed": self.trashed,
            "version": self.version.to_string(),
            "modifiedTime": self.modified,
            "createdTime": self.created,
            "appProperties": self.app_properties,
        });
        if self.mime != FOLDER {
            v["md5Checksum"] = json!(hex::encode(Md5::digest(&self.content)));
            v["size"] = json!(self.content.len().to_string());
        }
        v
    }
}

#[derive(Default)]
pub struct FakeState {
    pub files: HashMap<String, FakeFile>,
    /// (sequence number, file id, removed)
    changes: Vec<(i64, String, bool)>,
    seq: i64,
    id_counter: u64,
    clock: u64,
    /// Valid access tokens.
    tokens: Vec<String>,
    token_counter: u64,
    pub refresh_revoked: bool,
    /// Statuses to return for the next requests (token endpoint excluded).
    forced: VecDeque<u16>,
    /// Apply the next N creates/updates, then answer 500 (response lost).
    lose_responses: u32,
    pub changes_page_size: usize,
    pub list_page_size: usize,
    /// Page tokens below this are rejected as expired.
    min_valid_token: i64,
    pub requests: Vec<String>,
    pub token_requests: u32,
}

#[derive(Clone)]
pub struct FakeDrive {
    pub state: Arc<Mutex<FakeState>>,
    pub base: String,
}

fn md5_hex(b: &[u8]) -> String {
    hex::encode(Md5::digest(b))
}

impl FakeState {
    fn now(&mut self) -> String {
        self.clock += 1;
        format!(
            "2026-10-15T12:{:02}:{:02}.000Z",
            (self.clock / 60) % 60,
            self.clock % 60
        )
    }
    fn new_id(&mut self) -> String {
        self.id_counter += 1;
        format!("fid{:05}", self.id_counter)
    }
    fn record(&mut self, id: &str, removed: bool) {
        self.seq += 1;
        self.changes.push((self.seq, id.to_string(), removed));
    }
    fn resolve_parent(p: &str) -> String {
        if p == "root" {
            MY_DRIVE.to_string()
        } else {
            p.to_string()
        }
    }
    /// Is `id` trashed or inside a trashed folder?
    fn effectively_trashed(&self, id: &str) -> bool {
        let mut cur = id.to_string();
        for _ in 0..100 {
            let Some(f) = self.files.get(&cur) else {
                return false;
            };
            if f.trashed {
                return true;
            }
            cur = f.parent.clone();
        }
        false
    }
    fn view(&self, f: &FakeFile) -> Value {
        let mut v = f.json();
        v["trashed"] = json!(self.effectively_trashed(&f.id));
        v
    }
}

// ---------------------------------------------------------------- query language

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Str(String),
    Word(String),
    Eq,
    LParen,
    RParen,
}

fn tokenize(q: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let cs: Vec<char> = q.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '(' {
            out.push(Tok::LParen);
            i += 1;
        } else if c == ')' {
            out.push(Tok::RParen);
            i += 1;
        } else if c == '=' {
            out.push(Tok::Eq);
            i += 1;
        } else if c == '\'' {
            i += 1;
            let mut s = String::new();
            while i < cs.len() && cs[i] != '\'' {
                if cs[i] == '\\' && i + 1 < cs.len() {
                    i += 1;
                }
                s.push(cs[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else {
            let mut s = String::new();
            while i < cs.len() && !cs[i].is_whitespace() && !"()='".contains(cs[i]) {
                s.push(cs[i]);
                i += 1;
            }
            out.push(Tok::Word(s));
        }
    }
    out
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
    f: &'a FakeFile,
    st: &'a FakeState,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Tok {
        self.pos += 1;
        self.toks[self.pos - 1].clone()
    }
    fn expr(&mut self) -> bool {
        let mut v = self.term();
        while self.peek() == Some(&Tok::Word("or".into())) {
            self.next();
            let r = self.term();
            v = v || r;
        }
        v
    }
    fn term(&mut self) -> bool {
        let mut v = self.factor();
        while self.peek() == Some(&Tok::Word("and".into())) {
            self.next();
            let r = self.factor();
            v = v && r;
        }
        v
    }
    fn factor(&mut self) -> bool {
        match self.next() {
            Tok::LParen => {
                let v = self.expr();
                assert_eq!(self.next(), Tok::RParen);
                v
            }
            Tok::Str(s) => {
                // 'X' in parents
                assert_eq!(self.next(), Tok::Word("in".into()));
                assert_eq!(self.next(), Tok::Word("parents".into()));
                self.f.parent == FakeState::resolve_parent(&s)
            }
            Tok::Word(w) => {
                assert_eq!(self.next(), Tok::Eq);
                let val = self.next();
                match (w.as_str(), val) {
                    ("name", Tok::Str(s)) => self.f.name == s,
                    ("mimeType", Tok::Str(s)) => self.f.mime == s,
                    ("trashed", Tok::Word(b)) => {
                        self.st.effectively_trashed(&self.f.id) == (b == "true")
                    }
                    other => panic!("unsupported query clause {other:?}"),
                }
            }
            t => panic!("unexpected token {t:?}"),
        }
    }
}

fn matches(q: &str, f: &FakeFile, st: &FakeState) -> bool {
    let toks = tokenize(q);
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        f,
        st,
    };
    let v = p.expr();
    assert_eq!(p.pos, toks.len(), "unparsed query tail: {q}");
    v
}

// ---------------------------------------------------------------- server

type S = Arc<Mutex<FakeState>>;

fn err(status: u16, reason: &str) -> Response {
    let mut resp = (
        StatusCode::from_u16(status).unwrap(),
        axum::Json(
            json!({"error": {"code": status, "message": reason, "errors": [{"reason": reason}]}}),
        ),
    )
        .into_response();
    if status == 429 {
        resp.headers_mut()
            .insert("Retry-After", "0".parse().unwrap());
    }
    resp
}

/// Auth + forced-fault gate. Returns Some(response) to short-circuit.
fn gate(st: &mut FakeState, headers: &HeaderMap, what: String) -> Option<Response> {
    st.requests.push(what);
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth.strip_prefix("Bearer ").unwrap_or("");
    if !st.tokens.iter().any(|t| t == token) {
        return Some(err(401, "authError"));
    }
    if let Some(code) = st.forced.pop_front() {
        let reason = match code {
            403 => "userRateLimitExceeded",
            429 => "rateLimitExceeded",
            _ => "backendError",
        };
        return Some(err(code, reason));
    }
    None
}

fn ok(v: Value) -> Response {
    axum::Json(v).into_response()
}

async fn token(State(s): State<S>, body: Bytes) -> Response {
    let mut st = s.lock().unwrap();
    st.token_requests += 1;
    let form: HashMap<String, String> = url::form_urlencoded::parse(&body).into_owned().collect();
    if form.get("grant_type").map(String::as_str) != Some("refresh_token")
        || form.get("refresh_token").map(String::as_str) != Some(REFRESH_TOKEN)
        || st.refresh_revoked
    {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."})),
        )
            .into_response();
    }
    st.token_counter += 1;
    let t = format!("access-{}", st.token_counter);
    st.tokens.push(t.clone());
    ok(json!({"access_token": t, "expires_in": 3599, "token_type": "Bearer"}))
}

async fn about(State(s): State<S>, h: HeaderMap) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "about".into()) {
        return r;
    }
    ok(json!({"user": {"emailAddress": "user@example.com", "displayName": "Test User"}}))
}

async fn generate_ids(
    State(s): State<S>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "generateIds".into()) {
        return r;
    }
    let n: usize = q.get("count").and_then(|c| c.parse().ok()).unwrap_or(10);
    let ids: Vec<String> = (0..n).map(|_| st.new_id()).collect();
    ok(json!({"ids": ids, "space": "drive", "kind": "drive#generatedIds"}))
}

async fn list(
    State(s): State<S>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "files.list".into()) {
        return r;
    }
    let query = q.get("q").cloned().unwrap_or_default();
    let mut all: Vec<&FakeFile> = st
        .files
        .values()
        .filter(|f| matches(&query, f, &st))
        .collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    let start: usize = q.get("pageToken").and_then(|p| p.parse().ok()).unwrap_or(0);
    let size = st.list_page_size.max(1);
    let page: Vec<Value> = all
        .iter()
        .skip(start)
        .take(size)
        .map(|f| st.view(f))
        .collect();
    let mut v = json!({"files": page});
    if start + size < all.len() {
        v["nextPageToken"] = json!((start + size).to_string());
    }
    ok(v)
}

fn create_from_meta(
    st: &mut FakeState,
    meta: &Value,
    content: Vec<u8>,
) -> Result<FakeFile, Response> {
    let id = match meta.get("id").and_then(Value::as_str) {
        Some(id) => {
            if st.files.contains_key(id) {
                return Err(err(409, "duplicate"));
            }
            id.to_string()
        }
        None => st.new_id(),
    };
    let parent = meta["parents"][0]
        .as_str()
        .map(FakeState::resolve_parent)
        .unwrap_or(MY_DRIVE.into());
    let props: BTreeMap<String, String> = meta
        .get("appProperties")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default();
    let now = st.now();
    let f = FakeFile {
        id: id.clone(),
        name: meta["name"].as_str().unwrap_or("Untitled").to_string(),
        mime: meta["mimeType"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .to_string(),
        parent,
        trashed: false,
        content,
        version: 1,
        modified: now.clone(),
        created: now,
        app_properties: props,
    };
    st.files.insert(id.clone(), f.clone());
    st.record(&id, false);
    Ok(f)
}

fn lost(st: &mut FakeState) -> bool {
    if st.lose_responses > 0 {
        st.lose_responses -= 1;
        true
    } else {
        false
    }
}

async fn create_meta(State(s): State<S>, h: HeaderMap, body: Bytes) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "files.create".into()) {
        return r;
    }
    let meta: Value = serde_json::from_slice(&body).unwrap();
    match create_from_meta(&mut st, &meta, Vec::new()) {
        Ok(f) => {
            if lost(&mut st) {
                return err(500, "backendError");
            }
            ok(st.view(&f))
        }
        Err(r) => r,
    }
}

/// Parse a multipart/related body into (metadata JSON, media bytes).
fn parse_multipart(h: &HeaderMap, body: &[u8]) -> (Value, Vec<u8>) {
    let ct = h.get("content-type").unwrap().to_str().unwrap();
    let boundary = ct.split("boundary=").nth(1).unwrap().trim_matches('"');
    let delim = format!("--{boundary}");
    let text = body;
    let find = |hay: &[u8], needle: &[u8], from: usize| -> usize {
        (from..=hay.len() - needle.len())
            .find(|&i| &hay[i..i + needle.len()] == needle)
            .unwrap()
    };
    let p1 = find(text, delim.as_bytes(), 0) + delim.len();
    let h1_end = find(text, b"\r\n\r\n", p1) + 4;
    let p2 = find(text, delim.as_bytes(), h1_end);
    let meta: Value = serde_json::from_slice(&text[h1_end..p2 - 2]).unwrap();
    let h2_end = find(text, b"\r\n\r\n", p2) + 4;
    let end = find(text, format!("\r\n{delim}--").as_bytes(), h2_end);
    (meta, text[h2_end..end].to_vec())
}

async fn upload_create(State(s): State<S>, h: HeaderMap, body: Bytes) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "upload.create".into()) {
        return r;
    }
    let (meta, content) = parse_multipart(&h, &body);
    match create_from_meta(&mut st, &meta, content) {
        Ok(f) => {
            if lost(&mut st) {
                return err(500, "backendError");
            }
            ok(st.view(&f))
        }
        Err(r) => r,
    }
}

fn merge_props(f: &mut FakeFile, meta: &Value) {
    if let Some(o) = meta.get("appProperties").and_then(Value::as_object) {
        for (k, v) in o {
            f.app_properties
                .insert(k.clone(), v.as_str().unwrap_or("").to_string());
        }
    }
}

async fn upload_update(
    State(s): State<S>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, format!("upload.update {id}")) {
        return r;
    }
    let (meta, content) = parse_multipart(&h, &body);
    let now = st.now();
    let Some(f) = st.files.get_mut(&id) else {
        return err(404, "notFound");
    };
    f.content = content;
    f.version += 1;
    f.modified = now;
    if let Some(m) = meta.get("mimeType").and_then(Value::as_str) {
        f.mime = m.to_string();
    }
    merge_props(f, &meta);
    let f = f.clone();
    st.record(&id, false);
    if lost(&mut st) {
        return err(500, "backendError");
    }
    ok(st.view(&f))
}

async fn get_file(
    State(s): State<S>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut st = s.lock().unwrap();
    let media = q.get("alt").map(String::as_str) == Some("media");
    if let Some(r) = gate(
        &mut st,
        &h,
        format!("files.get {id}{}", if media { " media" } else { "" }),
    ) {
        return r;
    }
    let Some(f) = st.files.get(&id).cloned() else {
        return err(404, "notFound");
    };
    if media {
        return (StatusCode::OK, f.content).into_response();
    }
    ok(st.view(&f))
}

async fn patch_meta(
    State(s): State<S>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, format!("files.update {id}")) {
        return r;
    }
    let meta: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
    let now = st.now();
    let Some(f) = st.files.get_mut(&id) else {
        return err(404, "notFound");
    };
    if let Some(n) = meta.get("name").and_then(Value::as_str) {
        f.name = n.to_string();
    }
    if let Some(t) = meta.get("trashed").and_then(Value::as_bool) {
        f.trashed = t;
    }
    if let Some(add) = q.get("addParents") {
        if let Some(rm) = q.get("removeParents") {
            assert_eq!(
                &FakeState::resolve_parent(rm),
                &f.parent,
                "removeParents mismatch"
            );
        }
        f.parent = FakeState::resolve_parent(add);
    }
    merge_props(f, &meta);
    f.version += 1;
    f.modified = now;
    let f = f.clone();
    st.record(&id, false);
    if f.mime == FOLDER && f.trashed {
        // Drive emits changes for descendants of a trashed folder.
        let kids: Vec<String> = st
            .files
            .values()
            .filter(|c| c.parent == id)
            .map(|c| c.id.clone())
            .collect();
        for k in kids {
            st.record(&k, false);
        }
    }
    ok(st.view(&f))
}

async fn start_token(State(s): State<S>, h: HeaderMap) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "changes.startPageToken".into()) {
        return r;
    }
    ok(json!({"startPageToken": (st.seq + 1).to_string()}))
}

async fn changes(
    State(s): State<S>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut st = s.lock().unwrap();
    if let Some(r) = gate(&mut st, &h, "changes.list".into()) {
        return r;
    }
    let tok: i64 = q.get("pageToken").and_then(|p| p.parse().ok()).unwrap_or(1);
    if tok < st.min_valid_token {
        return err(400, "Invalid Value: pageToken");
    }
    let size = st.changes_page_size.max(1);
    let pending: Vec<(i64, String, bool)> =
        st.changes.iter().filter(|c| c.0 >= tok).cloned().collect();
    let page: Vec<&(i64, String, bool)> = pending.iter().take(size).collect();
    let items: Vec<Value> = page
        .iter()
        .map(|(_, id, removed)| match st.files.get(id) {
            Some(f) if !removed => json!({"fileId": id, "removed": false, "file": st.view(f)}),
            _ => json!({"fileId": id, "removed": true}),
        })
        .collect();
    let mut v = json!({"changes": items});
    if pending.len() > size {
        v["nextPageToken"] = json!((page.last().unwrap().0 + 1).to_string());
    } else {
        v["newStartPageToken"] = json!((st.seq + 1).to_string());
    }
    ok(v)
}

impl FakeDrive {
    pub async fn start() -> FakeDrive {
        let state: S = Arc::new(Mutex::new(FakeState {
            changes_page_size: 100,
            list_page_size: 100,
            ..Default::default()
        }));
        let app = Router::new()
            .route("/token", post(token))
            .route("/drive/v3/about", get(about))
            .route("/drive/v3/files", get(list).post(create_meta))
            .route("/drive/v3/files/generateIds", get(generate_ids))
            .route("/drive/v3/files/{id}", get(get_file).patch(patch_meta))
            .route("/upload/drive/v3/files", post(upload_create))
            .route(
                "/upload/drive/v3/files/{id}",
                axum::routing::patch(upload_update),
            )
            .route("/drive/v3/changes/startPageToken", get(start_token))
            .route("/drive/v3/changes", get(changes))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        FakeDrive {
            state,
            base: format!("http://{addr}"),
        }
    }

    pub fn token_url(&self) -> String {
        format!("{}/token", self.base)
    }

    // ------------------------------------------------ fault injection

    pub fn force_statuses(&self, codes: &[u16]) {
        self.state
            .lock()
            .unwrap()
            .forced
            .extend(codes.iter().copied());
    }
    pub fn lose_next_responses(&self, n: u32) {
        self.state.lock().unwrap().lose_responses = n;
    }
    pub fn expire_access_tokens(&self) {
        self.state.lock().unwrap().tokens.clear();
    }
    pub fn revoke_refresh_token(&self) {
        let mut st = self.state.lock().unwrap();
        st.refresh_revoked = true;
        st.tokens.clear();
    }
    pub fn invalidate_page_tokens(&self) {
        let mut st = self.state.lock().unwrap();
        st.min_valid_token = st.seq + 2;
    }
    pub fn set_page_sizes(&self, changes: usize, list: usize) {
        let mut st = self.state.lock().unwrap();
        st.changes_page_size = changes;
        st.list_page_size = list;
    }
    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().requests.clone()
    }
    pub fn token_requests(&self) -> u32 {
        self.state.lock().unwrap().token_requests
    }

    // ------------------------------------------------ inspection & "web UI" edits

    pub fn app_root(&self) -> Option<String> {
        let st = self.state.lock().unwrap();
        st.files
            .values()
            .filter(|f| f.name == "AwayEZNotepad" && f.parent == MY_DRIVE && !f.trashed)
            .map(|f| f.id.clone())
            .min()
    }

    /// Path → content of all live files under the app root (folders end with '/').
    pub fn tree(&self) -> BTreeMap<String, String> {
        let st = self.state.lock().unwrap();
        let Some(root) = st
            .files
            .values()
            .filter(|f| f.name == "AwayEZNotepad" && f.parent == MY_DRIVE && !f.trashed)
            .map(|f| f.id.clone())
            .min()
        else {
            return BTreeMap::new();
        };
        let mut out = BTreeMap::new();
        for f in st.files.values() {
            if st.effectively_trashed(&f.id) || f.id == root {
                continue;
            }
            let mut parts = vec![f.name.clone()];
            let mut cur = f.parent.clone();
            let mut inside = false;
            for _ in 0..100 {
                if cur == root {
                    inside = true;
                    break;
                }
                match st.files.get(&cur) {
                    Some(p) => {
                        parts.push(p.name.clone());
                        cur = p.parent.clone();
                    }
                    None => break,
                }
            }
            if !inside {
                continue;
            }
            parts.reverse();
            let mut path = parts.join("/");
            if f.mime == FOLDER {
                path.push('/');
                out.insert(path, String::new());
            } else {
                out.insert(path, String::from_utf8_lossy(&f.content).into_owned());
            }
        }
        out
    }

    pub fn id_of(&self, path: &str) -> Option<String> {
        let st = self.state.lock().unwrap();
        let root = st
            .files
            .values()
            .filter(|f| f.name == "AwayEZNotepad" && f.parent == MY_DRIVE && !f.trashed)
            .map(|f| f.id.clone())
            .min()?;
        let mut cur = root;
        for part in path.trim_end_matches('/').split('/') {
            cur = st
                .files
                .values()
                .filter(|f| f.parent == cur && f.name == part && !f.trashed)
                .map(|f| f.id.clone())
                .min()?;
        }
        Some(cur)
    }

    pub fn file_count(&self) -> usize {
        self.state.lock().unwrap().files.len()
    }

    pub fn file(&self, id: &str) -> Option<FakeFile> {
        self.state.lock().unwrap().files.get(id).cloned()
    }

    /// Simulate an edit made in the Drive web UI / another app.
    pub fn web_edit(&self, id: &str, content: &str) {
        let mut st = self.state.lock().unwrap();
        let now = st.now();
        let f = st.files.get_mut(id).unwrap();
        f.content = content.as_bytes().to_vec();
        f.version += 1;
        f.modified = now;
        f.app_properties.insert("awezDevice".into(), "Web".into());
        st.record(id, false);
    }

    pub fn web_trash(&self, id: &str) {
        let mut st = self.state.lock().unwrap();
        st.files.get_mut(id).unwrap().trashed = true;
        st.record(id, false);
        let kids: Vec<String> = st
            .files
            .values()
            .filter(|c| c.parent == id)
            .map(|c| c.id.clone())
            .collect();
        for k in kids {
            st.record(&k, false);
        }
    }

    pub fn web_delete_forever(&self, id: &str) {
        let mut st = self.state.lock().unwrap();
        st.files.remove(id);
        st.record(id, true);
    }

    pub fn web_move(&self, id: &str, new_parent: &str) {
        let mut st = self.state.lock().unwrap();
        st.files.get_mut(id).unwrap().parent = FakeState::resolve_parent(new_parent);
        st.record(id, false);
    }

    /// Create a file as if uploaded by another AwayEZNotepad device.
    pub fn web_create(&self, parent: &str, name: &str, content: &str) -> String {
        let mut st = self.state.lock().unwrap();
        let id = st.new_id();
        let now = st.now();
        st.files.insert(
            id.clone(),
            FakeFile {
                id: id.clone(),
                name: name.into(),
                mime: "text/plain".into(),
                parent: FakeState::resolve_parent(parent),
                trashed: false,
                content: content.as_bytes().to_vec(),
                version: 1,
                modified: now.clone(),
                created: now,
                app_properties: BTreeMap::new(),
            },
        );
        st.record(&id, false);
        id
    }

    pub fn md5_of(content: &str) -> String {
        md5_hex(content.as_bytes())
    }
}
