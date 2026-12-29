//! What tpm changed, one line for each time.

use crate::xbps::Pkg;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

pub fn folder() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    base.join("toren/tpm")
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Change {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// name, old version, new version
    pub updated: Vec<(String, String, String)>,
}

impl Change {
    pub fn none(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.updated.is_empty()
    }
    pub fn between(before: &BTreeMap<String, Pkg>, after: &BTreeMap<String, Pkg>) -> Change {
        let mut c = Change::default();
        for (n, p) in after {
            match before.get(n) {
                None => c.added.push(n.clone()),
                Some(old) if old.version != p.version => c.updated.push((n.clone(), old.version.clone(), p.version.clone())),
                _ => {}
            }
        }
        c.removed = before.keys().filter(|n| !after.contains_key(*n)).cloned().collect();
        c
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub time: i64,
    pub what: String,
    pub root: String,
    /// "xbps" or "flathub"
    pub source: String,
    pub change: Change,
    pub snapshot: String,
    pub undone: bool,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

pub fn all() -> Vec<Entry> {
    let text = std::fs::read_to_string(folder().join("history.jsonl")).unwrap_or_default();
    let mut list: Vec<Entry> = Vec::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if let Some(id) = v["undone"].as_u64() {
            list.iter_mut().filter(|e| e.id == id).for_each(|e| e.undone = true);
            continue;
        }
        let Some(id) = v["id"].as_u64() else { continue };
        let word = |k: &str| v[k].as_str().unwrap_or("").to_string();
        list.push(Entry {
            id,
            time: v["time"].as_i64().unwrap_or(0),
            what: word("what"),
            root: word("root"),
            source: word("source"),
            change: Change {
                added: strings(&v["added"]),
                removed: strings(&v["removed"]),
                updated: v["updated"]
                    .as_array()
                    .map(|a| a.iter().map(strings).filter(|u| u.len() == 3).map(|u| (u[0].clone(), u[1].clone(), u[2].clone())).collect())
                    .unwrap_or_default(),
            },
            snapshot: word("snapshot"),
            undone: false,
        });
    }
    list
}

fn write(v: &Value) {
    let dir = folder();
    let done = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(dir.join("history.jsonl")))
        .and_then(|mut f| writeln!(f, "{v}"));
    if let Err(e) = done {
        crate::ui::warn(&format!("This change could not be written to the history: {e}"));
    }
}

pub fn add(what: &str, root: &str, source: &str, change: &Change, snapshot: &str) {
    if change.none() {
        return;
    }
    let id = all().last().map(|e| e.id + 1).unwrap_or(1);
    let time = unsafe { libc::time(std::ptr::null_mut()) };
    write(&json!({"id": id, "time": time, "what": what, "root": root, "source": source, "added": change.added, "removed": change.removed, "updated": change.updated, "snapshot": snapshot}));
}

pub fn undone(id: u64) {
    write(&json!({"undone": id}));
}

pub fn date(time: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&time, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn set(list: &[(&str, &str)]) -> BTreeMap<String, Pkg> {
        list.iter().map(|(n, v)| (n.to_string(), Pkg { name: n.to_string(), version: v.to_string(), ..Pkg::default() })).collect()
    }
    #[test]
    fn differences() {
        let c = Change::between(&set(&[("a", "1_1"), ("b", "1_1")]), &set(&[("b", "2_1"), ("c", "1_1")]));
        assert_eq!(c.added, ["c"]);
        assert_eq!(c.removed, ["a"]);
        assert_eq!(c.updated, [("b".to_string(), "1_1".to_string(), "2_1".to_string())]);
        assert!(Change::between(&set(&[("a", "1_1")]), &set(&[("a", "1_1")])).none());
    }
}
