// Favicons: fetched once directly from the site itself, then cached locally.
// No third-party favicon service is involved.

use std::io::Read;
use std::time::Duration;

use base64::Engine;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::data::{self, AppState};

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36";

struct Fetched {
    status: u16,
    content_type: String,
    body: Vec<u8>,
    base_url: String,
}

/// HTTPS GET with a size cap. Redirects are followed by hand so that a
/// redirect to plain http is refused.
fn fetch(url: &str, max_bytes: u64) -> Option<Fetched> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .redirects(0)
        .build();
    let mut current = url.to_owned();
    for _ in 0..=4 {
        let response = match agent
            .get(&current)
            .set("User-Agent", USER_AGENT)
            .set("Accept", "*/*")
            .call()
        {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => return None,
        };
        let status = response.status();
        if (300..400).contains(&status) {
            if let Some(location) = response.header("location") {
                let next = url::Url::parse(&current).ok()?.join(location).ok()?;
                if next.scheme() != "https" {
                    return None;
                }
                current = next.into();
                continue;
            }
        }
        let content_type = response.content_type().to_ascii_lowercase();
        let mut body = Vec::new();
        // Keep what arrives within the cap — for HTML pages the <head> is at the top anyway
        let _ = response.into_reader().take(max_bytes).read_to_end(&mut body);
        return Some(Fetched {
            status,
            content_type,
            body,
            base_url: current,
        });
    }
    None
}

fn as_data_url(icon: &Fetched) -> Option<String> {
    if icon.status != 200 || !icon.content_type.starts_with("image/") || icon.body.is_empty() {
        return None;
    }
    Some(format!(
        "data:{};base64,{}",
        icon.content_type,
        base64::engine::general_purpose::STANDARD.encode(&icon.body)
    ))
}

fn try_favicon_ico(host: &str) -> Option<String> {
    as_data_url(&fetch(&format!("https://{host}/favicon.ico"), 300 * 1024)?)
}

/// Value of a quoted attribute inside one HTML tag. `lower` is the same tag in
/// lowercase (same byte offsets), so the lookup is case-insensitive.
fn attribute(tag: &str, lower: &str, name: &str) -> Option<String> {
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let start = from + found;
        let after = start + name.len();
        let standalone = start == 0 || bytes[start - 1].is_ascii_whitespace();
        if standalone && bytes.get(after) == Some(&b'=') {
            if let Some(&quote) = bytes.get(after + 1).filter(|q| **q == b'"' || **q == b'\'') {
                let rest = &tag[after + 2..];
                let end = rest.find(quote as char)?;
                return Some(rest[..end].to_owned());
            }
        }
        from = after;
    }
    None
}

/// href of the first <link rel="…icon…"> in the page.
fn icon_href(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut position = 0;
    while let Some(found) = lower[position..].find("<link") {
        let start = position + found;
        let end = start + lower[start..].find('>')?;
        let (tag, lower_tag) = (&html[start..end], &lower[start..end]);
        if attribute(lower_tag, lower_tag, "rel").is_some_and(|rel| rel.contains("icon")) {
            return attribute(tag, lower_tag, "href").map(|href| href.replace("&amp;", "&"));
        }
        position = end + 1;
    }
    None
}

fn try_favicon_from_html(host: &str) -> Option<String> {
    let page = fetch(&format!("https://{host}/"), 500 * 1024)?;
    if page.status != 200 || !page.content_type.starts_with("text/html") {
        return None;
    }
    let href = icon_href(&String::from_utf8_lossy(&page.body))?;
    if href.starts_with("data:image/") {
        return Some(href);
    }
    let icon_url = url::Url::parse(&page.base_url).ok()?.join(&href).ok()?;
    if icon_url.scheme() != "https" {
        return None;
    }
    as_data_url(&fetch(icon_url.as_str(), 300 * 1024)?)
}

/// ap.www.example.com → [ap.www.example.com, www.example.com, example.com]
fn host_candidates(hostname: &str) -> Vec<String> {
    let mut candidates = vec![hostname.to_owned()];
    let mut host = hostname;
    while host.split('.').count() > 2 {
        host = host.split_once('.').map_or("", |(_, rest)| rest);
        candidates.push(host.to_owned());
    }
    if !hostname.starts_with("www.") {
        candidates.push(format!("www.{host}"));
    }
    let mut unique: Vec<String> = Vec::new();
    for candidate in candidates {
        if !unique.contains(&candidate) {
            unique.push(candidate);
        }
    }
    unique.truncate(4);
    unique
}

pub fn get(app: &AppHandle, hostname: &str) -> Option<String> {
    let valid = !hostname.is_empty()
        && hostname.len() <= 253
        && hostname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !valid {
        return None;
    }
    let state = app.state::<AppState>();
    if let Some(cached) = state.data.lock().unwrap().favicons.get(hostname) {
        return cached.as_str().map(str::to_owned);
    }
    if state.favicon_failures.lock().unwrap().contains(hostname) {
        return None;
    }

    let candidates = host_candidates(hostname);
    let attempts: [fn(&str) -> Option<String>; 2] = [try_favicon_ico, try_favicon_from_html];
    for attempt in attempts {
        for host in &candidates {
            if let Some(data_url) = attempt(host) {
                state
                    .data
                    .lock()
                    .unwrap()
                    .favicons
                    .insert(hostname.to_owned(), Value::String(data_url.clone()));
                data::persist(app);
                return Some(data_url);
            }
        }
    }
    state
        .favicon_failures
        .lock()
        .unwrap()
        .insert(hostname.to_owned());
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_icon_link() {
        let html = r#"<html><head><LINK rel="stylesheet" href="a.css"><link href='/img/fav.png?a=1&amp;b=2' REL="shortcut icon"></head>"#;
        assert_eq!(icon_href(html).as_deref(), Some("/img/fav.png?a=1&b=2"));
        assert_eq!(icon_href("<link rel=\"stylesheet\" href=\"a.css\">"), None);
    }

    #[test]
    fn candidates() {
        assert_eq!(
            host_candidates("ap.www.example.com"),
            ["ap.www.example.com", "www.example.com", "example.com"]
        );
        assert_eq!(host_candidates("example.com"), ["example.com", "www.example.com"]);
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    // Needs internet: run with `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn fetches_real_favicons() {
        let direct = try_favicon_ico("github.com").expect("favicon.ico");
        assert!(direct.starts_with("data:image/"));
        let from_html = try_favicon_from_html("www.wikipedia.org").expect("icon from html");
        assert!(from_html.starts_with("data:image/"));
        // http → refused, unknown host → None instead of a panic
        assert!(fetch("https://this-host-does-not-exist.invalid/", 1000).is_none());
    }
}
