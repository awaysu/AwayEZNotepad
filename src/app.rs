//! Application state and top-level layout.
//!
//! The UI thread only does short, local operations (reading/saving a single
//! note, renames). Tree scans, search, backup/restore, import and all
//! network work run on background threads and report back via channels.

use crate::backup::{RestorePreview, RestoreReport};
use crate::config::{AppPaths, Settings, StartupOpen};
use crate::i18n::{self, Strings};
use crate::legacy::{ImportPlan, ImportReport};
use crate::notes::manager::build_tree;
use crate::notes::search::{SearchEvent, SearchHandle, SearchHit};
use crate::notes::watcher::NotesWatcher;
use crate::notes::{FsLock, NoteManager, RelPath, TreeNode};
use crate::sync::conflict::ConflictCopy;
use crate::sync::database::DbMoveJournal;
use crate::sync::{Command, SharedStatus, SyncState, SyncWorker, WorkerSettings};
use crate::ui;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Files above this size open with a performance warning.
pub const LARGE_FILE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum External {
    None,
    /// Changed on disk while the buffer has unsaved edits.
    ChangedWhileDirty,
    /// Deleted or moved away on disk.
    Deleted,
}

pub struct Doc {
    pub rel: RelPath,
    pub text: String,
    pub editing: bool,
    pub dirty: bool,
    pub had_bom: bool,
    pub lossy: bool,
    pub lossy_confirmed: bool,
    /// SHA-256 of the file on disk when loaded / last saved.
    pub disk_sha: Option<String>,
    pub external: External,
    pub large: bool,
}

/// What to do after the "unsaved changes" prompt.
#[derive(Clone, Debug)]
pub enum After {
    Open(RelPath, Option<(usize, usize)>),
    NewNote(Option<RelPath>),
    Quit,
    Reload,
    CloseDoc,
}

pub enum BgMsg {
    Tree(Vec<TreeNode>),
    FsChanged(Vec<RelPath>),
    BackupDone(Result<PathBuf, String>),
    RestorePreview(Result<RestorePreview, String>),
    RestoreDone(Result<RestoreReport, String>),
    ImportPlan(Result<ImportPlan, String>),
    ImportDone(ImportReport, bool),
    ConflictCopies(Vec<ConflictCopy>),
    UpdateChecked(Result<crate::update::UpdateInfo, String>),
}

#[derive(Default)]
pub struct SearchUi {
    pub query: String,
    pub results: Vec<SearchHit>,
    pub running: Option<SearchHandle>,
    pub next_id: u64,
    pub message: String,
    pub focus: bool,
    /// Keyword highlighted in the editor.
    pub highlight: Option<(String, bool)>,
}

#[derive(Default)]
pub struct EditorUi {
    /// Select this char range on the next frame and scroll to it.
    pub pending_select: Option<(usize, usize)>,
    /// Put this char range back as the selection after the editor is drawn,
    /// without scrolling (e.g. after the toolbar's Copy took focus away).
    pub restore_select: Option<std::ops::Range<usize>>,
    pub line: usize,
    pub col: usize,
    pub cursor_char: usize,
    pub focus: bool,
    pub insert: Option<&'static str>,
}

pub struct AwezApp {
    pub(crate) paths: AppPaths,
    pub(crate) settings: Settings,
    pub(crate) settings_dirty: bool,
    pub(crate) mgr: NoteManager,
    pub(crate) fs_lock: FsLock,
    pub(crate) tree: Vec<TreeNode>,
    pub(crate) bg_tx: Sender<BgMsg>,
    bg_rx: Receiver<BgMsg>,
    pub(crate) search_tx: Sender<SearchEvent>,
    search_rx: Receiver<SearchEvent>,
    pub(crate) doc: Option<Doc>,
    pub(crate) editor: EditorUi,
    pub(crate) search: SearchUi,
    pub(crate) sync: Option<SyncWorker>,
    pub(crate) status: SharedStatus,
    seen_generation: u64,
    watcher: Option<NotesWatcher>,
    pub(crate) dialog: Option<ui::dialogs::Dialog>,
    pub(crate) toast: Option<(String, f64)>,
    /// Last window title sent to the OS; see `ui()`.
    last_title: String,
    /// Ctrl + mouse wheel notches not yet turned into a font size step.
    wheel_zoom: f32,
    pub(crate) busy: Option<String>,
    pub(crate) selected: Option<RelPath>,
    pub(crate) ctx: egui::Context,
    allow_close: bool,
    pub(crate) show_about: bool,
    /// About window's update check: None = not run, Some(None) = running.
    pub(crate) update_check: Option<Option<Result<crate::update::UpdateInfo, String>>>,
    pub(crate) show_sync_panel: bool,
    pub(crate) settings_ui: Option<ui::settings::SettingsDraft>,
    pub(crate) conflicts_ui: Option<ui::conflicts::ConflictsUi>,
    pub(crate) mass_delete_prompted: bool,
    /// Expanded folders in the tree (case-folded paths).
    pub(crate) open_folders: HashSet<String>,
    /// CJK font in use (shown in About).
    pub(crate) font_desc: String,
}

impl AwezApp {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: AppPaths, settings: Settings) -> Self {
        let ctx = cc.egui_ctx.clone();
        let font_desc = ui::fonts::setup_fonts(&ctx);
        ui::theme::setup_style(&ctx, settings.color_scheme);
        ui::theme::apply_theme(&ctx, settings.theme);

        let fs_lock: FsLock = Default::default();
        let mgr = Self::make_manager(&paths, &fs_lock);
        let (bg_tx, bg_rx) = channel();
        let (search_tx, search_rx) = channel();
        let status = SharedStatus::default();
        let mut app = AwezApp {
            paths,
            settings,
            settings_dirty: false,
            mgr,
            fs_lock,
            tree: Vec::new(),
            bg_tx,
            bg_rx,
            search_tx,
            search_rx,
            doc: None,
            editor: EditorUi::default(),
            search: SearchUi::default(),
            sync: None,
            status,
            seen_generation: 0,
            watcher: None,
            dialog: None,
            toast: None,
            last_title: String::new(),
            wheel_zoom: 0.0,
            busy: None,
            selected: None,
            ctx,
            allow_close: false,
            show_about: false,
            update_check: None,
            show_sync_panel: false,
            settings_ui: None,
            conflicts_ui: None,
            mass_delete_prompted: false,
            open_folders: HashSet::new(),
            font_desc,
        };
        app.start_watcher();
        app.start_sync();
        app.refresh_tree();
        app.open_startup_note();
        app
    }

    fn make_manager(paths: &AppPaths, fs_lock: &FsLock) -> NoteManager {
        let mut mgr = NoteManager::new(paths.notes_dir.clone(), paths.app_trash(), fs_lock.clone());
        if let Err(e) = mgr.ensure_root() {
            log::error!("{e:#}");
        }
        match DbMoveJournal::open(&paths.sync_db()) {
            Ok(j) => mgr.set_journal(Box::new(j)),
            Err(e) => log::error!("move journal unavailable: {e:#}"),
        }
        crate::notes::storage::cleanup_temp_files(&paths.notes_dir);
        mgr
    }

    pub(crate) fn t(&self) -> &'static Strings {
        i18n::strings(self.settings.language)
    }

    pub(crate) fn worker_settings(&self) -> WorkerSettings {
        WorkerSettings {
            notes_root: self.paths.notes_dir.clone(),
            app_trash: self.paths.app_trash(),
            device: self.settings.sync.device_label(),
            max_file_bytes: self.settings.sync.max_file_mb as u64 * 1024 * 1024,
            auto_sync: self.settings.sync.auto_sync,
            interval: Duration::from_secs(self.settings.sync.interval_minutes as u64 * 60),
            paused: self.settings.sync.paused,
            google: self.settings.google.clone(),
            language: self.settings.language,
        }
    }

    fn start_sync(&mut self) {
        let ctx = self.ctx.clone();
        self.sync = Some(SyncWorker::spawn(
            self.paths.sync_db(),
            self.worker_settings(),
            self.fs_lock.clone(),
            self.status.clone(),
            std::sync::Arc::new(move || ctx.request_repaint()),
        ));
    }

    pub(crate) fn send_sync(&self, cmd: Command) {
        if let Some(s) = &self.sync {
            s.send(cmd);
        }
    }

    pub(crate) fn start_watcher(&mut self) {
        let tx = self.bg_tx.clone();
        let ctx = self.ctx.clone();
        self.watcher = match NotesWatcher::start(self.paths.notes_dir.clone(), move |paths| {
            let _ = tx.send(BgMsg::FsChanged(paths));
            ctx.request_repaint();
        }) {
            Ok(w) => Some(w),
            Err(e) => {
                log::warn!("file watcher unavailable: {e}");
                None
            }
        };
    }

    /// Rebuild the tree on a background thread.
    pub(crate) fn refresh_tree(&self) {
        let root = self.paths.notes_dir.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(BgMsg::Tree(build_tree(&root)));
            ctx.request_repaint();
        });
    }

    pub(crate) fn spawn_bg(&self, f: impl FnOnce() -> BgMsg + Send + 'static) {
        let tx = self.bg_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    pub(crate) fn notify(&mut self, msg: impl Into<String>) {
        let now = self.ctx.input(|i| i.time);
        self.toast = Some((msg.into(), now));
        // Status messages fade after 3 s, like the C# status bar.
        self.ctx.request_repaint_after(Duration::from_secs(3));
    }

    pub(crate) fn error(&mut self, msg: impl Into<String>) {
        let title = self.t().error.to_string();
        self.dialog = Some(ui::dialogs::Dialog::Message {
            title,
            body: msg.into(),
        });
    }

    pub(crate) fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
    }

    pub(crate) fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths.config_file) {
            log::error!("saving settings: {e:#}");
        }
        self.settings_dirty = false;
    }

    // ------------------------------------------------------------ documents

    fn open_startup_note(&mut self) {
        let last = RelPath::parse(&self.settings.last_opened).filter(|r| self.mgr.abs(r).is_file());
        match (self.settings.startup_open, last) {
            (StartupOpen::LastNote, Some(rel)) => self.load_doc(&rel),
            _ => self.open_todo(),
        }
    }

    pub(crate) fn open_todo(&mut self) {
        match self.mgr.ensure_todo() {
            Ok(rel) => self.request_open(rel, None),
            Err(e) => self.notify(format!("Error: {e:#}")),
        }
    }

    /// Open a note, asking first if the current one has unsaved edits.
    pub(crate) fn request_open(&mut self, rel: RelPath, select: Option<(usize, usize)>) {
        if let Some(d) = &self.doc
            && d.rel == rel
        {
            if select.is_some() {
                self.editor.pending_select = select;
            }
            self.selected = Some(rel);
            return;
        }
        if self.doc.as_ref().is_some_and(|d| d.dirty) {
            self.dialog = Some(ui::dialogs::Dialog::Unsaved {
                after: After::Open(rel, select),
            });
            return;
        }
        self.load_doc(&rel);
        if self.doc.as_ref().is_some_and(|d| d.rel == rel) {
            self.editor.pending_select = select;
        }
    }

    pub(crate) fn load_doc(&mut self, rel: &RelPath) {
        match self.mgr.read(rel) {
            Ok(tf) => {
                let large = tf.text.len() > LARGE_FILE_BYTES;
                self.doc = Some(Doc {
                    rel: rel.clone(),
                    text: tf.text,
                    editing: false,
                    dirty: false,
                    had_bom: tf.had_bom,
                    lossy: tf.lossy,
                    lossy_confirmed: false,
                    disk_sha: Some(tf.sha256),
                    external: External::None,
                    large,
                });
                self.editor = EditorUi::default();
                self.selected = Some(rel.clone());
                self.reveal_in_tree(rel);
                self.settings.last_opened = rel.to_string();
                self.mark_settings_dirty();
                if large {
                    let m = self.t().large_file_warning.to_string();
                    self.notify(m);
                }
            }
            Err(e) => self.notify(format!("Error: {e:#}")),
        }
    }

    pub(crate) fn begin_edit(&mut self) {
        let Some(d) = &mut self.doc else { return };
        if d.lossy && !d.lossy_confirmed {
            self.dialog = Some(ui::dialogs::Dialog::ConfirmLossyEdit);
            return;
        }
        d.editing = true;
        self.editor.focus = true;
    }

    /// Save; checks that the file was not changed on disk behind our back.
    pub(crate) fn save_doc(&mut self, force: bool) -> bool {
        let Some(d) = &self.doc else { return false };
        if !d.editing && !d.dirty {
            return true;
        }
        let current = self.mgr.disk_hash(&d.rel);
        if !force && current.is_some() && current != d.disk_sha {
            self.dialog = Some(ui::dialogs::Dialog::DiskConflict);
            return false;
        }
        let rel = d.rel.clone();
        let text = d.text.clone();
        let bom = d.had_bom;
        match self.mgr.save(&rel, &text, bom) {
            Ok(sha) => {
                let d = self.doc.as_mut().unwrap();
                d.disk_sha = Some(sha);
                d.dirty = false;
                d.editing = false;
                d.external = External::None;
                d.lossy = false;
                let m = self.t().saved.to_string();
                self.notify(m);
                self.send_sync(Command::LocalChanged);
                true
            }
            Err(e) => {
                self.error(format!("{e:#}"));
                false
            }
        }
    }

    /// Save the buffer under a new name next to the original.
    pub(crate) fn save_doc_as_copy(&mut self) {
        let Some(d) = &self.doc else { return };
        let parent = d.rel.parent();
        let (stem, ext) = crate::notes::paths::split_ext(d.rel.file_name());
        let mut i = 2;
        let rel = loop {
            let cand = RelPath::child_of(parent.as_ref(), &format!("{stem} (copy {i}){ext}"));
            if !self.mgr.abs(&cand).exists() {
                break cand;
            }
            i += 1;
        };
        let text = d.text.clone();
        let bom = d.had_bom;
        match self.mgr.save(&rel, &text, bom) {
            Ok(_) => {
                self.doc = None;
                self.load_doc(&rel);
                self.refresh_tree();
                self.send_sync(Command::LocalChanged);
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    pub(crate) fn cancel_edit(&mut self) {
        if let Some(d) = &self.doc {
            let rel = d.rel.clone();
            if self.mgr.abs(&rel).is_file() {
                self.load_doc(&rel);
            } else {
                self.doc = None;
            }
        }
    }

    pub(crate) fn run_after(&mut self, after: After) {
        match after {
            After::Open(rel, sel) => {
                if let Some(d) = &mut self.doc {
                    d.dirty = false;
                }
                self.request_open(rel, sel);
            }
            After::NewNote(dir) => self.prompt_new_note(dir),
            After::Quit => {
                self.allow_close = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            After::Reload => self.cancel_edit(),
            After::CloseDoc => self.doc = None,
        }
    }

    pub(crate) fn prompt_new_note(&mut self, dir: Option<RelPath>) {
        let t = self.t();
        self.dialog = Some(ui::dialogs::Dialog::Input {
            purpose: ui::dialogs::InputPurpose::NewNote(dir),
            title: t.new_note.into(),
            prompt: t.file_name.into(),
            value: crate::notes::NEW_FILE_NAME.into(),
        });
    }

    /// React to files changed on disk (other programs, restore, sync).
    fn on_fs_changed(&mut self, paths: Vec<RelPath>) {
        self.refresh_tree();
        self.send_sync(Command::LocalChanged);
        let Some(d) = &self.doc else { return };
        let rel = d.rel.clone();
        if !paths.is_empty() && !paths.iter().any(|p| p == &rel || rel.is_within(p)) {
            return;
        }
        self.check_open_doc_on_disk();
    }

    pub(crate) fn check_open_doc_on_disk(&mut self) {
        let Some(d) = &self.doc else { return };
        let rel = d.rel.clone();
        let current = self.mgr.disk_hash(&rel);
        let d = self.doc.as_mut().unwrap();
        match current {
            None => d.external = External::Deleted,
            Some(sha) if Some(&sha) != d.disk_sha.as_ref() => {
                if d.dirty {
                    d.external = External::ChangedWhileDirty;
                } else {
                    // Clean buffer: follow the disk silently (keeps cursor).
                    let editing = d.editing;
                    let sel = self.editor.cursor_char;
                    self.load_doc(&rel);
                    if let Some(d) = &mut self.doc {
                        d.editing = editing;
                    }
                    self.editor.pending_select = Some((sel, 0));
                }
            }
            _ => {
                if d.external == External::Deleted {
                    d.external = External::None;
                }
            }
        }
    }

    // ------------------------------------------------------------ background messages

    fn poll_background(&mut self) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMsg::Tree(t) => self.tree = t,
                BgMsg::FsChanged(p) => self.on_fs_changed(p),
                BgMsg::UpdateChecked(r) => {
                    self.update_check = Some(Some(r));
                }
                BgMsg::BackupDone(r) => {
                    self.busy = None;
                    let t = self.t();
                    match r {
                        Ok(p) => {
                            self.dialog = Some(ui::dialogs::Dialog::Message {
                                title: t.backup.into(),
                                body: format!("{}{}", t.backup_done, p.display()),
                            });
                            let _ = crate::utils::reveal_in_file_manager(&p);
                        }
                        Err(e) => self.error(format!("{}{e}", t.backup_failed)),
                    }
                }
                BgMsg::RestorePreview(r) => {
                    self.busy = None;
                    match r {
                        Ok(preview) => {
                            self.dialog = Some(ui::dialogs::Dialog::Restore {
                                preview,
                                overwrite: false,
                            })
                        }
                        Err(e) => self.error(e),
                    }
                }
                BgMsg::RestoreDone(r) => {
                    self.busy = None;
                    match r {
                        Ok(rep) => {
                            let t = self.t();
                            let body = i18n::fmt(
                                t.restore_done,
                                &[
                                    ("w", rep.written.to_string()),
                                    ("s", rep.skipped.to_string()),
                                ],
                            );
                            self.dialog = Some(ui::dialogs::Dialog::Message {
                                title: t.restore_title.into(),
                                body,
                            });
                            self.refresh_tree();
                            self.check_open_doc_on_disk();
                            self.send_sync(Command::LocalChanged);
                        }
                        Err(e) => self.error(e),
                    }
                }
                BgMsg::ImportPlan(r) => {
                    self.busy = None;
                    match r {
                        Ok(plan) => {
                            self.dialog = Some(ui::dialogs::Dialog::Import {
                                plan,
                                apply_settings: true,
                                sync_after: true,
                            })
                        }
                        Err(e) => self.error(e),
                    }
                }
                BgMsg::ImportDone(rep, sync_after) => {
                    self.busy = None;
                    let t = self.t();
                    let mut body = i18n::fmt(
                        t.import_done,
                        &[
                            ("c", rep.copied.to_string()),
                            ("r", rep.renamed.to_string()),
                            ("i", rep.identical.to_string()),
                        ],
                    );
                    for e in &rep.errors {
                        body.push_str(&format!("\n• {e}"));
                    }
                    self.dialog = Some(ui::dialogs::Dialog::Message {
                        title: t.import_title.into(),
                        body,
                    });
                    self.refresh_tree();
                    self.check_open_doc_on_disk();
                    if sync_after {
                        self.send_sync(Command::SyncNow);
                    }
                }
                BgMsg::ConflictCopies(c) => {
                    if let Some(ui) = &mut self.conflicts_ui {
                        ui.copies = c;
                        ui.loading = false;
                    }
                }
            }
        }
        while let Ok(ev) = self.search_rx.try_recv() {
            self.on_search_event(ev);
        }
        // Sync engine changed local files → refresh views.
        let generation = self.status.lock().unwrap().local_generation;
        if generation != self.seen_generation {
            self.seen_generation = generation;
            self.refresh_tree();
            self.check_open_doc_on_disk();
        }
    }

    // ------------------------------------------------------------ settings changes

    /// Point the app at a different Notes folder.
    pub(crate) fn change_notes_dir(&mut self) {
        self.paths.apply_settings(&self.settings);
        self.doc = None;
        self.mgr = Self::make_manager(&self.paths, &self.fs_lock);
        self.watcher = None;
        self.start_watcher();
        self.refresh_tree();
        self.send_sync(Command::UpdateSettings(self.worker_settings()));
        self.open_startup_note();
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.doc.as_ref().is_some_and(|d| d.dirty) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(ui::dialogs::Dialog::Unsaved { after: After::Quit });
            } else {
                self.allow_close = true;
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        if self.dialog.is_some() {
            return;
        }
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let take = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));
        if take(sc(Modifiers::COMMAND, Key::S)) {
            if self.doc.as_ref().is_some_and(|d| d.editing) {
                self.save_doc(false);
            }
        } else if take(sc(Modifiers::COMMAND, Key::N)) {
            self.on_new_note_clicked(None);
        } else if take(sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::F))
            || take(sc(Modifiers::COMMAND, Key::F))
        {
            self.search.focus = true;
            if !self.settings.show_search_panel {
                self.settings.show_search_panel = true;
                self.mark_settings_dirty();
            }
            self.prefill_search_from_selection();
        } else if take(sc(Modifiers::COMMAND, Key::E)) {
            if self.doc.as_ref().is_some_and(|d| !d.editing) {
                self.begin_edit();
            }
        } else if take(sc(Modifiers::COMMAND, Key::Equals))
            || take(sc(Modifiers::COMMAND, Key::Plus))
        {
            self.zoom(2.0);
        } else if take(sc(Modifiers::COMMAND, Key::Minus)) {
            self.zoom(-2.0);
        } else if take(sc(Modifiers::NONE, Key::F5)) {
            self.refresh_tree();
            self.check_open_doc_on_disk();
        } else if take(sc(Modifiers::COMMAND, Key::T)) {
            self.open_todo();
        }
        self.handle_wheel_zoom(ctx);
    }

    /// Ctrl (Cmd on macOS) + mouse wheel changes the font size, 1px per
    /// notch. egui turns ctrl+wheel into zoom instead of scrolling, so the
    /// editor does not scroll at the same time.
    fn handle_wheel_zoom(&mut self, ctx: &egui::Context) {
        let notches: f32 = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if modifiers.command => Some(match unit {
                        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => delta.y,
                        // Touchpads report points: ~50 points per notch.
                        egui::MouseWheelUnit::Point => delta.y / 50.0,
                    }),
                    _ => None,
                })
                .sum()
        });
        if notches == 0.0 {
            return;
        }
        self.wheel_zoom += notches;
        let steps = self.wheel_zoom.trunc();
        if steps != 0.0 {
            self.wheel_zoom -= steps;
            self.zoom(steps);
        }
    }

    pub(crate) fn zoom(&mut self, delta: f32) {
        self.settings.font_size = (self.settings.font_size + delta)
            .clamp(crate::config::MIN_FONT, crate::config::MAX_FONT);
        self.mark_settings_dirty();
    }

    pub(crate) fn on_new_note_clicked(&mut self, dir: Option<RelPath>) {
        if self.doc.as_ref().is_some_and(|d| d.dirty) {
            self.dialog = Some(ui::dialogs::Dialog::Unsaved {
                after: After::NewNote(dir),
            });
        } else {
            self.prompt_new_note(dir);
        }
    }

    pub(crate) fn sync_state(&self) -> SyncState {
        self.status.lock().unwrap().state
    }
}

impl eframe::App for AwezApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_background();
        self.handle_close_request(&ctx);
        self.handle_shortcuts(&ctx);

        let title = match &self.doc {
            Some(d) => format!(
                "AwayEZNotepad - {}{}",
                d.rel,
                if d.dirty { " •" } else { "" }
            ),
            None => format!("AwayEZNotepad v{}", crate::APP_VERSION),
        };
        // Only send when it changes: every viewport command requests a repaint,
        // so sending the title each frame would spin the UI at full frame rate.
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 2)),
            )
            .show(ui, |ui| self.toolbar_ui(ui));
        egui::Panel::bottom("statusbar")
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 3)),
            )
            .show(ui, |ui| self.status_bar_ui(ui));
        egui::Panel::left("tree")
            .resizable(true)
            .default_size(self.settings.left_panel_width)
            .size_range(160.0..=600.0)
            .show(ui, |ui| self.tree_panel_ui(ui));
        if self.settings.show_search_panel {
            egui::Panel::right("search")
                .resizable(true)
                .default_size(self.settings.right_panel_width)
                .size_range(200.0..=700.0)
                .show(ui, |ui| self.search_panel_ui(ui));
        } else {
            egui::Panel::right("search_hidden")
                .resizable(false)
                .exact_size(40.0)
                .show(ui, |ui| self.search_collapsed_ui(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.editor_ui(ui));

        self.windows_ui(&ctx);
        self.dialog_ui(&ctx);
        self.mass_delete_prompt(&ctx);

        if self.settings_dirty {
            self.save_settings();
        }
        // Keep the status (spinner, sync chip) fresh while work is ongoing.
        if self.busy.is_some()
            || self.search.running.is_some()
            || matches!(self.sync_state(), SyncState::Syncing | SyncState::SigningIn)
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.save_settings();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
        if let Some(s) = &mut self.sync {
            s.shutdown();
        }
    }
}
