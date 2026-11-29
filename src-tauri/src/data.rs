// Loading and saving data.json (projects, logos, cached favicons, settings).
// The file format is unchanged from the Electron versions, so existing users
// keep everything.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub always_on_top: bool,
    pub open_at_login: bool,
    pub language: Option<String>,
    pub locked: bool,
    pub scheme: String,
    pub onboarded: bool,
}

#[derive(Serialize, Clone)]
pub struct Data {
    pub projects: Vec<Value>,
    pub logos: Vec<String>,
    pub favicons: Map<String, Value>,
    pub window: Option<Bounds>,
    pub settings: Settings,
}

pub struct AppState {
    pub data: Mutex<Data>,
    pub path: PathBuf,
    pub save_generation: AtomicU64,
    pub write_lock: Mutex<()>,
    pub favicon_failures: Mutex<HashSet<String>>,
    pub pending_import: Mutex<Option<Value>>,
}

pub fn data_file(app: &AppHandle) -> PathBuf {
    // Development only: try things out without touching the real data
    #[cfg(debug_assertions)]
    if let Ok(dir) = std::env::var("PROJECT_LAUNCHER_DATA_DIR") {
        return PathBuf::from(dir).join("data.json");
    }
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data.json")
}

/// One-time migration: up to version 2 the app was built with Electron, which
/// kept data.json in a folder named after the app ("Project Launcher", before
/// the rebranding "My Desktop Order"). Adopt it so existing users keep their
/// projects. Best effort — a fresh start is better than not starting.
pub fn migrate_legacy(app: &AppHandle, target: &Path) {
    if target.exists() || cfg!(debug_assertions) && std::env::var_os("PROJECT_LAUNCHER_DATA_DIR").is_some() {
        return;
    }
    let base = if cfg!(target_os = "linux") {
        app.path().config_dir()
    } else {
        app.path().data_dir()
    };
    let Ok(base) = base else { return };
    for name in ["Project Launcher", "project-launcher", "My Desktop Order", "my-desktop-order"] {
        let legacy = base.join(name).join("data.json");
        if legacy.is_file() {
            if let Some(dir) = target.parent() {
                let _ = fs::create_dir_all(dir);
            }
            let _ = fs::copy(&legacy, target);
            return;
        }
    }
}

/// Reads data.json leniently: every missing or malformed part falls back to
/// its default instead of discarding the whole file.
pub fn load(path: &Path) -> Data {
    let text = fs::read_to_string(path).ok();
    let raw = text
        .as_deref()
        .and_then(|t| serde_json::from_str::<Value>(t).ok());
    if text.is_some() && !matches!(raw, Some(Value::Object(_))) {
        // Unreadable file: keep a copy before it gets overwritten by the next save
        let _ = fs::copy(path, path.with_extension("json.broken"));
    }
    let raw = raw.unwrap_or(Value::Null);
    let settings = raw.get("settings");
    let flag = |key: &str| {
        settings
            .and_then(|s| s.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let text_setting = |key: &str| {
        settings
            .and_then(|s| s.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Data {
        projects: raw
            .get("projects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        logos: raw
            .get("logos")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        favicons: raw
            .get("favicons")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        window: raw
            .get("window")
            .and_then(|w| serde_json::from_value(w.clone()).ok()),
        settings: Settings {
            always_on_top: flag("alwaysOnTop"),
            open_at_login: flag("openAtLogin"),
            language: text_setting("language").filter(|l| l == "de" || l == "en"),
            locked: flag("locked"),
            scheme: text_setting("scheme").unwrap_or_else(|| "steel".into()),
            onboarded: flag("onboarded"),
        },
    }
}

fn write_now(state: &AppState) {
    let _guard = state.write_lock.lock().unwrap();
    let json = {
        let data = state.data.lock().unwrap();
        serde_json::to_string_pretty(&*data)
    };
    let Ok(json) = json else { return };
    if let Some(dir) = state.path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    // Write to a temporary file first so a crash can never leave half a file behind
    let tmp = state.path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, &state.path);
    }
}

/// Saves shortly after the last change (window moves fire many times a second).
pub fn persist(app: &AppHandle) {
    let state = app.state::<AppState>();
    let generation = state.save_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        let state = app.state::<AppState>();
        if state.save_generation.load(Ordering::SeqCst) == generation {
            write_now(&state);
        }
    });
}

/// Saves immediately (used when quitting).
pub fn flush(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.save_generation.fetch_add(1, Ordering::SeqCst);
        write_now(&state);
    }
}

pub fn system_locale() -> String {
    sys_locale::get_locale().unwrap_or_else(|| "en".into())
}

pub fn is_german(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let language = state.data.lock().unwrap().settings.language.clone();
    language
        .unwrap_or_else(|| system_locale().to_lowercase())
        .starts_with("de")
}
