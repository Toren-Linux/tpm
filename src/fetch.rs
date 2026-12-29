//! Downloads packages several at a time, before XBPS needs them.
//!
//! This only fills XBPS's download folder. XBPS checks the signature of every
//! file there before it uses it, and fetches what is missing by itself, so a
//! download that fails here costs time and nothing else.

use crate::run::{args, have, quiet};
use crate::ui::{bar, size, time_left, Progress};
use crate::xbps::{Step, Xbps};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const AT_ONCE: &str = "8";

pub struct Got {
    pub files: usize,
    pub bytes: u64,
    pub seconds: f64,
}

fn waiting_room() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"))
        .join("toren/tpm")
}

fn length(p: &Path) -> u64 {
    p.metadata().map(|m| m.len()).unwrap_or(0)
}

/// curl's list of what to get. Quotes and line ends cannot be in a package's address.
fn config(jobs: &[(String, PathBuf)]) -> String {
    jobs.iter()
        .filter(|(u, p)| ![u.as_str(), &p.to_string_lossy()].iter().any(|s| s.contains(['"', '\\', '\n'])))
        .map(|(u, p)| format!("url = \"{u}\"\noutput = \"{}\"\n", p.display()))
        .collect()
}

pub fn ahead(x: &Xbps, plan: &[Step]) -> Option<Got> {
    let cache = x.path("/var/cache/xbps");
    let room = waiting_room();
    let wanted: Vec<&Step> = plan
        .iter()
        .filter(|s| s.download > 0 && s.repo.starts_with("https://") && matches!(s.action.as_str(), "install" | "update" | "reinstall" | "downgrade"))
        .filter(|s| length(&cache.join(s.file())) != s.download || !cache.join(s.file() + ".sig2").exists())
        .collect();
    // One package is no faster this way.
    if wanted.len() < 2 || have("curl").is_none() || std::fs::create_dir_all(&room).is_err() {
        return None;
    }
    let mut jobs = Vec::new();
    for s in &wanted {
        let url = format!("{}/{}", s.repo.trim_end_matches('/'), s.file());
        if length(&room.join(s.file())) != s.download {
            jobs.push((url.clone(), room.join(s.file())));
        }
        jobs.push((url + ".sig2", room.join(s.file() + ".sig2")));
    }
    let all: u64 = wanted.iter().map(|s| s.download).sum();
    let list = room.join(format!("list-{}", std::process::id()));
    std::fs::write(&list, config(&jobs)).ok()?;
    let have_now = || wanted.iter().map(|s| length(&room.join(s.file())).min(s.download)).sum::<u64>();
    let already = have_now();
    let start = Instant::now();
    // -C -: a download that was cut off goes on where it was
    let mut child = Command::new("curl")
        .args(["-q", "--silent", "--fail", "--location", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "10"])
        .args(["--speed-limit", "1000", "--speed-time", "30", "-C", "-", "--parallel", "--parallel-max", AT_ONCE, "--config"])
        .arg(&list)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let line = Progress::new();
    line.step(&format!("Downloading {} packages, {}", wanted.len(), size(all - already.min(all))));
    while matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(150));
        let now = have_now();
        let speed = (now - already.min(now)) as f64 / start.elapsed().as_secs_f64().max(0.1);
        let left = if speed > 1.0 { time_left(((all - now) as f64 / speed) as u64) } else { String::new() };
        line.show(&format!("Downloading {}  {} of {}  {}/s  {left}", bar(now, all), size(now), size(all), size(speed as u64)));
    }
    line.clear();
    let _ = std::fs::remove_file(&list);
    // A package that is whole, with its signature. A wrong one is left for XBPS to refuse.
    let mut ready: Vec<PathBuf> = Vec::new();
    let mut bytes = 0;
    for s in &wanted {
        let (file, sig) = (room.join(s.file()), room.join(s.file() + ".sig2"));
        if length(&file) == s.download && length(&sig) > 0 {
            bytes += s.download;
            ready.extend([file, sig]);
        } else if length(&file) > s.download {
            let _ = std::fs::remove_file(&file);
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    if ready.is_empty() {
        return None;
    }
    let mut copy = if x.needs_admin() { args(&["sudo"]) } else { Vec::new() };
    copy.extend(args(&["install", "-D", "-m", "644", "-t", &cache.to_string_lossy()]));
    copy.extend(ready.iter().map(|p| p.to_string_lossy().into_owned()));
    if !quiet(&copy).ok {
        return None;
    }
    for p in &ready {
        let _ = std::fs::remove_file(p);
    }
    Some(Got { files: ready.len() / 2, bytes, seconds })
}

/// Bytes and files of cut off downloads.
pub fn leftovers() -> (u64, Vec<PathBuf>) {
    let files: Vec<PathBuf> = std::fs::read_dir(waiting_room()).map(|d| d.flatten().map(|f| f.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
    (files.iter().map(|p| length(p)).sum(), files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_strange_address_is_left_out() {
        let c = config(&[("https://a/b.xbps".into(), "/x/b".into()), ("https://a/\"\nurl = \"file:///etc".into(), "/x/c".into())]);
        assert_eq!(c, "url = \"https://a/b.xbps\"\noutput = \"/x/b\"\n");
    }
}
