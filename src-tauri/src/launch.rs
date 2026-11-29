// Opening things: websites (in a NEW browser window instead of tabs in an
// existing one), terminals, folders and files.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

/// Starts a program without waiting for it and without tying it to this app.
fn spawn_detached(mut command: Command) -> bool {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flash
    }
    match command.spawn() {
        Ok(mut child) => {
            // Reap the child when it ends so no zombie process is left behind
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn is_http_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "http" || u.scheme() == "https")
}

/// Opens the rest of the URLs a moment later (Firefox needs its new window to exist first).
fn spawn_later(program: String, urls: Vec<String>) {
    if urls.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        let mut command = Command::new(program);
        command.args(urls);
        spawn_detached(command);
    });
}

// ---- macOS ----

const MAC_CHROMIUM_PATHS: [(&str, &str); 6] = [
    ("com.google.chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
    ("com.microsoft.edgemac", "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
    ("com.brave.browser", "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
    ("com.vivaldi.vivaldi", "/Applications/Vivaldi.app/Contents/MacOS/Vivaldi"),
    ("com.operasoftware.opera", "/Applications/Opera.app/Contents/MacOS/Opera"),
    ("org.chromium.chromium", "/Applications/Chromium.app/Contents/MacOS/Chromium"),
];

fn mac_default_browser_id() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let plist = format!(
        "{home}/Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist"
    );
    let json: Value =
        serde_json::from_str(&run("plutil", &["-convert", "json", "-o", "-", &plist])?).ok()?;
    let handler = json.get("LSHandlers")?.as_array()?.iter().find(|h| {
        matches!(
            h.get("LSHandlerURLScheme").and_then(Value::as_str),
            Some("https" | "http")
        )
    })?;
    ["LSHandlerRoleAll", "LSHandlerRoleViewer"]
        .iter()
        .find_map(|key| handler.get(*key).and_then(Value::as_str))
        .map(str::to_lowercase)
}

/// AppleScript string literal ("…" with \ and " escaped).
fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn osascript(lines: &[String]) -> bool {
    let mut command = Command::new("osascript");
    for line in lines {
        command.arg("-e").arg(line);
    }
    spawn_detached(command)
}

fn open_in_new_window_mac(urls: &[String]) -> bool {
    let Some(id) = mac_default_browser_id() else {
        return false;
    };
    if let Some((_, binary)) = MAC_CHROMIUM_PATHS.iter().find(|(bundle, _)| *bundle == id) {
        if Path::new(binary).exists() {
            let mut command = Command::new(binary);
            command.arg("--new-window").args(urls);
            return spawn_detached(command);
        }
    }
    if id.contains("safari") {
        let mut lines = vec![
            "tell application \"Safari\"".to_owned(),
            "activate".to_owned(),
            format!(
                "make new document with properties {{URL:{}}}",
                applescript_string(&urls[0])
            ),
        ];
        for url in &urls[1..] {
            lines.push(format!(
                "tell front window to set current tab to (make new tab with properties {{URL:{}}})",
                applescript_string(url)
            ));
        }
        lines.push("end tell".to_owned());
        return osascript(&lines);
    }
    if id.contains("firefox") {
        let firefox = "/Applications/Firefox.app/Contents/MacOS/firefox";
        if Path::new(firefox).exists() {
            let mut command = Command::new(firefox);
            command.arg("--new-window").arg(&urls[0]);
            if spawn_detached(command) {
                spawn_later(firefox.to_owned(), urls[1..].to_vec());
                return true;
            }
        }
    }
    false
}

// ---- Windows ----

/// Full path of a browser, looked up the same way `start chrome` finds it.
fn win_app_path(exe: &str) -> Option<String> {
    ["HKCU", "HKLM"].iter().find_map(|root| {
        let key = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}.exe");
        let output = run("reg", &["query", &key, "/ve"])?;
        let line = output.lines().find(|l| l.contains("REG_SZ"))?;
        let path = line.split("REG_SZ").nth(1)?.trim().trim_matches('"').to_owned();
        Path::new(&path).exists().then_some(path)
    })
}

fn open_in_new_window_win(urls: &[String]) -> bool {
    let Some(output) = run(
        "reg",
        &[
            "query",
            r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
            "/v",
            "ProgId",
        ],
    ) else {
        return false;
    };
    let prog_id = output.to_lowercase();
    let exe = [
        ("chromehtml", "chrome"),
        ("msedgehtm", "msedge"),
        ("brave", "brave"),
        ("opera", "opera"),
        ("vivaldi", "vivaldi"),
        ("firefox", "firefox"),
    ]
    .iter()
    .find(|(marker, _)| prog_id.contains(marker))
    .map(|(_, exe)| *exe);
    let Some(path) = exe.and_then(win_app_path) else {
        return false;
    };
    let mut command = Command::new(path);
    command.arg("--new-window").args(urls);
    spawn_detached(command)
}

// ---- Linux ----

fn open_in_new_window_linux(urls: &[String]) -> bool {
    let Some(output) = run("xdg-settings", &["get", "default-web-browser"]) else {
        return false;
    };
    let desktop_file = output.trim().to_lowercase();
    let exe = [
        ("google-chrome", "google-chrome"),
        ("chromium", "chromium"),
        ("microsoft-edge", "microsoft-edge"),
        ("brave", "brave-browser"),
        ("vivaldi", "vivaldi"),
        ("opera", "opera"),
        ("firefox", "firefox"),
    ]
    .iter()
    .find(|(marker, _)| desktop_file.contains(marker))
    .map(|(_, exe)| *exe);
    let Some(exe) = exe else { return false };
    let mut command = Command::new(exe);
    command.arg("--new-window");
    if exe == "firefox" {
        command.arg(&urls[0]);
    } else {
        command.args(urls);
    }
    if !spawn_detached(command) {
        return false;
    }
    if exe == "firefox" {
        spawn_later(exe.to_owned(), urls[1..].to_vec());
    }
    true
}

pub fn open_urls(urls: &[String], new_window: bool) -> usize {
    let valid: Vec<String> = urls.iter().filter(|u| is_http_url(u)).cloned().collect();
    if valid.is_empty() {
        return 0;
    }
    if new_window {
        let opened = if cfg!(target_os = "macos") {
            open_in_new_window_mac(&valid)
        } else if cfg!(windows) {
            open_in_new_window_win(&valid)
        } else {
            open_in_new_window_linux(&valid)
        };
        if opened {
            return valid.len();
        }
    }
    // Default behaviour: hand every URL to the system's default browser
    for url in &valid {
        let _ = tauri_plugin_opener::open_url(url, None::<&str>);
    }
    valid.len()
}

// ---- Workspace items: terminals, folders, files ----

fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn open_terminal_at(dir: &str, command: &str) {
    if cfg!(target_os = "macos") {
        let inner = if command.is_empty() {
            format!("cd {}", single_quoted(dir))
        } else {
            format!("cd {} && {command}", single_quoted(dir))
        };
        osascript(&[
            "tell application \"Terminal\"".to_owned(),
            "activate".to_owned(),
            format!("do script {}", applescript_string(&inner)),
            "end tell".to_owned(),
        ]);
    } else if cfg!(windows) {
        open_terminal_windows(dir, command);
    } else {
        // Linux: try common terminal emulators until one of them exists
        let inner = if command.is_empty() {
            format!("cd {} && exec \"$SHELL\"", single_quoted(dir))
        } else {
            format!("cd {} && {command}; exec \"$SHELL\"", single_quoted(dir))
        };
        let candidates: [(&str, &[&str]); 5] = [
            ("x-terminal-emulator", &["-e", "bash", "-c"]),
            ("gnome-terminal", &["--", "bash", "-c"]),
            ("konsole", &["-e", "bash", "-c"]),
            ("xfce4-terminal", &["-x", "bash", "-c"]),
            ("xterm", &["-e", "bash", "-c"]),
        ];
        for (program, args) in candidates {
            let mut cmd = Command::new(program);
            cmd.args(args).arg(&inner);
            if spawn_detached(cmd) {
                break;
            }
        }
    }
}

#[cfg(windows)]
fn open_terminal_windows(dir: &str, command: &str) {
    use std::os::windows::process::CommandExt;
    let inner = if command.is_empty() {
        format!("cd /d \"{dir}\"")
    } else {
        format!("cd /d \"{dir}\" && {command}")
    };
    let mut cmd = Command::new("cmd");
    // cmd.exe has its own quoting rules — pass the command line through untouched
    cmd.raw_arg(format!("/c start \"\" cmd /K \"{inner}\""));
    spawn_detached(cmd);
}

#[cfg(not(windows))]
fn open_terminal_windows(_dir: &str, _command: &str) {}

pub fn open_items(items: &[Value]) -> usize {
    let mut opened = 0;
    for item in items.iter().take(50) {
        let Some(path) = item.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) else {
            continue;
        };
        match item.get("type").and_then(Value::as_str) {
            Some("terminal") => {
                let command = item.get("command").and_then(Value::as_str).unwrap_or("");
                open_terminal_at(path, command);
                opened += 1;
            }
            Some("folder" | "file") => {
                let _ = tauri_plugin_opener::open_path(path, None::<&str>);
                opened += 1;
            }
            _ => {}
        }
    }
    opened
}
