//! Background sync worker: a dedicated thread with its own tokio runtime.
//! The UI sends [`Command`]s and reads [`SharedStatus`]; it never waits on
//! the network.
//!
//! Scheduling: sync on start, a few seconds after local changes (debounced),
//! every `interval_minutes`, and on "Sync now". Failures back off
//! exponentially (30 s → 10 min) while offline or throttled.

use super::database::{self as db, keys};
use super::engine::{EngineConfig, SyncEngine, SyncError};
use super::google_drive::auth::{self, GoogleAuth, OAuthConfig, SignInError};
use super::google_drive::{DriveClient, DriveError, GOOGLE_API_BASE, RetryPolicy, token_store};
use super::messages::Msg;
use super::status::{SharedStatus, SyncState};
use crate::config::GoogleSettings;
use crate::notes::FsLock;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

#[derive(Debug)]
pub enum Command {
    SignIn,
    CancelSignIn,
    SignOut {
        revoke: bool,
    },
    SyncNow,
    SetPaused(bool),
    /// Local files changed (watcher or save): schedule a debounced sync.
    LocalChanged,
    UpdateSettings(WorkerSettings),
    ApproveMassDelete,
    ResolveConflict(i64),
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkerSettings {
    pub notes_root: PathBuf,
    pub app_trash: PathBuf,
    pub device: String,
    pub max_file_bytes: u64,
    pub auto_sync: bool,
    pub interval: Duration,
    pub paused: bool,
    pub google: GoogleSettings,
    /// UI language, used for sync log and status messages.
    pub language: crate::config::Language,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct SyncWorker {
    tx: mpsc::UnboundedSender<Command>,
    pub status: SharedStatus,
    join: Option<std::thread::JoinHandle<()>>,
}

impl SyncWorker {
    pub fn spawn(
        db_path: PathBuf,
        settings: WorkerSettings,
        fs_lock: FsLock,
        status: SharedStatus,
        notify: Notify,
    ) -> SyncWorker {
        let (tx, rx) = mpsc::unbounded_channel();
        let st = status.clone();
        let join = std::thread::Builder::new()
            .name("sync-worker".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                let mut w = Worker::new(db_path, settings, fs_lock, st, notify);
                rt.block_on(w.run(rx));
            })
            .expect("spawn sync worker");
        SyncWorker {
            tx,
            status,
            join: Some(join),
        }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            // Never block exit for long: a request in flight is safe to
            // abandon (pending_ops makes it idempotent on next start).
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !j.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Worker {
    db_path: PathBuf,
    settings: WorkerSettings,
    fs_lock: FsLock,
    status: SharedStatus,
    notify: Notify,
    http: reqwest::Client,
    db: Option<rusqlite::Connection>,
    engine: Option<SyncEngine>,
    next_sync: Option<Instant>,
    backoff: u32,
    allow_mass_delete: bool,
    /// Refresh token kept in memory when no OS credential store exists.
    memory_token: Option<String>,
}

impl Worker {
    fn new(
        db_path: PathBuf,
        settings: WorkerSettings,
        fs_lock: FsLock,
        status: SharedStatus,
        notify: Notify,
    ) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("AwayEZNotepad/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("http client");
        let db = match db::open(&db_path) {
            Ok(c) => Some(c),
            Err(e) => {
                log::error!("cannot open sync database: {e:#}");
                None
            }
        };
        Worker {
            db_path,
            settings,
            fs_lock,
            status,
            notify,
            http,
            db,
            engine: None,
            next_sync: None,
            backoff: 0,
            allow_mass_delete: false,
            memory_token: None,
        }
    }

    fn update(&self, f: impl FnOnce(&mut super::SyncStatus)) {
        f(&mut self.status.lock().unwrap());
        (self.notify)();
    }

    fn oauth_config(&self) -> Option<OAuthConfig> {
        let g = &self.settings.google;
        Some(OAuthConfig::google(
            g.effective_client_id()?,
            g.effective_client_secret(),
            g.effective_scope(),
        ))
    }

    fn engine_config(&self) -> EngineConfig {
        EngineConfig {
            notes_root: self.settings.notes_root.clone(),
            app_trash: self.settings.app_trash.clone(),
            device: self.settings.device.clone(),
            max_file_bytes: self.settings.max_file_bytes,
            lang: self.settings.language,
        }
    }

    fn msg(&self) -> Msg {
        Msg::new(self.settings.language)
    }

    fn build_engine(&mut self, refresh_token: String) -> Option<Arc<GoogleAuth>> {
        let cfg = self.oauth_config()?;
        let auth = Arc::new(
            GoogleAuth::new(cfg, self.http.clone(), refresh_token).on_refresh_token_rotated(|t| {
                if let Err(e) = token_store::save_refresh_token(t) {
                    log::warn!("could not store rotated refresh token: {e}");
                }
            }),
        );
        let drive = DriveClient::new(
            self.http.clone(),
            GOOGLE_API_BASE,
            auth.clone(),
            RetryPolicy::default(),
        );
        match db::open(&self.db_path) {
            Ok(conn) => {
                self.engine = Some(SyncEngine::new(
                    self.engine_config(),
                    conn,
                    drive,
                    self.fs_lock.clone(),
                ));
                Some(auth)
            }
            Err(e) => {
                self.update(|s| {
                    s.state = SyncState::Error;
                    s.last_error = Some(self.msg().db_error(&format!("{e:#}")));
                });
                None
            }
        }
    }

    fn refresh_db_status(&self) {
        let Some(conn) = &self.db else { return };
        let account = db::get_meta(conn, keys::ACCOUNT_EMAIL).ok().flatten();
        let last = db::get_meta(conn, keys::LAST_SYNC_AT).ok().flatten();
        let conflicts = db::open_conflicts(conn).unwrap_or_default();
        let log = db::recent_log(conn, 100).unwrap_or_default();
        let signed_in = self.engine.is_some();
        self.update(|s| {
            s.account = if signed_in { account } else { None };
            s.last_success = last;
            s.conflicts = conflicts;
            s.log = log;
        });
    }

    async fn run(&mut self, mut rx: mpsc::UnboundedReceiver<Command>) {
        let configured = self.oauth_config().is_some();
        let keyring_ok = token_store::store_available();
        self.update(|s| {
            s.oauth_configured = configured;
            s.keyring_available = keyring_ok;
            s.state = SyncState::LocalOnly;
        });
        if configured
            && let Some(rt) = token_store::load_refresh_token()
            && self.build_engine(rt).is_some()
        {
            self.update(|s| s.state = SyncState::Connected);
            self.schedule_now();
        }
        self.refresh_db_status();
        self.apply_paused_state();

        loop {
            let deadline = self.next_sync.filter(|_| self.can_auto_sync());
            let cmd = match deadline {
                Some(d) => tokio::select! {
                    c = rx.recv() => c,
                    _ = tokio::time::sleep_until(d) => {
                        self.next_sync = None;
                        self.run_sync().await;
                        continue;
                    }
                },
                None => rx.recv().await,
            };
            let Some(cmd) = cmd else { break };
            if !self.handle(cmd, &mut rx).await {
                break;
            }
        }
    }

    fn can_auto_sync(&self) -> bool {
        self.engine.is_some() && !self.settings.paused && self.settings.auto_sync
    }

    fn schedule_now(&mut self) {
        self.next_sync = Some(Instant::now());
    }

    fn schedule_in(&mut self, d: Duration) {
        let at = Instant::now() + d;
        self.next_sync = Some(match self.next_sync {
            Some(cur) if cur < at => cur,
            _ => at,
        });
    }

    fn apply_paused_state(&self) {
        if self.settings.paused && self.engine.is_some() {
            self.update(|s| s.state = SyncState::Paused);
        }
    }

    /// Returns false to stop the worker.
    async fn handle(&mut self, cmd: Command, rx: &mut mpsc::UnboundedReceiver<Command>) -> bool {
        match cmd {
            Command::Shutdown => return false,
            Command::SyncNow => {
                if self.engine.is_some() {
                    self.backoff = 0;
                    self.run_sync().await;
                }
            }
            Command::LocalChanged => {
                if self.engine.is_some() && self.settings.auto_sync {
                    // Debounce: typing/saving bursts produce one sync.
                    self.next_sync = Some(Instant::now() + Duration::from_secs(3));
                } else if let Some(e) = self.engine.as_mut() {
                    let n = e.pending_count().unwrap_or(0);
                    self.update(|s| s.pending = n);
                }
            }
            Command::SetPaused(p) => {
                self.settings.paused = p;
                if p {
                    self.apply_paused_state();
                } else if self.engine.is_some() {
                    self.update(|s| s.state = SyncState::Connected);
                    self.schedule_now();
                }
            }
            Command::ApproveMassDelete => {
                self.allow_mass_delete = true;
                self.update(|s| s.mass_delete = None);
                self.run_sync().await;
            }
            Command::ResolveConflict(id) => {
                if let Some(c) = &self.db {
                    let _ = db::resolve_conflict(c, id);
                }
                self.refresh_db_status();
                let still = !self.status.lock().unwrap().conflicts.is_empty();
                self.update(|s| {
                    if s.state == SyncState::Conflict && !still {
                        s.state = SyncState::Synced;
                    }
                });
            }
            Command::UpdateSettings(new) => self.update_settings(new),
            Command::SignOut { revoke } => self.sign_out(revoke).await,
            Command::CancelSignIn => {}
            Command::SignIn => return self.sign_in(rx).await,
        }
        true
    }

    fn update_settings(&mut self, new: WorkerSettings) {
        let root_changed = new.notes_root != self.settings.notes_root;
        let google_changed = new.google != self.settings.google;
        let was_paused = self.settings.paused;
        self.settings = new;
        if root_changed {
            // Different folder ⇒ the base state no longer describes it. Merge
            // from scratch instead of interpreting differences as deletions.
            if let Some(c) = self.db.as_mut() {
                let _ = db::reset_remote_mapping(c);
                let _ = db::set_meta(
                    c,
                    keys::NOTES_DIR,
                    &self.settings.notes_root.to_string_lossy(),
                );
            }
        }
        if let Some(e) = self.engine.as_mut() {
            e.cfg = EngineConfig {
                notes_root: self.settings.notes_root.clone(),
                app_trash: self.settings.app_trash.clone(),
                device: self.settings.device.clone(),
                max_file_bytes: self.settings.max_file_bytes,
                lang: self.settings.language,
            };
        }
        let configured = self.oauth_config().is_some();
        self.update(|s| s.oauth_configured = configured);
        if google_changed
            && self.engine.is_some()
            && let Some(rt) = token_store::load_refresh_token().or(self.memory_token.clone())
        {
            self.build_engine(rt);
        }
        if self.settings.paused != was_paused {
            if self.settings.paused {
                self.apply_paused_state();
            } else if self.engine.is_some() {
                self.update(|s| s.state = SyncState::Connected);
            }
        }
        if root_changed || (!self.settings.paused && was_paused) {
            self.schedule_now();
        }
    }

    async fn sign_in(&mut self, rx: &mut mpsc::UnboundedReceiver<Command>) -> bool {
        let msg = self.msg();
        let Some(cfg) = self.oauth_config() else {
            self.update(|s| {
                s.last_error = Some(msg.sign_in_error(&SignInError::NotConfigured));
            });
            return true;
        };
        let prev_state = self.status.lock().unwrap().state;
        self.update(|s| {
            s.state = SyncState::SigningIn;
            s.last_error = None;
        });
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let mut cancel_tx = Some(cancel_tx);
        let http = self.http.clone();
        let fut = auth::interactive_sign_in(
            &cfg,
            &http,
            |url| open::that_detached(url),
            cancel_rx,
            Duration::from_secs(300),
        );
        tokio::pin!(fut);
        let mut deferred = Vec::new();
        let mut shutdown = false;
        let result = loop {
            tokio::select! {
                r = &mut fut => break r,
                c = rx.recv() => match c {
                    Some(Command::CancelSignIn) => { if let Some(t) = cancel_tx.take() { let _ = t.send(()); } }
                    Some(Command::Shutdown) | None => {
                        shutdown = true;
                        if let Some(t) = cancel_tx.take() { let _ = t.send(()); }
                    }
                    Some(other) => deferred.push(other),
                },
            }
        };
        if shutdown {
            return false;
        }
        match result {
            Ok(tokens) => {
                let refresh = tokens.refresh_token.clone().unwrap_or_default();
                if let Some(auth) = self.build_engine(refresh.clone()) {
                    auth.seed_access_token(tokens.access_token.clone(), tokens.expires_in)
                        .await;
                    let email = match self.engine.as_ref().unwrap().drive().about().await {
                        Ok((email, _)) => email,
                        Err(e) => {
                            log::warn!("about.get failed: {e}");
                            String::new()
                        }
                    };
                    // Switching to another account: forget the old mapping
                    // (local notes stay and are merged into the new Drive).
                    if let Some(c) = self.db.as_mut() {
                        let prev = db::get_meta(c, keys::ACCOUNT_EMAIL).ok().flatten();
                        if let Some(prev) = prev
                            && !email.is_empty()
                            && prev != email
                        {
                            let _ = db::reset_remote_mapping(c);
                            db::log(c, "info", &msg.account_changed(&prev, &email));
                        }
                        if !email.is_empty() {
                            let _ = db::set_meta(c, keys::ACCOUNT_EMAIL, &email);
                        }
                    }
                    // The engine has its own connection; rebuild so it sees the reset.
                    self.build_engine(refresh.clone());
                    if let Some(e) = &self.engine {
                        e.drive()
                            .auth()
                            .seed_access_token(tokens.access_token, tokens.expires_in)
                            .await;
                    }
                    let stored = token_store::save_refresh_token(&refresh);
                    self.memory_token = stored.is_err().then_some(refresh);
                    self.update(|s| {
                        s.state = SyncState::Connected;
                        s.account = Some(email.clone());
                        if let Err(e) = &stored {
                            s.last_error = Some(msg.no_keyring(e));
                        }
                    });
                    self.refresh_db_status();
                    self.schedule_now();
                }
            }
            Err(e) => {
                self.update(|s| {
                    s.state = prev_state;
                    if !matches!(e, SignInError::Cancelled) {
                        s.last_error = Some(msg.sign_in_error(&e));
                    }
                });
            }
        }
        for c in deferred {
            if !Box::pin(self.handle(c, rx)).await {
                return false;
            }
        }
        true
    }

    async fn sign_out(&mut self, revoke: bool) {
        if let Some(e) = &self.engine
            && revoke
            && let Err(err) = e.drive().auth().revoke().await
        {
            log::warn!("revoke failed: {err}");
        }
        let _ = token_store::delete_refresh_token();
        self.memory_token = None;
        self.engine = None;
        self.next_sync = None;
        if let Some(c) = &self.db {
            db::log(c, "info", &self.msg().signed_out());
        }
        self.update(|s| {
            s.state = SyncState::LocalOnly;
            s.account = None;
            s.pending = 0;
            s.last_error = None;
            s.mass_delete = None;
        });
        self.refresh_db_status();
    }

    async fn run_sync(&mut self) {
        let msg = self.msg();
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        if self.settings.paused {
            return;
        }
        self.status.lock().unwrap().state = SyncState::Syncing;
        (self.notify)();
        let allow = std::mem::take(&mut self.allow_mass_delete);
        let result = engine.sync(allow).await;
        let pending_after = |e: &mut SyncEngine| e.pending_count().unwrap_or(0);
        match result {
            Ok(report) => {
                self.backoff = 0;
                let pending = if report.failed > 0 {
                    pending_after(engine)
                } else {
                    0
                };
                let changed = !report.changed_local_paths.is_empty();
                self.update(|s| {
                    s.pending = pending;
                    s.last_error = if report.failed > 0 {
                        Some(msg.items_failed(report.failed))
                    } else {
                        None
                    };
                    s.mass_delete = None;
                    if changed {
                        s.local_generation += 1;
                    }
                });
                self.refresh_db_status();
                let has_conflicts = !self.status.lock().unwrap().conflicts.is_empty();
                self.update(|s| {
                    s.state = if has_conflicts {
                        SyncState::Conflict
                    } else {
                        SyncState::Synced
                    };
                });
                let interval = self.settings.interval;
                if self.settings.auto_sync {
                    self.schedule_in(interval);
                }
            }
            Err(err) => {
                let pending = pending_after(engine);
                let (state, retry) = match &err {
                    SyncError::Drive(DriveError::AuthRequired(_)) => {
                        (SyncState::AuthRequired, None)
                    }
                    SyncError::Drive(e) if e.is_offline() => {
                        (SyncState::Offline, Some(self.backoff_delay()))
                    }
                    SyncError::Drive(e) if e.is_transient() => {
                        (SyncState::Error, Some(self.backoff_delay()))
                    }
                    SyncError::MassDeletion { .. } => (SyncState::NeedsConfirmation, None),
                    _ => (SyncState::Error, Some(self.settings.interval)),
                };
                let mass = match &err {
                    SyncError::MassDeletion { count, total } => Some((*count, *total)),
                    _ => None,
                };
                if let Some(c) = &self.db
                    && !matches!(state, SyncState::Offline)
                {
                    db::log(c, "error", &msg.sync_error(&err));
                }
                self.update(|s| {
                    s.state = state;
                    s.pending = pending;
                    s.mass_delete = mass;
                    s.last_error = Some(msg.sync_error(&err));
                });
                self.refresh_db_status();
                if let Some(d) = retry
                    && self.settings.auto_sync
                {
                    self.backoff += 1;
                    self.next_sync = Some(Instant::now() + d);
                }
            }
        }
    }

    fn backoff_delay(&self) -> Duration {
        let secs = 30u64.saturating_mul(1 << self.backoff.min(5));
        Duration::from_secs(secs.min(600))
    }
}
