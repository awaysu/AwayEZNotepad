#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use away_ez_notepad::app::AwezApp;
use away_ez_notepad::config::{AppPaths, Settings};
use std::fs::OpenOptions;

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("away_ez_notepad=info,warn"),
    )
    .init();

    let mut paths = match AppPaths::discover() {
        Ok(p) => p,
        Err(e) => {
            fatal(&format!("Cannot determine data folders: {e:#}"));
            std::process::exit(1);
        }
    };
    let settings = Settings::load(&paths.config_file);
    paths.apply_settings(&settings);
    if let Err(e) = paths.ensure_dirs() {
        fatal(&format!("{e:#}"));
        std::process::exit(1);
    }

    // Single instance (the C# version refused to start twice as well). An
    // OS file lock is released automatically if the process crashes.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.lock_file());
    let _lock = match lock {
        Ok(f) => match f.try_lock() {
            Ok(()) => Some(f),
            Err(_) => {
                let msg = away_ez_notepad::i18n::strings(settings.language).already_running;
                fatal(msg);
                return Ok(());
            }
        },
        Err(e) => {
            log::warn!("cannot create lock file: {e}");
            None
        }
    };

    // macOS: the default (empty) icon keeps the one in the .app bundle, which has Apple's margins.
    let icon = if cfg!(target_os = "macos") {
        Some(egui::IconData::default())
    } else {
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok()
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("AwayEZNotepad")
        .with_app_id("AwayEZNotepad")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([720.0, 420.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let state_file = paths.internal_dir.join("window_state.ron");
    if !state_file.exists() {
        // First start: maximized, like the C# version.
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: true,
        persistence_path: Some(state_file),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "AwayEZNotepad",
        options,
        Box::new(move |cc| Ok(Box::new(AwezApp::new(cc, paths, settings)))),
    )
}

fn fatal(msg: &str) {
    log::error!("{msg}");
    rfd::MessageDialog::new()
        .set_title("AwayEZNotepad")
        .set_description(msg)
        .set_level(rfd::MessageLevel::Warning)
        .show();
}
