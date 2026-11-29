// Getting data in and out: browser bookmarks, JSON backup, HTML list, logos.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::data::{self, AppState};

fn is_http_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "http" || u.scheme() == "https")
}

fn truncate(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{nanos:x}{:x}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

// ---- Logos ----

pub fn pick_logo(app: &AppHandle, window: &WebviewWindow) -> Option<String> {
    let path = app
        .dialog()
        .file()
        .set_parent(window)
        .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp", "bmp"])
        .blocking_pick_file()?
        .into_path()
        .ok()?;
    let mime = match path.extension()?.to_str()?.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => return None,
    };
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() > 25 * 1024 * 1024 {
        return None;
    }
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

// ---- Bookmarks import (Chrome / Edge / Brave — read from their local files) ----

fn chromium_bookmark_files(app: &AppHandle) -> Vec<(&'static str, String, PathBuf)> {
    let home = app.path().home_dir().unwrap_or_default();
    let bases: Vec<(&'static str, PathBuf)> = if cfg!(target_os = "macos") {
        let support = home.join("Library/Application Support");
        vec![
            ("Chrome", support.join("Google/Chrome")),
            ("Edge", support.join("Microsoft Edge")),
            ("Brave", support.join("BraveSoftware/Brave-Browser")),
        ]
    } else if cfg!(windows) {
        let local = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default());
        vec![
            ("Chrome", local.join("Google/Chrome/User Data")),
            ("Edge", local.join("Microsoft/Edge/User Data")),
            ("Brave", local.join("BraveSoftware/Brave-Browser/User Data")),
        ]
    } else {
        vec![
            ("Chrome", home.join(".config/google-chrome")),
            ("Chromium", home.join(".config/chromium")),
            ("Edge", home.join(".config/microsoft-edge")),
            ("Brave", home.join(".config/BraveSoftware/Brave-Browser")),
        ]
    };

    let mut files = Vec::new();
    for (browser, base) in bases {
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        let mut profiles: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| {
                name == "Default"
                    || name
                        .strip_prefix("Profile ")
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        profiles.sort();
        for profile in profiles {
            let file = base.join(&profile).join("Bookmarks");
            if file.is_file() {
                files.push((browser, profile, file));
            }
        }
    }
    files
}

fn collect_bookmark_folders(node: &Value, label: &str, folders: &mut Vec<Value>) {
    if node.get("type").and_then(Value::as_str) != Some("folder") {
        return;
    }
    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return;
    };
    let sites: Vec<Value> = children
        .iter()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("url"))
        .filter_map(|c| {
            let url = c.get("url").and_then(Value::as_str).filter(|u| is_http_url(u))?;
            let title = c.get("name").and_then(Value::as_str).unwrap_or("");
            Some(json!({ "title": title, "url": url }))
        })
        .collect();
    if !sites.is_empty() {
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .unwrap_or("Bookmarks");
        folders.push(json!({ "name": name, "sites": sites, "label": label }));
    }
    for child in children {
        collect_bookmark_folders(child, label, folders);
    }
}

pub fn read_bookmarks(app: &AppHandle) -> Vec<Value> {
    let files = chromium_bookmark_files(app);
    let multiple_sources = files.len() > 1;
    let mut result = Vec::new();
    for (browser, profile, file) in files {
        // Unreadable profile — skip
        let Some(json) = fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let label = if !multiple_sources {
            String::new()
        } else if profile == "Default" {
            browser.to_owned()
        } else {
            format!("{browser} · {profile}")
        };
        if let Some(roots) = json.get("roots").and_then(Value::as_object) {
            for root in roots.values() {
                collect_bookmark_folders(root, &label, &mut result);
            }
        }
    }
    result
}

// ---- Export ----

pub fn export_json(app: &AppHandle, window: &WebviewWindow) -> bool {
    let Some(path) = app
        .dialog()
        .file()
        .set_parent(window)
        .set_file_name("project-launcher-projects.json")
        .add_filter("JSON", &["json"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return false;
    };
    let state = app.state::<AppState>();
    let payload = {
        let d = state.data.lock().unwrap();
        json!({
            "app": "project-launcher",
            "kind": "export",
            "version": app.package_info().version.to_string(),
            "projects": d.projects,
            "logos": d.logos,
        })
    };
    serde_json::to_string_pretty(&payload)
        .ok()
        .is_some_and(|text| fs::write(path, text).is_ok())
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn sites_of(project: &Value) -> &[Value] {
    project
        .get("sites")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

struct ExportTexts {
    title: &'static str,
    sites: &'static str,
    site: &'static str,
    file: &'static str,
    footer: &'static str,
    lang: &'static str,
}

fn project_section(project: &Value, t: &ExportTexts) -> String {
    let icon = match text_of(project, "icon") {
        icon if icon.is_empty() || icon.starts_with("data:") => String::new(),
        icon => format!("{icon} "),
    };
    let note = match text_of(project, "note") {
        "" => String::new(),
        note => format!("<p class=\"note\">{}</p>", escape_html(note)),
    };
    let sites = sites_of(project);
    let rows: Vec<String> = sites
        .iter()
        .map(|site| {
            let site_note = match text_of(site, "note") {
                "" => String::new(),
                note => format!(" <span class=\"note\">— {}</span>", escape_html(note)),
            };
            let kind = text_of(site, "type");
            if !kind.is_empty() && kind != "site" {
                let symbol = match kind {
                    "terminal" => "⌨️",
                    "folder" => "📁",
                    _ => "📄",
                };
                let path = text_of(site, "path");
                let title = match text_of(site, "title") {
                    "" => path,
                    title => title,
                };
                let extra = match (kind, text_of(site, "command")) {
                    ("terminal", command) if !command.is_empty() => {
                        format!(" · $ {}", escape_html(command))
                    }
                    _ => String::new(),
                };
                return format!(
                    "<li>{symbol} {} <span class=\"url\">{}{extra}</span>{site_note}</li>",
                    escape_html(title),
                    escape_html(path)
                );
            }
            let url = text_of(site, "url");
            let title = match text_of(site, "title") {
                "" => url,
                title => title,
            };
            format!(
                "<li><a href=\"{0}\">{1}</a> <span class=\"url\">{0}</span>{site_note}</li>",
                escape_html(url),
                escape_html(title)
            )
        })
        .collect();
    let count = format!(
        "{} {}",
        sites.len(),
        if sites.len() == 1 { t.site } else { t.sites }
    );
    format!(
        "<section><h2>{icon}{} <span class=\"count\">({count})</span></h2>{note}<ul>{}</ul></section>",
        escape_html(text_of(project, "name")),
        rows.join("\n")
    )
}

pub fn export_html(app: &AppHandle, window: &WebviewWindow) -> bool {
    let t = if data::is_german(app) {
        ExportTexts {
            title: "Meine Projekte",
            sites: "Seiten",
            site: "Seite",
            file: "meine-projekte.html",
            footer: "Erstellt mit Project Launcher",
            lang: "de",
        }
    } else {
        ExportTexts {
            title: "My Projects",
            sites: "sites",
            site: "site",
            file: "my-projects.html",
            footer: "Created with Project Launcher",
            lang: "en",
        }
    };
    let Some(path) = app
        .dialog()
        .file()
        .set_parent(window)
        .set_file_name(t.file)
        .add_filter("HTML", &["html"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return false;
    };

    let state = app.state::<AppState>();
    let sections: Vec<String> = state
        .data
        .lock()
        .unwrap()
        .projects
        .iter()
        .map(|project| project_section(project, &t))
        .collect();

    let html = format!(
        r#"<!doctype html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
  body {{ font-family: -apple-system, "Segoe UI", system-ui, sans-serif; max-width: 760px; margin: 40px auto; padding: 0 20px; color: #1a2230; line-height: 1.6; }}
  h1 {{ border-bottom: 2px solid #5e88ab; padding-bottom: 8px; }}
  h2 {{ margin-top: 28px; margin-bottom: 4px; }}
  .count {{ color: #7d8794; font-weight: 400; font-size: 0.8em; }}
  ul {{ margin: 6px 0 0 0; padding-left: 22px; }}
  li {{ margin: 4px 0; }}
  a {{ color: #2f6ca8; }}
  .url {{ color: #7d8794; font-size: 0.85em; }}
  .note {{ color: #55606e; font-style: italic; font-size: 0.9em; margin: 2px 0; }}
  footer {{ margin-top: 40px; color: #7d8794; font-size: 0.85em; border-top: 1px solid #dde3ea; padding-top: 10px; }}
</style>
</head>
<body>
<h1>{title}</h1>
{sections}
<footer>{footer} · https://klennerlab.github.io/project-launcher/</footer>
</body>
</html>"#,
        lang = t.lang,
        title = t.title,
        sections = sections.join("\n"),
        footer = t.footer,
    );

    if fs::write(&path, html).is_err() {
        return false;
    }
    let _ = tauri_plugin_opener::open_path(&path, None::<&str>);
    true
}

// ---- Import ----

fn terminal_count(raw: &Value) -> usize {
    raw.get("projects")
        .and_then(Value::as_array)
        .map_or(0, |projects| {
            projects
                .iter()
                .flat_map(sites_of)
                .filter(|s| s.get("type").and_then(Value::as_str) == Some("terminal"))
                .count()
        })
}

/// Lets the user choose a backup file. Terminal entries can contain shell
/// commands, so if the file has any, nothing is imported yet: the interface
/// asks first and then calls `import_finish`.
pub fn import_pick(app: &AppHandle, window: &WebviewWindow) -> Value {
    let Some(path) = app
        .dialog()
        .file()
        .set_parent(window)
        .add_filter("JSON", &["json"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Value::Null;
    };
    let raw = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let valid = raw.as_ref().is_some_and(|raw| {
        matches!(
            raw.get("app").and_then(Value::as_str),
            Some("project-launcher" | "my-desktop-order")
        ) && raw.get("projects").is_some_and(Value::is_array)
    });
    let Some(raw) = raw.filter(|_| valid) else {
        return json!({ "error": "format" });
    };

    let terminals = terminal_count(&raw);
    if terminals > 0 {
        *app.state::<AppState>().pending_import.lock().unwrap() = Some(raw);
        return json!({ "confirmTerminals": terminals });
    }
    import(app, &raw, true)
}

pub fn import_finish(app: &AppHandle, include_terminals: bool) -> Value {
    let pending = app.state::<AppState>().pending_import.lock().unwrap().take();
    match pending {
        Some(raw) => import(app, &raw, include_terminals),
        None => Value::Null,
    }
}

fn import_site(site: &Value, include_terminals: bool) -> Option<Value> {
    let mut entry = Map::new();
    entry.insert("id".into(), new_id().into());
    entry.insert("title".into(), truncate(text_of(site, "title"), 60).into());
    match text_of(site, "note") {
        "" => {}
        note => drop(entry.insert("note".into(), truncate(note, 500).into())),
    }
    match text_of(site, "color") {
        "" => {}
        color => drop(entry.insert("color".into(), truncate(color, 20).into())),
    }
    let kind = site.get("type").and_then(Value::as_str).unwrap_or("site");
    match kind {
        "site" => {
            let url = text_of(site, "url");
            if !is_http_url(url) {
                return None;
            }
            entry.insert("url".into(), url.into());
        }
        "terminal" | "folder" | "file" => {
            let path = text_of(site, "path");
            if path.is_empty() || (kind == "terminal" && !include_terminals) {
                return None;
            }
            entry.insert("type".into(), kind.into());
            entry.insert("path".into(), truncate(path, 1000).into());
            let command = text_of(site, "command");
            if kind == "terminal" && !command.is_empty() {
                entry.insert("command".into(), truncate(command, 500).into());
            }
        }
        _ => return None,
    }
    Some(Value::Object(entry))
}

fn import_project(project: &Value, include_terminals: bool) -> Option<Value> {
    let name = project.get("name").and_then(Value::as_str)?;
    if name.trim().is_empty() {
        return None;
    }
    let mut entry = Map::new();
    entry.insert("id".into(), new_id().into());
    entry.insert("name".into(), truncate(name, 40).into());
    entry.insert(
        "icon".into(),
        project.get("icon").filter(|i| i.is_string()).cloned().unwrap_or(Value::Null),
    );
    if let Some(types) = project.get("types").and_then(Value::as_array) {
        let types: Vec<Value> = types.iter().filter(|t| t.is_string()).take(4).cloned().collect();
        entry.insert("types".into(), types.into());
    }
    match text_of(project, "note") {
        "" => {}
        note => drop(entry.insert("note".into(), truncate(note, 1000).into())),
    }
    if let Some(names) = project.get("groupNames").and_then(Value::as_object) {
        let names: Map<String, Value> = names
            .iter()
            .filter_map(|(color, name)| Some((color, name.as_str().filter(|n| !n.is_empty())?)))
            .take(20)
            .map(|(color, name)| (truncate(color, 20), truncate(name, 30).into()))
            .collect();
        entry.insert("groupNames".into(), names.into());
    }
    let sites: Vec<Value> = sites_of(project)
        .iter()
        .filter_map(|site| import_site(site, include_terminals))
        .collect();
    entry.insert("sites".into(), sites.into());
    Some(Value::Object(entry))
}

fn import(app: &AppHandle, raw: &Value, include_terminals: bool) -> Value {
    let imported: Vec<Value> = raw
        .get("projects")
        .and_then(Value::as_array)
        .map(|projects| {
            projects
                .iter()
                .filter_map(|p| import_project(p, include_terminals))
                .collect()
        })
        .unwrap_or_default();
    let count = imported.len();

    let state = app.state::<AppState>();
    let mut d = state.data.lock().unwrap();
    d.projects.extend(imported);
    if let Some(logos) = raw.get("logos").and_then(Value::as_array) {
        for logo in logos.iter().filter_map(Value::as_str) {
            if logo.starts_with("data:image/") && !d.logos.iter().any(|l| l == logo) {
                d.logos.push(logo.to_owned());
            }
        }
    }
    let result = json!({ "imported": count, "projects": d.projects, "logos": d.logos });
    drop(d);
    data::persist(app);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_and_sanitises_projects() {
        let raw = json!({
            "name": "Work",
            "icon": "💼",
            "types": ["site", "terminal", 7],
            "note": "",
            "groupNames": { "ruby": "Mail", "amber": "" },
            "sites": [
                { "title": "Mail", "url": "https://mail.example.com", "color": "ruby" },
                { "title": "Bad", "url": "javascript:alert(1)" },
                { "type": "terminal", "title": "Dev", "path": "/tmp", "command": "ls" },
                { "type": "folder", "title": "Docs", "path": "/tmp/docs" },
                { "type": "file", "title": "No path" },
                null
            ]
        });

        let all = import_project(&raw, true).unwrap();
        assert_eq!(all["name"], "Work");
        assert_eq!(all["types"], json!(["site", "terminal"]));
        assert_eq!(all["groupNames"], json!({ "ruby": "Mail" }));
        assert!(all.get("note").is_none());
        let sites = all["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 3);
        assert_eq!(sites[0]["url"], "https://mail.example.com");
        assert_eq!(sites[0]["color"], "ruby");
        assert_eq!(sites[1]["command"], "ls");
        assert_ne!(sites[0]["id"], sites[1]["id"]);

        // Without terminal entries: the command never reaches the data
        let safe = import_project(&raw, false).unwrap();
        let sites = safe["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 2);
        assert!(sites.iter().all(|s| s.get("command").is_none()));

        assert!(import_project(&json!({ "name": "  " }), true).is_none());
        assert_eq!(terminal_count(&json!({ "projects": [raw] })), 1);
    }

    #[test]
    fn html_export_escapes_user_text() {
        let t = ExportTexts { title: "", sites: "sites", site: "site", file: "", footer: "", lang: "en" };
        let html = project_section(
            &json!({
                "name": "<b>Work</b>",
                "icon": "💼",
                "note": "a & b",
                "sites": [
                    { "title": "Mail \"x\"", "url": "https://mail.example.com/?a=1&b=2" },
                    { "type": "terminal", "title": "", "path": "/tmp/<x>", "command": "echo 1" }
                ]
            }),
            &t,
        );
        assert!(html.contains("💼 &lt;b&gt;Work&lt;/b&gt; <span class=\"count\">(2 sites)</span>"));
        assert!(html.contains("<p class=\"note\">a &amp; b</p>"));
        assert!(html.contains("<a href=\"https://mail.example.com/?a=1&amp;b=2\">Mail &quot;x&quot;</a>"));
        assert!(html.contains("⌨️ /tmp/&lt;x&gt; <span class=\"url\">/tmp/&lt;x&gt; · $ echo 1</span>"));
        assert!(!html.contains("<b>Work"));
    }
}
