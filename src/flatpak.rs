//! Apps from Flathub.

use crate::run::{args, have, quiet, within};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: String,
    pub about: String,
    /// "user" or "system", for the ones that are installed.
    pub scope: String,
}

pub fn here() -> bool {
    have("flatpak").is_some()
}

/// org.mozilla.firefox
pub fn is_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 3
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
}

fn parse(text: &str, scoped: bool) -> Vec<App> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').map(str::trim).collect();
            let get = |i: usize| f.get(i).unwrap_or(&"").to_string();
            if !is_id(f[0]) {
                return None;
            }
            let mut a = App { id: get(0), name: get(1), version: get(2), ..App::default() };
            if scoped {
                a.scope = get(3);
            } else {
                a.about = get(3);
            }
            Some(a)
        })
        .collect()
}

pub fn installed() -> Vec<App> {
    if !here() {
        return Vec::new();
    }
    parse(&quiet(&args(&["flatpak", "list", "--app", "--columns=application,name,version,installation"])).out, true)
}

/// None when Flathub did not answer in time.
pub fn search(words: &str) -> Option<Vec<App>> {
    if !here() {
        return Some(Vec::new());
    }
    let d = within(&args(&["flatpak", "search", "--columns=application,name,version,description", words]), Duration::from_secs(12))?;
    Some(parse(&d.out, false))
}

pub fn add_flathub() {
    quiet(&args(&["flatpak", "remote-add", "--user", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"]));
}

/// What Flathub says about an app: "Download Size" and so on.
pub fn details(id: &str) -> Vec<(String, String)> {
    within(&args(&["flatpak", "remote-info", "--user", "flathub", id]), Duration::from_secs(15))
        .filter(|d| d.ok)
        .map(|d| d.out.lines().filter_map(|l| l.split_once(": ").map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))).collect())
        .unwrap_or_default()
}

/// Apps with something newer on Flathub, and the runtimes they need, which are updated
/// with them.
pub fn updates() -> Vec<App> {
    if !here() {
        return Vec::new();
    }
    within(&args(&["flatpak", "remote-ls", "--updates", "--columns=application,name,version"]), Duration::from_secs(20))
        .map(|d| {
            let mut v = parse(&d.out, false);
            v.sort_by(|a, b| a.id.cmp(&b.id));
            v.dedup_by(|a, b| a.id == b.id);
            v
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids() {
        assert!(is_id("org.mozilla.firefox"));
        assert!(!is_id("python3.12"));
        assert!(!is_id("1.2.3"));
        assert!(!is_id("a..b"));
        assert!(!is_id("--x.y.z"));
    }
    #[test]
    fn rows() {
        let a = parse("com.brave.Browser\tBrave\t1.1\tFast\nnot a row\n", false);
        assert_eq!((a.len(), a[0].about.as_str()), (1, "Fast"));
        assert_eq!(parse("com.x.Y\tY\t1\tuser\n", true)[0].scope, "user");
    }
}
