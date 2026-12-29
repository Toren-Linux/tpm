//! What XBPS knows: installed packages, the ones it can get, and its plans.

use crate::run::{args, quiet, Done};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// The lists of packages are fetched again after this time.
const FRESH: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Default)]
pub struct Xbps {
    /// Another system to work on, like `xbps-install -r`.
    pub root: String,
    /// Only these repositories, instead of the ones that are set up.
    pub only: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pkg {
    pub name: String,
    pub version: String,
    pub about: String,
    pub installed: bool,
}

/// One line of a dry run.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub version: String,
    pub action: String,
    pub arch: String,
    pub repo: String,
    pub installed_size: u64,
    pub download: u64,
}

impl Step {
    pub fn file(&self) -> String {
        format!("{}-{}.{}.xbps", self.name, self.version, self.arch)
    }
}

pub fn split(pkgver: &str) -> Option<(&str, &str)> {
    let (name, version) = pkgver.rsplit_once('-')?;
    (!name.is_empty() && version.contains('_')).then_some((name, version))
}

/// "[*] name-1.0_1   what it is", and "ii name-1.0_1   what it is".
pub fn parse_list(text: &str) -> Vec<Pkg> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, ' ');
            let mark = f.next()?;
            let (name, version) = split(f.next()?)?;
            Some(Pkg {
                name: name.into(),
                version: version.into(),
                about: f.next().unwrap_or("").trim().into(),
                installed: mark != "[-]",
            })
        })
        .collect()
}

pub fn parse_plan(text: &str) -> Vec<Step> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (name, version) = split(f.first()?)?;
            if f.len() < 5 || !matches!(f[1], "install" | "update" | "remove" | "reinstall" | "downgrade" | "hold" | "configure") {
                return None;
            }
            Some(Step {
                name: name.into(),
                version: version.into(),
                action: f[1].into(),
                arch: f[2].into(),
                repo: f[3].into(),
                installed_size: f[4].parse().ok()?,
                download: f.get(5).and_then(|n| n.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

/// The packages that stop a transaction, and who they would break.
pub fn parse_breaks(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(" in transaction breaks installed pkg `")?;
            Some((split(a.trim())?.0.to_string(), split(b.trim_end_matches('\''))?.0.to_string()))
        })
        .collect()
}

/// Packages that wait for a library, and the libraries.
pub fn parse_waiting(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut pkgs, mut libs) = (Vec::new(), Vec::new());
    for l in text.lines() {
        if let Some((a, b)) = l.split_once(": broken, unresolvable shlib ") {
            if let Some((name, _)) = split(a.trim().trim_start_matches("ERROR: ")) {
                pkgs.push(name.to_string());
                libs.push(b.trim().trim_start_matches(['`', '\'']).trim_end_matches('\'').to_string());
            }
        }
    }
    pkgs.sort();
    pkgs.dedup();
    libs.sort();
    libs.dedup();
    (pkgs, libs)
}

/// What packages of a plan need and cannot get: "foo>=2.0_1".
pub fn parse_missing(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().filter_map(|l| Some(l.split_once("MISSING: ")?.1.trim().to_string())).collect();
    v.sort();
    v.dedup();
    v
}

/// The name in "foo>=2.0_1", "foo<3" or "foo-2.0_1".
pub fn wanted_name(pattern: &str) -> &str {
    match pattern.find(['<', '>', '=']) {
        Some(n) => &pattern[..n],
        None => split(pattern).map_or(pattern, |p| p.0),
    }
}

/// How many bytes the installed packages take, from XBPS's own list.
pub fn parse_sizes(text: &str, names: &HashSet<&str>) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    let (mut name, mut next) = ("", false);
    for l in text.lines() {
        if next {
            next = false;
            if let Some(n) = l.trim().strip_prefix("<integer>").and_then(|l| l.strip_suffix("</integer>")).and_then(|n| n.parse().ok()) {
                found.insert(name.to_string(), n);
            }
        } else if let Some(n) = l.strip_prefix("\t<key>").and_then(|l| l.strip_suffix("</key>")) {
            name = if names.contains(n) { n } else { "" };
        } else if !name.is_empty() && l == "\t\t<key>installed_size</key>" {
            next = true;
        }
    }
    found
}

/// The sources `xbps-query -L` shows with -1 packages.
pub fn unreadable(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            (f.next()? == "-1").then(|| f.next().map(String::from))?
        })
        .collect()
}

/// The folder XBPS keeps a source's list in.
pub fn folder_of(url: &str) -> String {
    url.replace(['/', ':', '.'], "_")
}

/// Where a repository's packages come from, in a few words.
pub fn source(repo: &str) -> &'static str {
    let r = repo.to_ascii_lowercase();
    if r.contains("mohitjoer.github.io/toren-linux") || r.contains("toren-linux.github.io") {
        "Toren"
    } else if r.contains("voidlinux.org") || r.contains("/voidlinux") {
        "Void"
    } else {
        "another source"
    }
}

impl Xbps {
    /// The command, with the other system and repositories if there are any.
    pub fn cmd(&self, tool: &str, rest: &[&str]) -> Vec<String> {
        let mut v = args(&[&format!("xbps-{tool}")]);
        if !self.root.is_empty() {
            v.extend(args(&["-r", &self.root]));
        }
        if !self.only.is_empty() && matches!(tool, "install" | "query") {
            v.push("-i".into());
            for r in &self.only {
                v.push(if tool == "query" { format!("--repository={r}") } else { format!("-R{r}") });
            }
        }
        v.extend(args(rest));
        v
    }

    /// Asks about installed packages only.
    pub fn local(&self, rest: &[&str]) -> Done {
        let here = Xbps { root: self.root.clone(), only: Vec::new() };
        quiet(&here.cmd("query", rest))
    }

    /// Asks about packages in the repositories.
    pub fn remote(&self, rest: &[&str]) -> Done {
        let mut v = self.cmd("query", &["-R"]);
        v.extend(args(rest));
        quiet(&v)
    }

    /// The command as administrator. Another system that is ours needs no password.
    pub fn admin(&self, tool: &str, rest: &[&str]) -> Vec<String> {
        let mut v = self.cmd(tool, rest);
        if self.needs_admin() {
            v.insert(0, "sudo".into());
        }
        v
    }

    pub fn needs_admin(&self) -> bool {
        if unsafe { libc::geteuid() } == 0 {
            return false;
        }
        if self.root.is_empty() {
            return true;
        }
        let Ok(c) = std::ffi::CString::new(self.root.as_str()) else { return true };
        unsafe { libc::access(c.as_ptr(), libc::W_OK) != 0 }
    }

    pub fn path(&self, p: &str) -> PathBuf {
        PathBuf::from(format!("{}{p}", self.root.trim_end_matches('/')))
    }

    pub fn installed(&self) -> BTreeMap<String, Pkg> {
        parse_list(&self.local(&["-l"]).out).into_iter().map(|p| (p.name.clone(), p)).collect()
    }

    /// The exact sizes of installed packages, all read at once.
    pub fn sizes(&self, names: &HashSet<&str>) -> BTreeMap<String, u64> {
        let file = std::fs::read_dir(self.stamp())
            .ok()
            .and_then(|d| d.flatten().map(|f| f.path()).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("pkgdb-") && n.ends_with(".plist"))));
        file.and_then(|f| std::fs::read_to_string(f).ok()).map(|t| parse_sizes(&t, names)).unwrap_or_default()
    }

    pub fn available(&self) -> Vec<Pkg> {
        parse_list(&self.remote(&["-s", ""]).out)
    }

    pub fn repos(&self) -> Vec<(u64, String)> {
        quiet(&self.cmd("query", &["-L"]))
            .out
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let n = f.next()?.parse().unwrap_or(0);
                Some((n, f.next()?.to_string()))
            })
            .collect()
    }

    /// Lists of packages that are here and cannot be read: the source's address and the
    /// file. XBPS never fetches such a list again by itself, because its date is right.
    pub fn broken(&self) -> Vec<(String, PathBuf)> {
        let said = quiet(&self.cmd("query", &["-L"])).out;
        let dirs: Vec<PathBuf> = std::fs::read_dir(self.stamp()).map(|d| d.flatten().map(|d| d.path()).collect()).unwrap_or_default();
        unreadable(&said)
            .into_iter()
            .filter_map(|url| {
                let dir = dirs.iter().find(|d| d.file_name().is_some_and(|n| n.to_string_lossy() == folder_of(&url)))?;
                let list = std::fs::read_dir(dir).ok()?.flatten().map(|f| f.path()).find(|f| f.to_string_lossy().ends_with("-repodata"))?;
                Some((url, list))
            })
            .collect()
    }

    /// Throws away the lists that cannot be read and fetches them again. Needs the
    /// administrator. False if one is still unreadable.
    pub fn heal(&self) -> bool {
        let bad = self.broken();
        if bad.is_empty() {
            return true;
        }
        crate::ui::say("A list of packages was damaged. Fetching it again.");
        let mut v = if self.needs_admin() { args(&["sudo"]) } else { Vec::new() };
        v.extend(args(&["rm", "-f", "--"]));
        v.extend(bad.iter().map(|b| b.1.to_string_lossy().into_owned()));
        quiet(&v).ok && quiet(&self.admin("install", &["-S"])).ok && self.broken().is_empty()
    }

    /// The names in the repositories that are not Void's, with where they come from.
    pub fn special(&self) -> BTreeMap<String, &'static str> {
        let mut all = BTreeMap::new();
        for (_, url) in self.repos() {
            let from = source(&url);
            if from == "Void" {
                continue;
            }
            let one = Xbps { root: self.root.clone(), only: vec![url] };
            for p in one.available() {
                all.entry(p.name).or_insert(from);
            }
        }
        all
    }

    /// One value of a package, installed or from the repositories.
    pub fn value(&self, name: &str, what: &str, remote: bool) -> String {
        let d = if remote { self.remote(&["-p", what, name]) } else { self.local(&["-p", what, name]) };
        if d.ok { d.out.trim().to_string() } else { String::new() }
    }

    /// Everything XBPS says about a package, asked once.
    pub fn facts(&self, name: &str, remote: bool) -> BTreeMap<String, String> {
        let d = if remote { self.remote(&[name]) } else { self.local(&[name]) };
        if !d.ok {
            return BTreeMap::new();
        }
        d.out.lines().filter(|l| !l.starts_with(char::is_whitespace)).filter_map(|l| l.split_once(": ").map(|(a, b)| (a.to_string(), b.trim().to_string()))).collect()
    }

    pub fn exists(&self, name: &str) -> bool {
        !name.starts_with('-') && !self.value(name, "pkgver", true).is_empty()
    }

    fn stamp(&self) -> PathBuf {
        self.path("/var/db/xbps")
    }

    /// Whether the lists of packages were fetched lately. Asked from the time the
    /// file changed on this disk: its other date is the server's.
    pub fn fresh(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let limit = FRESH.as_secs() as i64;
        let mut newest = 0;
        if let Ok(dirs) = std::fs::read_dir(self.stamp()) {
            for d in dirs.flatten() {
                if let Ok(files) = std::fs::read_dir(d.path()) {
                    for f in files.flatten().filter(|f| f.file_name().to_string_lossy().ends_with("-repodata")) {
                        newest = newest.max(f.metadata().map(|m| m.ctime()).unwrap_or(0));
                    }
                }
            }
        }
        if self.root.is_empty() {
            let note = crate::history::folder().join("synced");
            newest = newest.max(std::fs::metadata(note).map(|m| m.ctime()).unwrap_or(0));
        }
        now - newest < limit
    }

    /// Notes that the lists were fetched, for the ones that had not changed.
    pub fn synced(&self) {
        if self.root.is_empty() {
            let _ = std::fs::create_dir_all(crate::history::folder());
            let _ = std::fs::write(crate::history::folder().join("synced"), "");
        }
    }

    /// Who needs it.
    pub fn needed_by(&self, name: &str) -> Vec<String> {
        let set: HashSet<String> = self.local(&["-X", name]).out.lines().filter_map(|l| split(l.trim()).map(|p| p.0.to_string())).collect();
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_versions() {
        assert_eq!(split("python3-adblock-0.6.0_7"), Some(("python3-adblock", "0.6.0_7")));
        assert_eq!(split("ImageMagick-7.1.2.38_1"), Some(("ImageMagick", "7.1.2.38_1")));
        assert_eq!(split("plain"), None);
        assert_eq!(split("a-b"), None);
    }

    #[test]
    fn lists() {
        let l = parse_list("[*] a-b-1_1   Something nice\n[-] c-2_1 x\nii d-3_1  y\nnonsense\n");
        assert_eq!(l.len(), 3);
        assert_eq!((l[0].name.as_str(), l[0].about.as_str(), l[0].installed), ("a-b", "Something nice", true));
        assert!(!l[1].installed && l[2].installed);
    }

    #[test]
    fn plans() {
        let p = parse_plan("htop-3.5.3_1 install x86_64 https://r/current 436410 182296\nERROR: no\nmpv-0.42.0_3 remove x86_64 https://r 7616730 1820415\n");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].file(), "htop-3.5.3_1.x86_64.xbps");
        assert_eq!((p[0].installed_size, p[0].download), (436410, 182296));
        assert_eq!(p[1].action, "remove");
    }

    #[test]
    fn problems() {
        let b = parse_breaks("glibc-2.41_1 in transaction breaks installed pkg `run-parts-5.23.2_1'\n");
        assert_eq!(b, [("glibc".to_string(), "run-parts".to_string())]);
        let (p, l) = parse_waiting("hyprlock-0.9_1: broken, unresolvable shlib `libhypr.so.9'\n");
        assert_eq!((p, l), (vec!["hyprlock".to_string()], vec!["libhypr.so.9".to_string()]));
    }

    #[test]
    fn what_is_missing() {
        assert_eq!(parse_missing("MISSING: foo>=2.0_1\nERROR: Transaction aborted\n"), ["foo>=2.0_1"]);
        assert_eq!((wanted_name("foo-bar>=2.0_1"), wanted_name("foo<3"), wanted_name("foo-2.0_1")), ("foo-bar", "foo", "foo"));
    }

    #[test]
    fn sizes_come_from_the_list() {
        let t = "<dict>\n\t<key>a</key>\n\t<dict>\n\t\t<key>installed_size</key>\n\t\t<integer>7996302</integer>\n\t</dict>\n\t<key>b</key>\n\t<dict>\n\t\t<key>installed_size</key>\n\t\t<integer>5</integer>\n\t</dict>\n</dict>\n";
        assert_eq!(parse_sizes(t, &HashSet::from(["a", "c"])), BTreeMap::from([("a".to_string(), 7996302)]));
    }

    #[test]
    fn sources() {
        assert_eq!(source("https://toren-linux.github.io/void-packages/current"), "Toren");
        assert_eq!(source("https://repo-fastly.voidlinux.org/current/nonfree"), "Void");
        assert_eq!(source("https://example.org/x"), "another source");
    }

    #[test]
    fn a_damaged_list_is_found() {
        let said = "   24 https://a.org/x (RSA signed)\n   -1 https://repo-fastly.voidlinux.org/current (RSA maybe-signed)\n";
        assert_eq!(unreadable(said), ["https://repo-fastly.voidlinux.org/current"]);
        assert_eq!(folder_of("https://repo-fastly.voidlinux.org/current"), "https___repo-fastly_voidlinux_org_current");
    }
}
