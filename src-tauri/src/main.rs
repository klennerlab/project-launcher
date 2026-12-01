// Project Launcher — native shell (Tauri).
// The user interface lives in ../src/renderer (HTML/CSS/JS); this file provides
// everything the interface cannot do itself: saving data, opening browsers,
// terminals, folders and files, the tray icon, the global shortcut, dialogs.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data;
mod favicon;
mod launch;
#[cfg(windows)]
mod store;
mod transfer;

use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use data::{AppState, Bounds};

const SHORTCUT: &str = "CommandOrControl+Alt+P";

// ---- Window ----

/// Only restore a saved position if it is still visible on a connected screen.
fn clamp_bounds(app: &AppHandle, b: Option<Bounds>) -> Option<Bounds> {
    let b = b?;
    if !(b.width >= 100.0 && b.height >= 100.0) {
        return None;
    }
    let monitors = app.available_monitors().ok()?;
    let visible = monitors.iter().any(|m| {
        let scale = m.scale_factor();
        let p = m.position().to_logical::<f64>(scale);
        let s = m.size().to_logical::<f64>(scale);
        b.x < p.x + s.width - 40.0
            && b.x + b.width > p.x + 40.0
            && b.y < p.y + s.height - 40.0
            && b.y >= p.y - 10.0
    });
    visible.then_some(b)
}

fn save_bounds(win: &WebviewWindow) {
    if win.is_minimized().unwrap_or(false) {
        return;
    }
    let (Ok(pos), Ok(size), Ok(scale)) = (win.outer_position(), win.inner_size(), win.scale_factor())
    else {
        return;
    };
    if size.width == 0 || size.height == 0 {
        return;
    }
    let p = pos.to_logical::<f64>(scale);
    let s = size.to_logical::<f64>(scale);
    let app = win.app_handle();
    let state = app.state::<AppState>();
    state.data.lock().unwrap().window = Some(Bounds {
        x: p.x,
        y: p.y,
        width: s.width,
        height: s.height,
    });
    data::persist(app);
}

fn create_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let state = app.state::<AppState>();
    let (saved, on_top, locked) = {
        let d = state.data.lock().unwrap();
        (d.window, d.settings.always_on_top, d.settings.locked)
    };
    let saved = clamp_bounds(app, saved);

    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Project Launcher")
        .inner_size(
            saved.map_or(360.0, |b| b.width),
            saved.map_or(540.0, |b| b.height),
        )
        .min_inner_size(220.0, 280.0)
        .decorations(false)
        .maximizable(false)
        .resizable(!locked)
        .always_on_top(on_top)
        .shadow(true)
        // The widget is designed dark. Forcing the dark appearance keeps the
        // frosted-glass background identical for people who use Light Mode.
        .theme(Some(tauri::Theme::Dark))
        // HTML5 drag & drop is used for reordering — keep the native handler out of the way
        .disable_drag_drop_handler()
        .visible(false);

    builder = match saved {
        Some(b) => builder.position(b.x, b.y),
        None => builder.center(),
    };

    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        builder = builder.transparent(true).effects(
            EffectsBuilder::new()
                .effect(Effect::UnderWindowBackground)
                .state(EffectState::Active)
                .radius(22.0)
                .build(),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.background_color(tauri::window::Color(0x1b, 0x1f, 0x2a, 0xff));
    }

    let win = builder.build()?;

    let handle = win.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => save_bounds(&handle),
        // The app lives in the tray/menu bar — closing the window only hides it.
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = handle.hide();
        }
        _ => {}
    });

    win.show()?;
    let _ = win.set_focus();
    Ok(win)
}

fn show_window(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(win) => {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
        None => {
            let _ = create_window(app);
        }
    }
}

fn toggle_window(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(win) if win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false) => {
            let _ = win.hide();
        }
        _ => show_window(app),
    }
}

fn quit(app: &AppHandle) {
    data::flush(app);
    app.exit(0);
}

// ---- Tray & menus ----

fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let (show, quit) = if data::is_german(app) {
        ("Meine Projekte anzeigen", "Beenden")
    } else {
        ("Show My Projects", "Quit")
    };
    Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "show", show, true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", quit, true, None::<&str>)?,
        ],
    )
}

fn update_tray_menu(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let icon_bytes: &[u8] = if cfg!(target_os = "macos") {
        include_bytes!("../icons/tray-mac.png")
    } else {
        include_bytes!("../icons/tray.png")
    };
    let builder = TrayIconBuilder::with_id("main")
        .icon(tauri::image::Image::from_bytes(icon_bytes)?)
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Project Launcher")
        .menu(&tray_menu(app)?)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_window(app),
            "quit" => quit(app),
            _ => {}
        });
    // Windows/Linux: a plain left click on the tray icon brings the widget back
    #[cfg(not(target_os = "macos"))]
    let builder = builder.on_tray_icon_event(|tray, event| {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            show_window(tray.app_handle());
        }
    });
    builder.build(app)?;
    Ok(())
}

/// A proper Edit menu is required on macOS so copy/paste shortcuts and the
/// system emoji panel (Ctrl+Cmd+Space / 🌐 key) work in text fields.
#[cfg(target_os = "macos")]
fn create_app_menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::Submenu;
    let app_menu = Submenu::with_items(
        app,
        "Project Launcher",
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let window_menu = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    app.set_menu(Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])?)?;
    Ok(())
}

// ---- Commands called from the interface (see src/renderer/api.js) ----

#[tauri::command]
fn get_state(app: AppHandle, state: State<AppState>) -> Value {
    let d = state.data.lock().unwrap();
    json!({
        "projects": d.projects,
        "logos": d.logos,
        "settings": d.settings,
        "locale": data::system_locale(),
        "platform": if cfg!(target_os = "macos") { "darwin" } else if cfg!(windows) { "win32" } else { "linux" },
        "version": app.package_info().version.to_string(),
    })
}

#[tauri::command]
fn save_projects(app: AppHandle, state: State<AppState>, projects: Vec<Value>) -> bool {
    state.data.lock().unwrap().projects = projects;
    data::persist(&app);
    true
}

#[tauri::command(async)]
fn open_urls(urls: Vec<String>, new_window: Option<bool>) -> usize {
    launch::open_urls(&urls, new_window.unwrap_or(false))
}

#[tauri::command(async)]
fn open_items(items: Vec<Value>) -> usize {
    launch::open_items(&items)
}

#[tauri::command]
fn open_external(url: String) {
    if url::Url::parse(&url).is_ok_and(|u| u.scheme() == "https") {
        let _ = tauri_plugin_opener::open_url(url, None::<&str>);
    }
}

#[tauri::command]
fn set_pin(app: AppHandle, window: WebviewWindow, state: State<AppState>, value: bool) -> bool {
    state.data.lock().unwrap().settings.always_on_top = value;
    let _ = window.set_always_on_top(value);
    data::persist(&app);
    value
}

#[tauri::command]
fn set_autostart(app: AppHandle, state: State<AppState>, value: bool) -> bool {
    state.data.lock().unwrap().settings.open_at_login = value;
    apply_autostart(&app, value);
    data::persist(&app);
    value
}

/// Runs at every start: if "start at login" is switched on, make sure the
/// system entry exists and points to this copy of the app. Earlier (Electron)
/// versions registered themselves differently and lived in another folder.
fn sync_autostart(app: &AppHandle) {
    // Never register a development build as a login item
    if cfg!(debug_assertions) {
        return;
    }
    let state = app.state::<AppState>();
    if !state.data.lock().unwrap().settings.open_at_login {
        return;
    }
    // Store version: Windows keeps the startup task itself, nothing to repair
    #[cfg(windows)]
    if store::is_packaged() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        if let Ok(login_item) = auto_launch::AutoLaunchBuilder::new()
            .set_macos_launch_mode(auto_launch::MacOSLaunchMode::SMAppService)
            .build()
        {
            if !login_item.is_enabled().unwrap_or(false) {
                let _ = login_item.enable();
            }
            return;
        }
        apply_autostart(&app, true);
    });
}

fn apply_autostart(app: &AppHandle, enable: bool) {
    // macOS 13+: the system's own "Open at Login" list — the same mechanism the
    // earlier (Electron) versions used, so an existing entry stays in sync.
    #[cfg(target_os = "macos")]
    if let Ok(login_item) = auto_launch::AutoLaunchBuilder::new()
        .set_macos_launch_mode(auto_launch::MacOSLaunchMode::SMAppService)
        .build()
    {
        let _ = if enable { login_item.enable() } else { login_item.disable() };
        return;
    }
    // Microsoft Store version: Windows only honours the package's startup task
    #[cfg(windows)]
    if store::is_packaged() {
        store::set_autostart(enable);
        return;
    }
    let autolaunch = app.autolaunch();
    let _ = if enable { autolaunch.enable() } else { autolaunch.disable() };
}

#[tauri::command]
fn set_lock(app: AppHandle, window: WebviewWindow, state: State<AppState>, value: bool) -> bool {
    state.data.lock().unwrap().settings.locked = value;
    // Moving is blocked in the interface (start_drag is not called while locked)
    let _ = window.set_resizable(!value);
    data::persist(&app);
    value
}

#[tauri::command]
fn set_scheme(app: AppHandle, state: State<AppState>, value: String) -> String {
    if value.chars().count() <= 30 {
        state.data.lock().unwrap().settings.scheme = value;
        data::persist(&app);
    }
    let scheme = state.data.lock().unwrap().settings.scheme.clone();
    scheme
}

#[tauri::command]
fn set_language(app: AppHandle, state: State<AppState>, value: Option<String>) -> Option<String> {
    let lang = value.filter(|v| v == "de" || v == "en");
    state.data.lock().unwrap().settings.language = lang.clone();
    data::persist(&app);
    update_tray_menu(&app);
    lang
}

#[tauri::command]
fn set_onboarded(app: AppHandle, state: State<AppState>, value: bool) -> bool {
    state.data.lock().unwrap().settings.onboarded = value;
    data::persist(&app);
    value
}

#[tauri::command(async)]
fn get_favicon(app: AppHandle, hostname: String) -> Option<String> {
    favicon::get(&app, &hostname)
}

#[tauri::command(async)]
fn pick_path(app: AppHandle, window: WebviewWindow, kind: String) -> Option<String> {
    let dialog = app.dialog().file().set_parent(&window);
    let picked = if kind == "folder" {
        dialog.blocking_pick_folder()
    } else {
        dialog.blocking_pick_file()
    };
    Some(picked?.into_path().ok()?.to_string_lossy().into_owned())
}

/// Lets the user choose an image and returns it as a data URL. The interface
/// shrinks it to 128 px and hands the result to `add_logo`.
#[tauri::command(async)]
fn pick_logo(app: AppHandle, window: WebviewWindow) -> Option<String> {
    transfer::pick_logo(&app, &window)
}

#[tauri::command]
fn add_logo(app: AppHandle, state: State<AppState>, data_url: String) -> Value {
    if !data_url.starts_with("data:image/") || data_url.len() > 600_000 {
        return Value::Null;
    }
    let mut d = state.data.lock().unwrap();
    if !d.logos.contains(&data_url) {
        d.logos.push(data_url.clone());
    }
    let logos = d.logos.clone();
    drop(d);
    data::persist(&app);
    json!({ "logos": logos, "picked": data_url })
}

#[tauri::command(async)]
fn read_bookmarks(app: AppHandle) -> Vec<Value> {
    transfer::read_bookmarks(&app)
}

#[tauri::command(async)]
fn export_file(app: AppHandle, window: WebviewWindow) -> bool {
    transfer::export_json(&app, &window)
}

#[tauri::command(async)]
fn export_html(app: AppHandle, window: WebviewWindow) -> bool {
    transfer::export_html(&app, &window)
}

#[tauri::command(async)]
fn import_pick(app: AppHandle, window: WebviewWindow) -> Value {
    transfer::import_pick(&app, &window)
}

#[tauri::command]
fn import_finish(app: AppHandle, include_terminals: bool) -> Value {
    transfer::import_finish(&app, include_terminals)
}

#[tauri::command]
fn import_cancel(state: State<AppState>) {
    *state.pending_import.lock().unwrap() = None;
}

#[tauri::command]
fn start_drag(window: WebviewWindow, state: State<AppState>) {
    if !state.data.lock().unwrap().settings.locked {
        let _ = window.start_dragging();
    }
}

#[tauri::command]
fn hide_window(window: WebviewWindow) {
    let _ = window.hide();
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

fn main() {
    let app = tauri::Builder::default()
        // Must be the first plugin: a second launch only brings the widget to the front
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_window(app)
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_window(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            get_state,
            save_projects,
            open_urls,
            open_items,
            open_external,
            set_pin,
            set_autostart,
            set_lock,
            set_scheme,
            set_language,
            set_onboarded,
            get_favicon,
            pick_path,
            pick_logo,
            add_logo,
            read_bookmarks,
            export_file,
            export_html,
            import_pick,
            import_finish,
            import_cancel,
            start_drag,
            hide_window,
            quit_app
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let path = data::data_file(&handle);
            data::migrate_legacy(&handle, &path);
            app.manage(AppState {
                data: Mutex::new(data::load(&path)),
                path,
                save_generation: AtomicU64::new(0),
                write_lock: Mutex::new(()),
                favicon_failures: Mutex::new(Default::default()),
                pending_import: Mutex::new(None),
            });

            #[cfg(target_os = "macos")]
            create_app_menu(&handle)?;
            create_window(&handle)?;
            // A missing tray (some Linux desktops have none) must not stop the app
            let _ = create_tray(&handle);
            sync_autostart(&handle);

            // Global shortcut: show/hide the widget from anywhere.
            // Another app may own the shortcut — not critical.
            let _ = handle.global_shortcut().register(SHORTCUT);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while starting Project Launcher");

    app.run(|app, event| match event {
        // Keep running in the tray when no window is open
        RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => data::flush(app),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        _ => {}
    });
}
