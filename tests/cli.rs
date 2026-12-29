//! The whole program against made-up package tools (fake.sh). Nothing real is changed.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

struct World {
    dir: PathBuf,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

impl World {
    fn new() -> World {
        let dir = std::env::temp_dir().join(format!("tpm-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("root/var/cache/xbps")).unwrap();
        fs::create_dir_all(dir.join("tmp")).unwrap();
        fs::create_dir_all(dir.join("root/var/db/xbps")).unwrap();
        fs::write(dir.join("root/var/db/xbps/pkgdb-0.38.plist"), "").unwrap();
        let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake.sh");
        for t in ["xbps-install", "xbps-query", "xbps-remove", "xbps-pkgdb", "xbps-reconfigure", "xbps-alternatives", "sudo", "flatpak", "mise", "curl"] {
            symlink(&fake, dir.join("bin").join(t)).unwrap();
        }
        // only what the fake tools need, so that nothing real can be reached
        for t in ["bash", "awk", "sed", "grep", "cat", "head", "mv", "rm", "tr", "install", "stdbuf"] {
            let real = ["/usr/bin", "/bin"].iter().map(|d| PathBuf::from(d).join(t)).find(|p| p.exists()).unwrap();
            symlink(real, dir.join("bin").join(t)).unwrap();
        }
        let w = World { dir };
        w.put("installed", "glibc 1_1 manual\nlib 1_1 auto\neditor 1_1 manual\n");
        w.put("repo", "glibc 1_1\nlib 1_1\neditor 1_1\npainter 3_1\nbrush 2_1\nsolo 1_1\n");
        w.put("deps", "editor needs lib\npainter needs brush\n");
        w.put("apps", "");
        w
    }
    fn put(&self, name: &str, text: &str) {
        fs::write(self.dir.join(name), text).unwrap();
    }
    fn get(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }
    /// The exit code and everything it printed.
    fn run(&self, line: &str) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_tpm"))
            .args(line.split_whitespace())
            .env_clear()
            .env("PATH", self.dir.join("bin"))
            .env("FAKE", &self.dir)
            .env("HOME", &self.dir)
            .env("TMPDIR", self.dir.join("tmp"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
    }
    /// In a system of its own, where Flathub and the password play no part.
    fn root(&self, line: &str) -> (i32, String) {
        self.run(&format!("--root {} {line}", self.dir.join("root").display()))
    }
    fn has(&self, name: &str) -> bool {
        self.get("installed").lines().any(|l| l.starts_with(&format!("{name} ")))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn nothing_happens_without_a_yes() {
    let w = World::new();
    for line in ["install painter", "remove editor", "install -n painter", "remove -n editor", "install org.fake.Paint"] {
        let (code, out) = w.run(line);
        assert!(out.contains("Nothing was changed"), "{line}: {out}");
        assert_eq!(code, i32::from(!line.contains("-n")), "{line}");
    }
    assert!(!w.has("painter") && w.has("editor") && w.get("apps").is_empty());
    assert!(!w.get("log").contains("sudo"), "asked for a password too early");
}

#[test]
fn install_then_undo_puts_everything_back() {
    let w = World::new();
    let before = w.get("installed");
    let (code, out) = w.root("install -y painter");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("With 1 package it needs") && out.contains("brush 2") && out.contains("Done: 2 installed"), "{out}");
    assert!(w.has("painter") && w.has("brush"));
    assert!(w.root("history").1.contains("install painter"));
    let (code, out) = w.root("undo -y");
    assert_eq!(code, 0, "{out}");
    assert_eq!(w.get("installed"), before);
    assert_eq!(w.root("undo -y").0, 1);
}

#[test]
fn undo_of_a_removal_installs_it_again() {
    let w = World::new();
    assert_eq!(w.root("remove -y editor").0, 0);
    assert!(!w.has("editor"));
    assert_eq!(w.root("undo -y").0, 0);
    assert!(w.has("editor"));
}

#[test]
fn undo_keeps_what_something_else_needs_now() {
    let w = World::new();
    w.root("install -y painter");
    w.put("deps", "editor needs lib\npainter needs brush\neditor needs brush\n");
    assert_eq!(w.root("undo -y").0, 0);
    assert!(!w.has("painter") && w.has("brush"));
}

#[test]
fn vital_and_needed_packages_stay() {
    let w = World::new();
    let (code, out) = w.root("remove -y glibc");
    assert_eq!(code, 1);
    assert!(out.contains("glibc stays"), "{out}");
    let (code, out) = w.root("remove -y lib");
    assert_eq!(code, 1);
    assert!(out.contains("lib is needed by 1 installed package") && out.contains("editor"), "{out}");
    assert!(w.has("glibc") && w.has("lib"));
}

#[test]
fn clean_leaves_what_is_vital_or_needed() {
    let w = World::new();
    w.put("installed", "glibc 1_1 auto\nlib 1_1 auto\neditor 1_1 manual\nsolo 1_1 auto\n");
    w.put("orphans", "glibc lib solo");
    for f in ["solo-1_1.x86_64.xbps", "solo-0.9_1.x86_64.xbps", "solo-0.9_1.x86_64.xbps.sig2", "notes.txt"] {
        w.put(&format!("root/var/cache/xbps/{f}"), "x");
    }
    let (code, out) = w.root("clean -y");
    assert_eq!(code, 0, "{out}");
    assert!(w.has("glibc") && w.has("lib") && !w.has("solo"), "{out}");
    let mut left: Vec<_> = fs::read_dir(w.dir.join("root/var/cache/xbps")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["notes.txt", "solo-1_1.x86_64.xbps"]);
}

#[test]
fn downloads_go_to_xbps_before_it_starts() {
    let w = World::new();
    let (code, out) = w.root("install -y painter");
    assert_eq!(code, 0);
    assert!(out.contains("Downloaded 2 packages"), "{out}");
    assert!(w.dir.join("root/var/cache/xbps/painter-3_1.x86_64.xbps").exists());
    assert!(w.dir.join("root/var/cache/xbps/brush-2_1.x86_64.xbps.sig2").exists());
}

#[test]
fn a_damaged_download_is_fetched_once_more() {
    let w = World::new();
    w.put("says-xbps-install", "ERROR: brush-2_1: the RSA signature is not valid!\n");
    w.put("once", "");
    let (code, out) = w.root("install -y painter");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Fetching it again") && w.has("painter"));
    assert!(!w.dir.join("root/var/cache/xbps/brush-2_1.x86_64.xbps").exists());
    // when it stays damaged, it stops
    let w = World::new();
    w.put("says-xbps-install", "ERROR: brush-2_1: the RSA signature is not valid!\n");
    let (code, out) = w.root("install -y painter");
    assert_eq!(code, 1);
    assert!(out.contains("damaged") && !w.has("painter"), "{out}");
}

#[test]
fn errors_are_plain() {
    for (said, plain) in [
        ("ERROR: failed to fetch file `https://x': No address record", "Check the internet"),
        ("ERROR: Connection timed out", "did not answer"),
        ("ERROR: unpack failed: No space left on device", "free space"),
        ("ERROR: failed to lock pkgdb: Resource temporarily unavailable", "Another install"),
        ("ERROR: something odd", "something odd"),
    ] {
        let w = World::new();
        w.put("says-xbps-install", said);
        let (code, out) = w.root("install -y solo");
        assert_eq!(code, 1);
        assert!(out.contains(plain), "{said}: {out}");
        assert!(!w.has("solo") && w.root("history").1.contains("not changed anything"));
    }
}

#[test]
fn a_wrong_password_changes_nothing() {
    let w = World::new();
    w.put("no-password", "");
    let (code, out) = w.run("install -y solo");
    assert_eq!(code, 1);
    assert!(out.contains("password was not accepted") && !w.has("solo"), "{out}");
}

#[test]
fn names_that_do_not_exist() {
    let w = World::new();
    let (code, out) = w.root("install -y paintr");
    assert_eq!(code, 1);
    assert!(out.contains("no package called paintr") && out.contains("Did you mean: painter"), "{out}");
    assert_eq!(w.root("install -y editor").1.trim(), "editor is already installed.");
    assert_eq!(w.root("remove -y painter").0, 1);
    assert_eq!(w.root("info nothing").0, 1);
}

#[test]
fn update_holds_back_what_waits_and_lets_go_again() {
    let w = World::new();
    w.put("repo", "glibc 1_1\nlib 2_1\neditor 1_1\nsolo 2_1\n");
    w.put("installed", "glibc 1_1 manual\nlib 1_1 auto\neditor 1_1 manual\nsolo 1_1 manual\n");
    w.put("waiting", "editor-1_1: broken, unresolvable shlib `libnew.so.1'\n");
    let (code, out) = w.root("update -y");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Wait until their source has caught up"), "{out}");
    // what is about to change is said before the question
    assert!(out.contains("solo 2"), "{out}");
    let now = w.get("installed");
    assert!(now.contains("solo 2_1") && now.contains("lib 1_1"), "{now}");
    assert!(w.get("held").is_empty(), "still held back: {}", w.get("held"));
    assert_eq!(fs::read_dir(w.dir.join("tmp")).unwrap().count(), 0, "the copy is still there");
    let (code, out) = w.root("undo -y");
    assert_eq!(code, 1);
    assert!(out.contains("cannot go back one by one"), "{out}");
}

#[test]
fn what_the_person_holds_back_stays_so() {
    let w = World::new();
    w.put("repo", "lib 2_1\neditor 1_1\nsolo 2_1\n");
    w.put("installed", "lib 1_1 auto\neditor 1_1 manual\nsolo 1_1 manual\n");
    w.put("waiting", "editor-1_1: broken, unresolvable shlib `libnew.so.1'\n");
    // the owner of the library, which is held back for the update too
    w.put("held", "lib\n");
    let (code, out) = w.root("update -y");
    assert_eq!(code, 0, "{out}");
    assert_eq!(w.get("held"), "lib\n");
    let now = w.get("installed");
    assert!(now.contains("solo 2_1") && now.contains("lib 1_1"), "{now}");
}

#[test]
fn what_waits_is_left_out_although_others_bring_it() {
    let w = World::new();
    // naming glibc to XBPS would bring lib, which has to wait
    w.put("deps", "lib needs glibc\neditor needs lib\n");
    w.put("repo", "glibc 2_1\nlib 2_1\neditor 1_1\n");
    w.put("waiting", "editor-1_1: broken, unresolvable shlib `libnew.so.1'\n");
    let (code, out) = w.root("update -n");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("glibc 2") && !out.contains("lib 2"), "{out}");
    assert!(!w.get("log").contains("sudo") && w.get("held").is_empty());
}

#[test]
fn what_needs_a_waiting_package_waits_too() {
    let w = World::new();
    w.put("repo", "lib 2_1\neditor 2_1\nsolo 2_1\n");
    w.put("installed", "lib 1_1 auto\neditor 1_1 manual\nother 1_1 manual\nsolo 1_1 manual\n");
    w.put("asks", "editor asks lib>=2_1\n");
    w.put("waiting", "other-1_1: broken, unresolvable shlib `libnew.so.1'\nMISSING: lib>=2_1\n");
    let (code, out) = w.root("update -y");
    assert_eq!(code, 0, "{out}");
    let now = w.get("installed");
    assert!(now.contains("solo 2_1") && now.contains("lib 1_1") && now.contains("editor 1_1"), "{now}");
}

#[test]
fn nothing_is_asked_when_all_have_to_wait() {
    let w = World::new();
    w.put("repo", "lib 2_1\n");
    w.put("waiting", "editor-1_1: broken, unresolvable shlib `libnew.so.1'\n");
    let (code, out) = w.root("update");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("nothing else to update") && !out.contains("Update?"), "{out}");
}

#[test]
fn the_package_tools_come_first_and_the_rest_is_shown() {
    let w = World::new();
    w.put("repo", "xbps 2_1\nsolo 2_1\n");
    w.put("installed", "xbps 1_1 manual\nsolo 1_1 manual\n");
    let (code, out) = w.root("update -n");
    assert_eq!(code, 0);
    assert!(out.contains("shown after that") && !out.contains("solo"), "{out}");
    let (code, out) = w.root("update -y");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("xbps 2") && out.contains("solo 2"), "{out}");
    assert!(w.get("installed").contains("solo 2_1"));
}

#[test]
fn a_held_package_is_named() {
    let w = World::new();
    w.put("repo", "solo 2_1\nxbps 2_1\n");
    w.put("installed", "solo 1_1 manual\n");
    w.put("held", "solo\n");
    let (code, out) = w.root("update");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Held back by you: solo") && out.contains("Everything else"), "{out}");
}

#[test]
fn an_undo_that_was_cut_off_is_gone_on_with() {
    let w = World::new();
    let dir = w.dir.join(".local/state/toren/tpm");
    fs::create_dir_all(&dir).unwrap();
    let root = w.dir.join("root");
    let line = |id: u32, what: &str, added: &str, removed: &str| {
        format!("{{\"id\":{id},\"time\":1,\"what\":\"{what}\",\"root\":\"{}\",\"source\":\"xbps\",\"added\":[{added}],\"removed\":[{removed}],\"updated\":[],\"snapshot\":\"\"}}\n", root.display())
    };
    // solo is gone again, brush is not back yet
    fs::write(dir.join("history.jsonl"), line(1, "swap", "\"solo\"", "\"brush\"") + &line(2, "undo 1", "", "\"solo\"")).unwrap();
    let (code, out) = w.root("undo -y");
    assert_eq!(code, 0, "{out}");
    assert!(w.has("brush") && !w.has("solo"), "{out}");
}

#[test]
fn an_undo_in_two_steps_is_not_undone_again() {
    let w = World::new();
    // one change that added a package and removed another
    let dir = w.dir.join(".local/state/toren/tpm");
    fs::create_dir_all(&dir).unwrap();
    let root = w.dir.join("root");
    let line = format!(
        "{{\"id\":1,\"time\":1,\"what\":\"swap\",\"root\":\"{}\",\"source\":\"xbps\",\"added\":[\"solo\"],\"removed\":[\"brush\"],\"updated\":[],\"snapshot\":\"\"}}\n",
        root.display()
    );
    fs::write(dir.join("history.jsonl"), line).unwrap();
    w.put("installed", "glibc 1_1 manual\nsolo 1_1 manual\n");
    let (code, out) = w.root("undo -y");
    assert_eq!(code, 0, "{out}");
    assert!(w.has("brush") && !w.has("solo"));
    let (code, out) = w.root("undo -y");
    assert_eq!(code, 1, "{out}");
    assert!(w.has("brush") && !w.has("solo"), "{out}");
}

#[test]
fn a_failed_update_lets_go_too() {
    let w = World::new();
    w.put("repo", "lib 2_1\neditor 1_1\nsolo 2_1\n");
    w.put("installed", "lib 1_1 auto\neditor 1_1 manual\nsolo 1_1 manual\n");
    w.put("waiting", "editor-1_1: broken, unresolvable shlib `libnew.so.1'\n");
    w.put("says-xbps-install", "ERROR: Connection timed out");
    // looking for updates has -n and is not touched by the error above
    let (code, out) = w.root("update -y");
    assert_eq!(code, 1, "{out}");
    assert!(w.get("log").contains("-m hold") && w.get("held").is_empty());
}

#[test]
fn reinstall_never_goes_back() {
    let w = World::new();
    w.put("installed", "solo 2_1 manual\n");
    let (code, out) = w.root("reinstall -y solo");
    assert_eq!(code, 1);
    assert!(out.contains("2_1 is installed") && w.get("installed").contains("solo 2_1"), "{out}");
}

#[test]
fn flathub_apps() {
    let w = World::new();
    let (code, out) = w.run("install -y paint");
    assert_eq!(code, 0, "{out}");
    assert!(w.get("apps").contains("org.fake.Paint"));
    assert!(w.run("search draw").1.contains("installed"));
    assert_eq!(w.run("undo -y").0, 0);
    assert!(!w.get("apps").contains("org.fake.Paint"));
    // the short names of toren pkg keep their source
    assert_eq!(w.run("install -y spotify").0, 0);
    assert!(w.get("apps").contains("com.spotify.Client"));
    assert_eq!(w.run("remove -y spotify").0, 0);
    assert!(!w.get("apps").contains("com.spotify.Client"));
    assert_eq!(w.run("install -y node").0, 0);
    assert!(w.get("log").contains("mise use -g node"));
}

#[test]
fn a_repository_can_be_chosen() {
    let w = World::new();
    assert_eq!(w.root("-repo https://other.invalid/x install -y solo").0, 0);
    assert!(w.get("log").contains("-i -Rhttps://other.invalid/x"));
}

#[test]
fn sources_are_checked() {
    let w = World::new();
    assert_eq!(w.root("sources add http://plain.invalid -y").0, 1);
    let (code, out) = w.root("sources add https://empty.invalid/x -y");
    assert_eq!(code, 1);
    assert!(out.contains("not added"), "{out}");
    assert_eq!(fs::read_dir(w.dir.join("root/etc/xbps.d")).unwrap().count(), 0);
    assert_eq!(w.root("sources remove https://repo.invalid/voidlinux -y").0, 1);
}

#[test]
fn xbps_as_it_is() {
    let w = World::new();
    w.run("xbps install -y solo");
    assert!(w.get("log").contains("sudo xbps-install -y solo"));
    w.run("xbps query -l");
    assert!(!w.get("log").contains("sudo xbps-query"));
    assert_eq!(w.run("xbps ../../bin/sh").0, 2);
    assert_eq!(w.run("xbps nothing").0, 2);
}

#[test]
fn wrong_use_is_explained() {
    let w = World::new();
    for line in ["bogus", "install", "info", "info a b", "install --force x", "undo 1 2", "install --from snap x"] {
        let (code, out) = w.run(line);
        assert_eq!(code, 2, "{line}: {out}");
        assert!(out.contains("tpm help"), "{line}");
    }
    assert!(w.run("help").1.contains("tpm install NAME"));
    assert!(w.run("").1.contains("tpm install NAME"));
}

#[test]
fn a_damaged_list_is_fetched_again() {
    for line in ["update -y", "install -y painter", "repair"] {
        let w = World::new();
        let dir = w.dir.join("root/var/db/xbps/https___repo_invalid_voidlinux");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("x86_64-repodata"), "bad").unwrap();
        let (_, out) = w.root("search painter");
        assert!(out.contains("is damaged") && out.contains("tpm update"), "{out}");
        assert_eq!(fs::read_to_string(dir.join("x86_64-repodata")).unwrap(), "bad", "a search changes nothing");
        let (code, out) = w.root(line);
        assert_eq!(code, 0, "{line}: {out}");
        assert!(out.contains("Fetching it again"), "{line}: {out}");
        assert_eq!(fs::read_to_string(dir.join("x86_64-repodata")).unwrap(), "good\n", "{line}");
        assert!(!w.root("search painter").1.contains("damaged"));
    }
}

#[test]
fn toren_update_can_run_it() {
    let w = World::new();
    symlink(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake.sh"), w.dir.join("bin/toren")).unwrap();
    w.put("repo", "glibc 1_1\nlib 2_1\neditor 2_1\n");
    let (code, out) = w.run("update -y --from void --no-snapshot");
    assert_eq!(code, 0, "{out}");
    // Toren reads these lines
    assert!(out.contains("Done: 2 updated in "), "{out}");
    assert!(out.contains("Downloading 2 packages") && out.contains("2 of 2  "), "{out}");
    assert!(!w.get("log").contains("snapshot") && !w.get("log").contains("flatpak"), "{}", w.get("log"));
    let (code, out) = w.run("update -y --from void --no-snapshot");
    assert!(code == 0 && out.contains("Done: Everything is up to date."), "{out}");
}
