//! The commands that only look: search, info, list, files, owner, needs, why, sources.

use crate::names::{distance, From};
use crate::ui::{accent, bold, cut, dim, good, say, size, warn, width, wrap};
use crate::xbps::{source, split, Pkg};
use crate::{flatpak, Opts};
use std::collections::HashSet;

/// A row of the search.
#[derive(Clone, Debug)]
pub struct Found {
    /// What to type to install it.
    pub id: String,
    pub title: String,
    pub version: String,
    pub about: String,
    pub source: String,
    pub installed: bool,
    pub score: u32,
}

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Lower is better; None is no match. Every word must be there.
pub fn score(query: &[String], names: &[&str], about: &str) -> Option<u32> {
    let whole = query.join(" ");
    let about_words = words_of(about);
    let mut best: Option<u32> = None;
    for name in names {
        let n = name.to_lowercase();
        let parts = words_of(&n);
        let mut total = 0;
        let mut ok = true;
        for w in query {
            total += if parts.contains(w) {
                20
            } else if parts.iter().any(|p| p.starts_with(w.as_str())) {
                30
            } else if n.contains(w.as_str()) {
                40
            } else if about_words.contains(w) {
                70
            } else if about_words.iter().any(|a| a.starts_with(w.as_str())) {
                90
            } else {
                ok = false;
                break;
            };
        }
        if !ok {
            continue;
        }
        let mut s = total / query.len() as u32;
        if n == whole || n == query.join("-") {
            s = 0;
        } else if parts.first() == query.first() && s <= 30 {
            s -= 12;
        }
        if best.is_none_or(|b| s < b) {
            best = Some(s);
        }
    }
    best
}

/// Files for building other programs, and copies for old ones: rarely what a person looks for.
fn extra(name: &str) -> bool {
    ["-devel", "-dbg", "-32bit", "-doc", "-static"].iter().any(|e| name.ends_with(e))
}

pub fn find(o: &Opts, words: &[String]) -> (Vec<Found>, bool) {
    let query: Vec<String> = words.iter().flat_map(|w| words_of(w)).collect();
    if query.is_empty() {
        return (Vec::new(), true);
    }
    let text = words.join(" ");
    let x = &o.x;
    let flat = o.wants(From::Flathub) && x.root.is_empty();
    let void = o.wants(From::Xbps);
    let (packages, here, special, apps, mine) = std::thread::scope(|t| {
        let a = t.spawn(|| if void { x.available() } else { Vec::new() });
        let b = t.spawn(|| if void { x.installed() } else { Default::default() });
        let c = t.spawn(|| if void { x.special() } else { Default::default() });
        let d = t.spawn(|| if flat { flatpak::search(&text) } else { Some(Vec::new()) });
        let e = t.spawn(|| if flat { flatpak::installed() } else { Vec::new() });
        (a.join().unwrap(), b.join().unwrap(), c.join().unwrap(), d.join().unwrap(), e.join().unwrap())
    });
    let mut out = Vec::new();
    let known: HashSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let only_here: Vec<&Pkg> = here.values().filter(|p| !known.contains(p.name.as_str())).collect();
    for p in packages.iter().chain(only_here) {
        if extra(&p.name) && !o.all && !text.contains(&p.name) {
            continue;
        }
        if let Some(s) = score(&query, &[&p.name], &p.about) {
            let from = if !known.contains(p.name.as_str()) { "only on this computer" } else { special.get(&p.name).copied().unwrap_or("Void") };
            out.push(Found {
                id: p.name.clone(),
                title: p.name.clone(),
                version: p.version.split('_').next().unwrap_or("").into(),
                about: p.about.clone(),
                source: from.into(),
                installed: here.contains_key(&p.name),
                score: s,
            });
        }
    }
    let answered = apps.is_some();
    for a in apps.unwrap_or_default() {
        let last = a.id.rsplit('.').next().unwrap_or("");
        if let Some(s) = score(&query, &[&a.name, last, &a.id], &a.about) {
            out.push(Found {
                installed: mine.iter().any(|m| m.id == a.id),
                id: a.id,
                title: a.name,
                version: a.version,
                about: a.about,
                source: "Flathub".into(),
                score: s,
            });
        }
    }
    out.sort_by(|a, b| (a.score, !a.installed, a.title.len(), &a.title).cmp(&(b.score, !b.installed, b.title.len(), &b.title)));
    (out, answered)
}

pub fn search(o: &Opts, words: &[String]) -> i32 {
    let (found, answered) = find(o, words);
    if o.wants(From::Xbps) {
        for (url, _) in o.x.broken() {
            warn(&format!("The list of packages from {} is damaged, so they are missing here. Fetch it again with: tpm update", source(&url)));
        }
    }
    if !answered {
        warn("Flathub did not answer in time, so its apps are missing here.");
    }
    if found.is_empty() {
        say(&format!("Nothing found for “{}”.", words.join(" ")));
        let near = close(o, &words.join("-"));
        if !near.is_empty() {
            say(&format!("Did you mean: {}", near.join(", ")));
        }
        return 1;
    }
    let max = if o.all { found.len() } else { 12 };
    for f in found.iter().take(max) {
        let mut line = format!("{}  {}  {}", bold(&f.title), f.version, accent(&f.source));
        if f.installed {
            line.push_str(&format!("  {}", good("installed")));
        }
        say(&line);
        let mut about = cut(&f.about, width().min(110).saturating_sub(2));
        if f.id != f.title {
            say(&format!("  {}", dim(&f.id)));
        }
        if about.is_empty() {
            about = "no description".into();
        }
        say(&format!("  {about}"));
    }
    if found.len() > max {
        say(&dim(&format!("\n{} more: tpm search {} --all", found.len() - max, words.join(" "))));
    }
    0
}

/// Names like this one, for a name that does not exist.
pub fn close(o: &Opts, name: &str) -> Vec<String> {
    let name = name.to_lowercase();
    let allowed = if name.len() <= 4 { 1 } else { 2 };
    let mut v: Vec<(usize, String)> = o
        .x
        .available()
        .into_iter()
        .map(|p| p.name)
        .filter(|n| !extra(n))
        .chain(crate::names::short_names().map(String::from))
        .filter(|n| n.len().abs_diff(name.len()) <= allowed)
        .map(|n| (distance(&name, &n.to_lowercase()), n))
        .filter(|(d, _)| *d <= allowed)
        .collect();
    v.sort();
    v.dedup();
    v.into_iter().take(3).map(|(_, n)| n).collect()
}

fn row(name: &str, value: &str) {
    if !value.is_empty() {
        say(&format!("  {:<14} {value}", format!("{name}:")));
    }
}

pub fn info(o: &Opts, name: &str) -> i32 {
    let flat = if flatpak::is_id(name) { Some(name.to_string()) } else { crate::names::short(name).filter(|(f, _)| *f == From::Flathub).map(|(_, id)| id.to_string()) };
    if let Some(id) = flat.filter(|_| o.wants(From::Flathub)) {
        let d = flatpak::details(&id);
        let get = |k: &str| d.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
        let mine = flatpak::installed().into_iter().find(|a| a.id == id);
        if d.is_empty() && mine.is_none() {
            warn(&format!("Flathub has no app called {id}, or it did not answer."));
            return 1;
        }
        say(&bold(&mine.as_ref().map(|m| m.name.clone()).unwrap_or(id.clone())));
        row("Id", &id);
        row("Source", "Flathub");
        row("Newest", &get("Version"));
        row("Installed", mine.as_ref().map(|m| m.version.as_str()).unwrap_or("no"));
        row("Download", &get("Download Size"));
        row("On disk", &get("Installed Size"));
        row("Licence", &get("License"));
        return 0;
    }
    let (here, there) = std::thread::scope(|t| {
        let a = t.spawn(|| o.x.facts(name, false));
        let b = t.spawn(|| o.x.facts(name, true));
        (a.join().unwrap(), b.join().unwrap())
    });
    if here.is_empty() && there.is_empty() {
        return unknown(o, name);
    }
    let main = if there.is_empty() { &here } else { &there };
    let get = |k: &str| main.get(k).cloned().unwrap_or_default();
    let version = |m: &std::collections::BTreeMap<String, String>| m.get("pkgver").and_then(|p| split(p)).map(|s| s.1.to_string());
    say(&bold(&get("pkgname")));
    say(&format!("  {}", get("short_desc")));
    let repo = get("repository");
    row("Source", &if there.is_empty() { "only on this computer".into() } else { format!("{} ({repo})", source(&repo)) });
    row("Newest", &version(&there).unwrap_or_default());
    row("Installed", &version(&here).unwrap_or("no".into()));
    if !here.is_empty() {
        row("Since", here.get("install-date").map(String::as_str).unwrap_or(""));
        let auto = here.get("automatic-install").is_some_and(|v| v == "yes");
        row("Reason", if auto { "another package needs it" } else { "you or Toren installed it" });
    }
    row("Download", &get("filename-size"));
    row("On disk", &get("installed_size"));
    row("Licence", &get("license"));
    row("Website", &get("homepage"));
    0
}

pub fn unknown(o: &Opts, name: &str) -> i32 {
    warn(&format!("There is no package called {name}."));
    let near = close(o, name);
    if near.is_empty() {
        warn(&format!("Look for it with: tpm search {name}"));
    } else {
        warn(&format!("Did you mean: {}", near.join(", ")));
    }
    1
}

pub fn list(o: &Opts, words: &[String]) -> i32 {
    let all = o.x.installed();
    let chosen: HashSet<String> = o.x.local(&["-m"]).out.lines().filter_map(|l| split(l.trim()).map(|p| p.0.to_string())).collect();
    let fits = |n: &str| words.iter().all(|w| n.to_lowercase().contains(&w.to_lowercase()));
    let mut n = 0;
    if o.wants(From::Xbps) {
        for p in all.values().filter(|p| (o.all || chosen.contains(&p.name)) && fits(&p.name)) {
            say(&format!("{} {}", p.name, dim(p.version.split('_').next().unwrap_or(""))));
            n += 1;
        }
    }
    let mut m = 0;
    if o.wants(From::Flathub) && o.x.root.is_empty() {
        for a in flatpak::installed().iter().filter(|a| fits(&a.name) || fits(&a.id)) {
            say(&format!("{} {}  {}", a.id, dim(&a.version), accent("Flathub")));
            m += 1;
        }
    }
    let what = if o.all { "packages" } else { "packages that were installed on purpose" };
    say(&dim(&format!("\n{n} {what}, {m} Flathub apps")));
    if !o.all {
        say(&dim(&format!("{} in all, with what they need: tpm list --all", all.len())));
    }
    0
}

pub fn files(o: &Opts, name: &str) -> i32 {
    let mut d = o.x.local(&["-f", name]);
    if d.out.trim().is_empty() {
        d = o.x.remote(&["-f", name]);
    }
    if d.out.trim().is_empty() {
        if o.x.exists(name) || !o.x.value(name, "pkgver", false).is_empty() {
            say(&format!("{name} has no files of its own."));
            return 0;
        }
        return unknown(o, name);
    }
    d.out.lines().for_each(say);
    0
}

pub fn owner(o: &Opts, file: &str) -> i32 {
    let path = if file.contains('/') { std::path::PathBuf::from(file) } else { crate::run::have(file).unwrap_or_else(|| file.into()) };
    // /usr/sbin is /usr/bin; the package knows only the second
    let real = match (path.parent().and_then(|p| p.canonicalize().ok()), path.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => path.clone(),
    };
    for p in [&real, &path] {
        let d = o.x.local(&["-o", &p.to_string_lossy()]);
        if let Some((pkg, _)) = d.out.lines().next().and_then(|l| l.split_once(':')) {
            say(&format!("{} belongs to {}", p.display(), bold(split(pkg).map(|s| s.0).unwrap_or(pkg))));
            return 0;
        }
    }
    warn(&format!("No installed package has {}.", path.display()));
    1
}

pub fn needs(o: &Opts, name: &str) -> i32 {
    let mut d = o.x.local(&["-x", name]);
    if !d.ok {
        d = o.x.remote(&["-x", name]);
    }
    if !d.ok {
        return unknown(o, name);
    }
    let v: Vec<String> = d.out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    if v.is_empty() {
        say(&format!("{name} needs nothing else."));
    } else {
        say(&format!("{name} needs:"));
        say(&wrap(&v, 2));
    }
    0
}

pub fn why(o: &Opts, name: &str) -> i32 {
    if o.x.value(name, "pkgver", false).is_empty() {
        warn(&format!("{name} is not installed."));
        return 1;
    }
    let by = o.x.needed_by(name);
    if o.x.value(name, "automatic-install", false) != "yes" {
        say(&format!("{name} was installed on purpose, by you or by Toren."));
    }
    if by.is_empty() {
        say("Nothing else needs it.");
    } else {
        say(&format!("Needed by {} package{}:", by.len(), if by.len() == 1 { "" } else { "s" }));
        let show: Vec<String> = by.iter().take(if o.all { by.len() } else { 40 }).cloned().collect();
        say(&wrap(&show, 2));
        if by.len() > show.len() {
            say(&dim(&format!("  and {} more: tpm why {name} --all", by.len() - show.len())));
        }
    }
    0
}

pub fn sources(o: &Opts) -> i32 {
    for (n, url) in o.x.repos() {
        say(&format!("{:<15} {:>6} packages  {}", accent(source(&url)), n, dim(&url)));
    }
    if flatpak::here() && o.x.root.is_empty() {
        say(&format!("{:<15} apps, through Flatpak", accent("Flathub")));
    }
    say(&dim("\nXBPS takes a package from the first source that has it."));
    0
}

/// What an install takes, in words.
pub fn total(download: u64, disk: i64) -> String {
    let mut s = format!("Download {}", size(download));
    if disk > 0 {
        s.push_str(&format!(", {} more on the disk", size(disk as u64)));
    } else if disk < 0 {
        s.push_str(&format!(", {} less on the disk", size(disk.unsigned_abs())));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(q: &str, name: &str, about: &str) -> Option<u32> {
        score(&words_of(q), &[name], about)
    }
    #[test]
    fn the_best_match_is_first() {
        let exact = s("brave", "brave", "").unwrap();
        let starts = s("brave", "brave-browser", "").unwrap();
        let inside = s("brave", "my-brave", "").unwrap();
        let text = s("brave", "python3-adblock", "Brave's adblock library").unwrap();
        assert!(exact < starts && starts < inside && inside < text);
        assert!(s("video editor", "kdenlive", "Video editor").is_some());
        assert!(s("video editor", "mpv", "Video player").is_none());
        assert!(s("vid", "unrelated", "nothing").is_none());
    }
}
