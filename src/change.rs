//! The commands that change something. Each one makes a plan with XBPS's own dry
//! run, shows it, asks, does it, and writes down what changed.

use crate::history::{self, Change};
use crate::names::{short, vital, From};
use crate::run::{args, begin, have, lines, quiet, shown, stopped, Admin, Done};
use crate::ui::{accent, ask, bad, bold, busy, dim, done, fancy, gap, good, part, say, size, table, warn, wrap, Answer, Progress};
use crate::trial::Trial;
use crate::xbps::{parse_breaks, parse_missing, parse_plan, parse_waiting, source, split, wanted_name, Step, Xbps};
use crate::{fetch, flatpak, look, plain, Opts};
use std::time::Instant;

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// The name, or how many there are.
fn one_or_many(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        v => plural(v.len(), "package"),
    }
}

/// Asks, unless this is only a look at the plan. True to go on.
fn agreed(o: &Opts, question: &str) -> Result<bool, i32> {
    if o.plan {
        say(&dim("This is only the plan. Nothing was changed."));
        return Ok(false);
    }
    match ask(question, o.yes) {
        Answer::Yes => Ok(true),
        Answer::No => {
            say("Nothing was changed.");
            Ok(false)
        }
        Answer::Nobody => {
            warn("Nothing was changed. Add -y to agree without being asked.");
            Err(1)
        }
    }
}

fn admin(x: &Xbps) -> Result<Option<Admin>, i32> {
    let admin = if x.needs_admin() {
        Some(Admin::ask().map_err(|e| {
            warn(&e);
            1
        })?)
    } else {
        None
    };
    if !x.heal() {
        warn("A list of packages is still damaged. Check the internet connection and try again.");
    }
    Ok(admin)
}

/// Runs an XBPS change and shows one moving line instead of everything it says.
/// What packages tell the person after their install is kept and shown.
fn work(argv: &[String], total: usize) -> Done {
    // XBPS keeps its lines back when it does not write to a terminal
    let mut argv = argv.to_vec();
    if have("stdbuf").is_some() {
        let at = usize::from(argv[0] == "sudo");
        argv.splice(at..at, args(&["stdbuf", "-oL"]));
    }
    let argv = &argv;
    let line = Progress::new();
    let (mut n, mut notes, mut in_note) = (0, Vec::new(), false);
    let result = lines(argv, |l| {
        let name = |l: &str| split(l.split([':', ' ']).next().unwrap_or("")).map(|p| p.0.to_string());
        if l.contains(": post-install message:") {
            in_note = true;
            notes.push(format!("\n{}", bold(&name(l).unwrap_or_default())));
        } else if in_note && !l.starts_with("[*]") && name(l).is_none() {
            if !l.trim_matches('=').is_empty() {
                notes.push(format!("  {l}"));
            }
        } else {
            in_note = false;
            if l.contains(": unpacking") || l.contains(": updating to") || l.starts_with("Removing `") {
                n += 1;
                let who = l.split('`').nth(1).and_then(|p| split(p.trim_end_matches(['\'', '.', ' ']))).map(|p| p.0.to_string()).or_else(|| name(l));
                line.count(n.min(total.max(1)), total.max(1), &who.unwrap_or_default());
            } else if l.contains(": configuring") {
                line.show(&format!("Setting up {}", name(l).unwrap_or_default()));
            } else if l.starts_with("[*] Verifying") {
                line.show("Checking the signatures");
            } else if l.starts_with("[*] Updating") {
                line.show("Fetching the lists of packages");
            }
        }
    });
    line.clear();
    if result.ok {
        notes.iter().for_each(|l| say(l));
    }
    result
}

struct Plan {
    steps: Vec<Step>,
    /// The lists on this computer are old, so the change must fetch them too.
    sync: bool,
}

/// XBPS's plan for some packages. Old lists are fetched into memory for it, which needs no password.
fn plan(x: &Xbps, flags: &[&str], names: &[String]) -> Result<Plan, Done> {
    let sync = !x.fresh();
    let go = |memory: bool| {
        let mut v = x.cmd("install", if memory { &["-M", "-n"] } else { &["-n"] });
        v.extend(args(flags));
        v.extend(names.iter().cloned());
        quiet(&v)
    };
    let mut d = go(sync);
    let mut fetched = sync;
    // Something is missing or does not fit: newer lists may know more
    if !d.ok && !sync {
        let again = go(true);
        if again.ok {
            d = again;
            fetched = true;
        }
    }
    if d.ok {
        Ok(Plan { steps: parse_plan(&d.out), sync: fetched })
    } else {
        Err(d)
    }
}

/// The names in order; a long list is cut unless --all was asked for.
fn names_of(o: &Opts, mut v: Vec<String>) {
    v.sort_by_key(|n| n.to_lowercase());
    let max = if o.all { v.len() } else { 30 };
    // a cut that hides one or two names helps nobody
    let max = if v.len() <= max + 5 { v.len() } else { max };
    say(&wrap(&v[..max], 2));
    if v.len() > max {
        say(&dim(&format!("  and {} more; see them with --all", v.len() - max)));
    }
}

/// One package a line, with its mark, versions and size.
fn rows(o: &Opts, steps: &[&Step]) {
    const MOST: usize = 20;
    if steps.len() > MOST && !o.all {
        return names_of(o, steps.iter().map(|s| label(s)).collect());
    }
    let short = |v: &str| v.split('_').next().unwrap_or("").to_string();
    let changes = |s: &Step| matches!(s.action.as_str(), "update" | "downgrade");
    let here = if steps.iter().any(|s| changes(s)) { o.x.installed() } else { Default::default() };
    let mut steps = steps.to_vec();
    steps.sort_by_key(|s| s.name.to_lowercase());
    let mark = match steps.first().map(|s| s.action.as_str()) {
        Some("remove") => bad("−"),
        Some("install") => good("+"),
        _ => accent("↑"),
    };
    let row = |s: &&Step| {
        let version = match here.get(&s.name).filter(|_| changes(s)) {
            // a new build of the same version
            Some(old) if short(&old.version) == short(&s.version) => format!("{} → {}", old.version, s.version),
            Some(old) => format!("{} → {}", short(&old.version), short(&s.version)),
            None => short(&s.version),
        };
        // alone, its size is the total below
        let bytes = if s.action == "remove" { s.installed_size } else { s.download };
        [s.name.clone(), version, if steps.len() > 1 { size(bytes) } else { String::new() }]
    };
    table(&mark, &steps.iter().map(row).collect::<Vec<_>>());
}

fn label(s: &Step) -> String {
    format!("{} {}", s.name, s.version.split('_').next().unwrap_or(""))
}

fn show_steps(o: &Opts, steps: &[Step], asked: &[String]) {
    let pick = |action: &str| steps.iter().filter(|s| s.action == action).collect::<Vec<_>>();
    let new = pick("install");
    let (mine, others): (Vec<&Step>, Vec<&Step>) = new.into_iter().partition(|s| asked.is_empty() || asked.contains(&s.name));
    if !mine.is_empty() {
        part("Install");
        if fancy() {
            rows(o, &mine);
        }
        for s in mine.iter().filter(|_| !fancy()) {
            say(&format!("  {}  {}", label(s), dim(&format!("from {}", source(&s.repo)))));
        }
    }
    if !others.is_empty() {
        part(&format!("With {} it needs", plural(others.len(), "package")));
        if fancy() { rows(o, &others) } else { names_of(o, others.iter().map(|s| label(s)).collect()) }
    }
    for (action, title) in [("update", "Update"), ("downgrade", "Go back to an older version"), ("reinstall", "Install again"), ("remove", "Remove")] {
        let v = pick(action);
        if !v.is_empty() {
            part(title);
            if fancy() { rows(o, &v) } else { names_of(o, v.iter().map(|s| label(s)).collect()) }
        }
    }
}

/// Whether a step puts files on the disk. A held package is in the plan and stays as it is.
fn unpacks(s: &Step) -> bool {
    matches!(s.action.as_str(), "install" | "update" | "reinstall" | "downgrade")
}

/// What a plan adds to the disk, less what it replaces.
fn disk(x: &Xbps, steps: &[Step]) -> i64 {
    let replaced: std::collections::HashSet<&str> = steps.iter().filter(|s| unpacks(s) && s.action != "install").map(|s| s.name.as_str()).collect();
    let old: u64 = if replaced.is_empty() { 0 } else { x.sizes(&replaced).values().sum() };
    let new: u64 = steps.iter().filter(|s| unpacks(s)).map(|s| s.installed_size).sum();
    new as i64 - old as i64
}

fn too_big(x: &Xbps, steps: &[Step]) -> Option<String> {
    let c = std::ffi::CString::new(x.path("/").to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let free = s.f_bavail as u64 * s.f_frsize as u64;
    // the old versions make room, as in XBPS's own check
    let need = disk(x, steps).max(0) as u64 + steps.iter().filter(|s| unpacks(s)).map(|s| s.download).sum::<u64>();
    (need > free).then(|| format!("There is not enough free space: this needs up to {}, and {} is free. Free some with: tpm clean", size(need), size(free)))
}

/// Does an install or update that was agreed to. The history gets what really changed.
fn carry_out(o: &Opts, p: &Plan, flags: &[&str], names: &[String], what: &str, snapshot: &str) -> i32 {
    let x = &o.x;
    let before = x.installed();
    begin();
    let got = fetch::ahead(x, &p.steps);
    if stopped() {
        warn("Stopped. Nothing was changed; the download goes on from here next time.");
        return 130;
    }
    if let Some(g) = &got {
        say(&dim(&format!("Downloaded {}, {}, in {:.1} s", plural(g.files, "package"), size(g.bytes), g.seconds)));
    }
    let start = Instant::now();
    let run = |sync: bool| {
        let mut v = x.admin("install", if sync { &["-S", "-y"] } else { &["-y"] });
        v.extend(args(flags));
        v.extend(names.iter().cloned());
        work(&v, p.steps.len())
    };
    let mut d = run(p.sync);
    if !d.ok && !stopped() && d.all().contains("must be updated") {
        // XBPS wants its own new version before anything else
        let own = work(&x.admin("install", &["-S", "-y", "-u", "xbps"]), 1);
        d = if own.ok { run(false) } else { own };
    }
    if !d.ok && !stopped() && d.all().contains("import pubkey") && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        // XBPS shows the key and asks
        say("A package source shows its key for the first time.");
        if shown(&x.admin("install", &["-S"])) == 0 {
            d = run(false);
        }
    }
    if !d.ok && !stopped() && d.all().contains("signature is not valid") {
        // XBPS throws away one damaged file each time. Without all of ours it fetches
        // them itself, once more.
        say("A download was damaged. Fetching it again.");
        let cache = x.path("/var/cache/xbps");
        let mut v = if x.needs_admin() { args(&["sudo"]) } else { Vec::new() };
        v.extend(args(&["rm", "-f", "--"]));
        for s in &p.steps {
            let f = cache.join(s.file()).to_string_lossy().into_owned();
            v.extend([f.clone() + ".sig2", f]);
        }
        quiet(&v);
        d = run(false);
    }
    if p.sync && d.ok {
        x.synced();
    }
    let change = Change::between(&before, &x.installed());
    history::add(what, &x.root, "xbps", &change, snapshot);
    if !d.ok {
        if stopped() {
            warn("Stopped.");
        } else {
            plain::explain(&format!("“{what}”"), &d.all());
        }
        if !change.none() {
            warn("Part of it was done. See it with: tpm history");
        }
        return 1;
    }
    let (mut parts, mut words) = (Vec::new(), Vec::new());
    let updated = change.updated.iter().map(|u| u.0.clone()).collect();
    for (v, w) in [(change.added, "installed"), (updated, "updated"), (change.removed, "removed")] {
        if !v.is_empty() {
            parts.push(format!("{} {w}", v.len()));
            words.push(format!("{} {w}", one_or_many(&v)));
        }
    }
    if parts.is_empty() {
        parts.push("finished".into());
        words.push("Finished".into());
    }
    let took = dim(&format!("in {:.1} s", start.elapsed().as_secs_f64()));
    done(&format!("{} {} {took}", good("Done:"), parts.join(", ")), &format!("{} {took}", words.join(", ")));
    0
}

#[derive(Default)]
struct Wanted {
    xbps: Vec<String>,
    apps: Vec<String>,
    mise: Vec<String>,
}

/// Finds the source for each name.
fn resolve(o: &Opts, names: &[String]) -> Result<Wanted, i32> {
    let mut w = Wanted::default();
    for name in names {
        if name.starts_with('-') {
            return Err(crate::usage(&format!("{name} is not an option of tpm.")));
        }
        match o.from {
            Some(From::Xbps) => {
                w.xbps.push(name.clone());
                continue;
            }
            Some(From::Mise) => {
                w.mise.push(name.clone());
                continue;
            }
            _ => {}
        }
        let outside = o.x.root.is_empty() && o.x.only.is_empty();
        if flatpak::is_id(name) && outside {
            w.apps.push(name.clone());
            continue;
        }
        if let Some((from, id)) = short(name).filter(|(f, _)| outside && o.wants(*f)) {
            match from {
                From::Flathub => w.apps.push(id.into()),
                From::Mise => w.mise.push(id.into()),
                From::Xbps => w.xbps.push(id.into()),
            }
            continue;
        }
        if o.wants(From::Xbps) && (o.x.exists(name) || !o.x.value(name, "pkgver", false).is_empty()) {
            w.xbps.push(name.clone());
            continue;
        }
        // The name of an app: "brave" is com.brave.Browser
        if outside && o.wants(From::Flathub) {
            let same: Vec<_> = flatpak::search(name).unwrap_or_default().into_iter().filter(|a| a.name.to_lowercase().replace(' ', "-") == name.to_lowercase() || a.id.rsplit('.').next().is_some_and(|l| l.eq_ignore_ascii_case(name))).collect();
            match same.as_slice() {
                [one] => {
                    w.apps.push(one.id.clone());
                    continue;
                }
                [] => {}
                many => {
                    warn(&format!("Flathub has {} apps called {name}. Which one?", many.len()));
                    many.iter().for_each(|a| warn(&format!("  tpm install {}", a.id)));
                    return Err(1);
                }
            }
        }
        // Lists that are old may not have it yet
        if o.wants(From::Xbps) && !o.x.fresh() && quiet(&o.x.cmd("install", &["-M", "-n", name])).ok {
            w.xbps.push(name.clone());
            continue;
        }
        return Err(look::unknown(o, name));
    }
    Ok(w)
}

pub fn install(o: &Opts, names: &[String]) -> i32 {
    let w = match resolve(o, names) {
        Ok(w) => w,
        Err(c) => return c,
    };
    let here = o.x.installed();
    let (have_it, want): (Vec<String>, Vec<String>) = w.xbps.into_iter().partition(|n| here.contains_key(n));
    for n in &have_it {
        say(&format!("{n} is already installed."));
    }
    let mine = if w.apps.is_empty() { Vec::new() } else { flatpak::installed() };
    let apps: Vec<String> = w
        .apps
        .into_iter()
        .filter(|id| {
            let there = mine.iter().any(|a| a.id == *id);
            if there {
                say(&format!("{id} is already installed."));
            }
            !there
        })
        .collect();
    if want.is_empty() && apps.is_empty() && w.mise.is_empty() {
        return 0;
    }
    let mut p = None;
    if !want.is_empty() {
        match plan(&o.x, &[], &want) {
            Ok(found) => {
                show_steps(o, &found.steps, &want);
                gap();
                say(&look::total(found.steps.iter().map(|s| s.download).sum(), disk(&o.x, &found.steps)));
                if let Some(problem) = too_big(&o.x, &found.steps) {
                    warn(&problem);
                    return 1;
                }
                p = Some(found);
            }
            Err(d) => {
                plain::explain("Planning this", &d.all());
                return 1;
            }
        }
    }
    if !apps.is_empty() {
        flatpak::add_flathub();
        part("Install from Flathub");
        for id in &apps {
            let d = flatpak::details(id);
            if d.is_empty() {
                warn(&format!("Flathub has no app called {id}, or it did not answer."));
                return 1;
            }
            let get = |k: &str| d.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
            say(&format!("  {id} {}  {}", get("Version"), dim(&format!("download {}, on the disk {}", get("Download Size"), get("Installed Size")))));
        }
    }
    if !w.mise.is_empty() {
        part("Install with mise, for you only");
        say(&wrap(&w.mise, 2));
    }
    match agreed(o, "Install?") {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    if let Some(p) = p {
        let _admin = match admin(&o.x) {
            Ok(a) => a,
            Err(c) => return c,
        };
        let c = carry_out(o, &p, &[], &want, &format!("install {}", want.join(" ")), "");
        if c != 0 {
            return c;
        }
    }
    if !apps.is_empty() {
        let mut v = args(&["flatpak", "install", "--user", "-y", "flathub"]);
        v.extend(apps.iter().cloned());
        let code = shown(&v);
        app_history(&mine, &format!("install {}", apps.join(" ")));
        if code != 0 {
            warn("The Flathub install did not work.");
            return 1;
        }
    }
    if !w.mise.is_empty() {
        let mut v = args(&["mise", "use", "-g"]);
        v.extend(w.mise);
        return i32::from(shown(&v) != 0);
    }
    0
}

fn app_history(before: &[flatpak::App], what: &str) {
    let after = flatpak::installed();
    let missing = |a: &[flatpak::App], b: &[flatpak::App]| a.iter().filter(|x| !b.iter().any(|y| y.id == x.id)).map(|x| x.id.clone()).collect();
    let updated = after.iter().filter_map(|a| before.iter().find(|b| b.id == a.id && b.version != a.version).map(|b| (a.id.clone(), b.version.clone(), a.version.clone()))).collect();
    history::add(what, "", "flathub", &Change { added: missing(&after, before), removed: missing(before, &after), updated }, "");
}

/// Names that removing these would break, or an empty list.
fn removal(x: &Xbps, names: &[String]) -> Result<Vec<Step>, Done> {
    let mut v = x.cmd("remove", &["-n"]);
    v.extend(names.iter().cloned());
    let d = quiet(&v);
    if d.ok { Ok(parse_plan(&d.out)) } else { Err(d) }
}

/// Takes the packages off the list that something else needs.
fn only_unneeded(x: &Xbps, names: &mut Vec<String>) -> Result<(), Done> {
    while !names.is_empty() {
        let Err(d) = removal(x, names) else { break };
        let breaks = parse_breaks(&d.all());
        let n = names.len();
        names.retain(|p| !breaks.iter().any(|b| b.0 == *p));
        if names.len() == n {
            return Err(d);
        }
    }
    Ok(())
}

fn refuse_vital(names: &[String]) -> bool {
    let parts: Vec<&String> = names.iter().filter(|n| vital(n)).collect();
    for n in &parts {
        warn(&format!("{n} stays: the computer needs it to start, to sign in or to install anything."));
    }
    !parts.is_empty()
}

pub fn remove(o: &Opts, names: &[String]) -> i32 {
    let here = o.x.installed();
    let mine = if o.x.root.is_empty() { flatpak::installed() } else { Vec::new() };
    let (mut packages, mut apps, mut tools) = (Vec::new(), Vec::new(), Vec::new());
    for n in names {
        let id = short(n);
        let app = mine.iter().find(|a| a.id == *n || a.name.to_lowercase().replace(' ', "-") == n.to_lowercase() || id.is_some_and(|(f, i)| f == From::Flathub && a.id == i));
        if o.wants(From::Xbps) && here.contains_key(n) {
            packages.push(n.clone());
        } else if let Some(a) = app.filter(|_| o.wants(From::Flathub)) {
            apps.push(a.clone());
        } else if o.from == Some(From::Mise) || id.is_some_and(|(f, _)| f == From::Mise) {
            tools.push(n.clone());
        } else {
            warn(&format!("{n} is not installed."));
            return 1;
        }
    }
    if refuse_vital(&packages) {
        return 1;
    }
    let steps;
    if !packages.is_empty() {
        match removal(&o.x, &packages) {
            Ok(s) => steps = s,
            Err(d) => {
                let breaks = parse_breaks(&d.all());
                if breaks.is_empty() {
                    plain::explain("Planning this", &d.all());
                    return 1;
                }
                for n in &packages {
                    let by: Vec<String> = breaks.iter().filter(|b| b.0 == *n).map(|b| b.1.clone()).collect();
                    if !by.is_empty() {
                        warn(&format!("{n} is needed by {}:", plural(by.len(), "installed package")));
                        warn(&wrap(&by.iter().take(20).cloned().collect::<Vec<_>>(), 2));
                    }
                }
                warn("Nothing was changed. Remove those first, if you do not need them.");
                return 1;
            }
        }
        show_steps(o, &steps, &packages);
        gap();
        say(&format!("Frees {}", size(steps.iter().map(|s| s.installed_size).sum())));
    }
    if !apps.is_empty() {
        part("Remove from Flathub's apps");
        say(&wrap(&apps.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), 2));
        say(&dim("  Their settings and files are kept."));
    }
    if !tools.is_empty() {
        part("Remove from mise");
        say(&wrap(&tools, 2));
    }
    match agreed(o, "Remove?") {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    if !packages.is_empty() {
        let _admin = match admin(&o.x) {
            Ok(a) => a,
            Err(c) => return c,
        };
        let c = take_out(o, &packages, &format!("remove {}", packages.join(" ")));
        if c != 0 {
            return c;
        }
        let left = orphans(&o.x);
        if !left.is_empty() {
            say(&dim(&format!("{} not needed any more: tpm clean", if left.len() == 1 { "1 package is".into() } else { format!("{} packages are", left.len()) })));
        }
    }
    for a in &apps {
        let scope = if a.scope == "system" { "--system" } else { "--user" };
        if shown(&args(&["flatpak", "uninstall", scope, "-y", &a.id])) != 0 {
            warn(&format!("{} was not removed.", a.id));
            app_history(&mine, "remove");
            return 1;
        }
    }
    if !apps.is_empty() {
        app_history(&mine, &format!("remove {}", apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(" ")));
    }
    if !tools.is_empty() {
        let mut v = args(&["mise", "unuse", "-g"]);
        v.extend(tools);
        return i32::from(shown(&v) != 0);
    }
    0
}

/// Removes packages that may be removed, and writes it down.
fn take_out(o: &Opts, names: &[String], what: &str) -> i32 {
    let before = o.x.installed();
    begin();
    let mut v = o.x.admin("remove", &["-y"]);
    v.extend(names.iter().cloned());
    let d = work(&v, names.len());
    let change = Change::between(&before, &o.x.installed());
    history::add(what, &o.x.root, "xbps", &change, "");
    if !d.ok {
        plain::explain(&format!("“{what}”"), &d.all());
        return 1;
    }
    done(&format!("{} {} removed", good("Done:"), change.removed.len()), &format!("{} removed", one_or_many(&change.removed)));
    0
}

/// What XBPS thinks nothing needs. It counts some parts of the base system too.
fn orphans(x: &Xbps) -> Vec<Step> {
    let d = quiet(&x.cmd("remove", &["-n", "-o"]));
    parse_plan(&d.out).into_iter().filter(|s| s.action == "remove").collect()
}

/// Packages that own the libraries others wait for.
fn owners(x: &Xbps, libs: &[String]) -> Vec<String> {
    libs.iter()
        .filter_map(|l| {
            let d = x.local(&["-o", &format!("/usr/lib/{l}")]);
            d.out.lines().next().and_then(|l| l.split_once(':')).and_then(|(p, _)| split(p)).map(|p| p.0.to_string())
        })
        .collect()
}

/// Packages the person holds back.
fn held_back(x: &Xbps) -> Vec<String> {
    x.local(&["-H"]).out.lines().filter_map(|l| split(l.trim()).map(|p| p.0.to_string())).collect()
}

/// The installed packages that must stay as they are for the rest of an update to go on,
/// from XBPS's reasons for refusing it. `newest` has the newest lists, and only `x` knows
/// which package a file is from.
fn blockers(x: &Xbps, newest: &Xbps, text: &str) -> Vec<String> {
    let here = x.installed();
    let names = |d: Done| d.out.lines().filter_map(|l| split(l.trim()).map(|p| p.0.to_string())).collect::<Vec<_>>();
    let (pkgs, libs) = parse_waiting(text);
    let mut v = owners(x, &libs);
    for p in pkgs {
        if here.contains_key(&p) {
            v.push(p);
        } else {
            // new, and only comes along with an update of these
            v.extend(names(newest.remote(&["-X", &p])));
        }
    }
    v.extend(parse_breaks(text).into_iter().map(|b| b.0));
    for m in parse_missing(text) {
        // the packages whose new version asks for exactly this
        for n in names(newest.remote(&["-X", wanted_name(&m)])) {
            if here.contains_key(&n) && newest.remote(&["-x", &n]).out.lines().any(|l| l.trim() == m) {
                v.push(n);
            }
        }
    }
    v.retain(|n| here.contains_key(n));
    v.sort();
    v.dedup();
    v
}

/// The update without the packages that have to wait, and those packages. Naming the
/// others to XBPS is no way to leave some out: it adds all that depend on a name.
fn without_waiting(x: &Xbps, first: &Done) -> Result<(Vec<Step>, Vec<String>), String> {
    let mut said = first.all();
    if parse_waiting(&said).0.is_empty() && parse_breaks(&said).is_empty() && parse_missing(&said).is_empty() {
        return Err(said);
    }
    busy("Some packages have to wait. Planning without them");
    let trial = Trial::new(x)?;
    let theirs = held_back(x);
    let mut wait: Vec<String> = Vec::new();
    // Holding one back can stop others that need its new version
    for _ in 0..20 {
        let more: Vec<String> = blockers(x, &trial.x, &said).into_iter().filter(|n| !theirs.contains(n) && !wait.contains(n)).collect();
        if more.is_empty() {
            break;
        }
        let mut v = trial.x.cmd("pkgdb", &["-m", "hold"]);
        v.extend(more.iter().cloned());
        let d = quiet(&v);
        if !d.ok {
            return Err(d.all());
        }
        wait.extend(more);
        let d = quiet(&trial.x.cmd("install", &["-n", "-u"]));
        let steps = parse_plan(&d.out);
        // With little space where the copy is, there is a plan and an error
        if d.ok || !steps.is_empty() {
            wait.sort();
            return Ok((steps, wait));
        }
        said = d.all();
    }
    Err(said)
}

/// Holds packages back until it is dropped, also when tpm fails.
struct Held<'a>(&'a Xbps, Vec<String>);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if !self.1.is_empty() {
            let mut v = self.0.admin("pkgdb", &["-m", "unhold"]);
            v.extend(self.1.iter().cloned());
            if !quiet(&v).ok {
                warn(&format!("These are still held back: tpm unhold {}", self.1.join(" ")));
            }
        }
    }
}

pub fn update(o: &Opts, names: &[String]) -> i32 {
    let x = &o.x;
    let apps_too = names.is_empty() && x.root.is_empty() && o.wants(From::Flathub);
    if !names.is_empty() {
        let here = x.installed();
        if let Some(n) = names.iter().find(|n| !here.contains_key(*n)) {
            warn(&format!("{n} is not installed, or not one of XBPS's packages."));
            return 1;
        }
    }
    busy("Looking for updates");
    let mut flags = vec!["-M", "-n", "-u"];
    let names_ref: Vec<&str> = names.iter().map(String::as_str).collect();
    flags.extend(&names_ref);
    let (d, apps) = std::thread::scope(|t| {
        let a = t.spawn(|| if o.wants(From::Xbps) { quiet(&x.cmd("install", &flags)) } else { Done { ok: true, code: 0, out: String::new(), err: String::new() } });
        let b = t.spawn(|| if apps_too { flatpak::updates() } else { Vec::new() });
        (a.join().unwrap(), b.join().unwrap())
    });
    let mut wait = Vec::new();
    let mut steps = parse_plan(&d.out);
    if !d.ok {
        // A repository has not caught up with a new library: the rest can go on
        let rest = if names.is_empty() { without_waiting(x, &d) } else { Err(d.all()) };
        (steps, wait) = match rest {
            Ok(r) => r,
            Err(said) => {
                plain::explain("Looking for updates", &said);
                return 1;
            }
        };
    }
    let theirs: Vec<String> = steps.iter().filter(|s| s.action == "hold" && !wait.contains(&s.name)).map(|s| s.name.clone()).collect();
    if names.is_empty() && theirs.iter().any(|n| n == "xbps") {
        warn("xbps is held back, and XBPS updates nothing else before itself. Let go with: tpm unhold xbps");
        return 1;
    }
    steps.retain(|s| s.action != "hold");
    // XBPS plans nothing else until its own new version is there
    let tools_first = names.is_empty() && steps.iter().any(|s| s.name == "xbps");
    if steps.is_empty() && !o.plan && o.wants(From::Xbps) && !x.broken().is_empty() {
        if let Err(c) = admin(x) {
            return c;
        }
    }
    if !theirs.is_empty() {
        say(&dim(&format!("Held back by you: {}. Let go with: tpm unhold {}", theirs.join(" "), theirs.join(" "))));
    }
    if steps.is_empty() && apps.is_empty() && wait.is_empty() {
        let text = format!("Everything{} is up to date.", if theirs.is_empty() { "" } else { " else" });
        done(&format!("{} {text}", good("Done:")), &text);
        return 0;
    }
    show_steps(o, &steps, &[]);
    if tools_first {
        say(&dim("The package tools come first. The other updates are shown after that."));
    }
    if !wait.is_empty() {
        part("Wait until their source has caught up");
        say(&wrap(&wait, 2));
    }
    if !apps.is_empty() && !tools_first {
        part("Update from Flathub");
        say(&wrap(&apps.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), 2));
    }
    if !steps.is_empty() {
        gap();
        say(&look::total(steps.iter().map(|s| s.download).sum(), disk(x, &steps)));
        if let Some(problem) = too_big(x, &steps) {
            warn(&problem);
            return 1;
        }
    }
    if steps.is_empty() && apps.is_empty() {
        say("There is nothing else to update.");
        return 0;
    }
    match agreed(o, "Update?") {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    if !steps.is_empty() {
        let _admin = match admin(x) {
            Ok(a) => a,
            Err(c) => return c,
        };
        let taken = if o.no_snapshot { Ok(String::new()) } else { snapshot(x) };
        let snapshot = match taken {
            Ok(s) => s,
            Err(e) => {
                warn(&format!("No snapshot could be taken: {e}"));
                if !matches!(ask("Update without one?", false), Answer::Yes) {
                    say("Nothing was changed.");
                    return 1;
                }
                String::new()
            }
        };
        let mut held = Held(x, Vec::new());
        if !wait.is_empty() {
            let mut v = x.admin("pkgdb", &["-m", "hold"]);
            v.extend(wait.iter().cloned());
            begin();
            held.1 = wait.clone();
            let d = quiet(&v);
            if !d.ok {
                plain::explain("Holding packages back", &d.all());
                return 1;
            }
        }
        let p = Plan { steps, sync: true };
        let own = ["xbps".to_string()];
        let version = || x.installed().remove("xbps").map(|p| p.version);
        let old = if tools_first { version() } else { None };
        let c = carry_out(o, &p, &["-u"], if tools_first { &own } else { names }, if names.is_empty() { "update" } else { "update some" }, &snapshot);
        if c != 0 {
            if !snapshot.is_empty() {
                warn(&format!("To go back to before: sudo toren rollback --system {snapshot}"));
            }
            return c;
        }
        if tools_first {
            if version() == old {
                warn("xbps is still the old version, so nothing else was updated.");
                return 1;
            }
            drop(held);
            return update(o, names);
        }
    }
    if !apps.is_empty() {
        let before = flatpak::installed();
        let code = shown(&args(&["flatpak", "update", "-y"]));
        app_history(&before, "update");
        if code != 0 {
            warn("Flathub's apps could not be updated.");
            return 1;
        }
    }
    0
}

/// Toren's own snapshot, where there is one. Its name, or nothing on other systems.
fn snapshot(x: &Xbps) -> Result<String, String> {
    if !x.root.is_empty() || have("toren").is_none() || !btrfs() {
        return Ok(String::new());
    }
    busy("Taking a snapshot");
    let d = quiet(&args(&["sudo", "toren", "snapshot", "create", "--reason", "update"]));
    if !d.ok {
        return Err(plain::details(&d.all()).last().cloned().unwrap_or_default());
    }
    // It names the newest one first
    let list = quiet(&args(&["toren", "snapshot", "list"]));
    Ok(list.out.lines().find_map(|l| l.split_whitespace().next().filter(|n| n.starts_with("pre-update-"))).unwrap_or("").to_string())
}

fn btrfs() -> bool {
    std::fs::read_to_string("/proc/mounts").unwrap_or_default().lines().any(|l| {
        let f: Vec<&str> = l.split(' ').collect();
        f.len() > 2 && f[1] == "/" && f[2] == "btrfs"
    })
}

pub fn past(o: &Opts) -> i32 {
    let list = history::all();
    let shown: Vec<_> = list.iter().rev().filter(|e| e.root == o.x.root).take(if o.all { usize::MAX } else { 15 }).collect();
    if shown.is_empty() {
        say("tpm has not changed anything yet.");
        return 0;
    }
    for e in shown {
        let mut line = format!("{:>4}  {}  {}", e.id, history::date(e.time), bold(&e.what));
        if e.undone {
            line.push_str(&dim("  undone"));
        }
        say(&line);
        for (mark, v) in [(good("+"), &e.change.added), (bad("-"), &e.change.removed)] {
            if !v.is_empty() {
                let some: Vec<String> = v.iter().take(12).cloned().collect();
                let more = if v.len() > 12 { format!(" and {} more", v.len() - 12) } else { String::new() };
                say(&format!("      {mark} {}{more}", some.join(" ")));
            }
        }
        if !e.change.updated.is_empty() {
            let some: Vec<String> = e.change.updated.iter().take(6).map(|(n, a, b)| format!("{n} {a} → {b}")).collect();
            let more = if e.change.updated.len() > 6 { format!(" and {} more", e.change.updated.len() - 6) } else { String::new() };
            say(&format!("      {} {}{more}", accent("↑"), some.join(", ")));
        }
    }
    say(&dim("\nGo back one step with: tpm undo"));
    0
}

pub fn undo(o: &Opts, which: Option<&String>) -> i32 {
    let list: Vec<_> = history::all().into_iter().filter(|e| e.root == o.x.root).collect();
    let entry = match which {
        Some(id) => list.iter().find(|e| e.id.to_string() == *id),
        // one that was cut off half way is gone on with, not turned round
        None => list.iter().rev().find(|e| !e.undone && !e.what.starts_with("undo ")),
    };
    let Some(e) = entry else {
        say(if which.is_some() { "The history has no change with that number." } else { "There is nothing to undo." });
        return 1;
    };
    if e.undone {
        say("That was undone already.");
        return 1;
    }
    say(&format!("Undo {} of {}", bold(&e.what), history::date(e.time)));
    if !e.change.updated.is_empty() {
        warn("Updated packages cannot go back one by one, because the older versions are not kept.");
        if e.snapshot.is_empty() {
            warn("No snapshot was taken before this update. See the ones there are with: toren snapshot");
        } else {
            warn(&format!("The whole system can go back to before this update: sudo toren rollback --system {}", e.snapshot));
        }
        return 1;
    }
    let ok = if e.source == "flathub" { undo_apps(o, e) } else { undo_packages(o, e) };
    match ok {
        Ok(true) => {
            history::undone(e.id);
            // the undo itself is not a step to go back from
            let own = format!("undo {}", e.id);
            for l in history::all().iter().filter(|l| l.id > e.id && l.what == own && !l.undone) {
                history::undone(l.id);
            }
            0
        }
        Ok(false) => 0,
        Err(c) => c,
    }
}

fn undo_apps(o: &Opts, e: &history::Entry) -> Result<bool, i32> {
    let mine = flatpak::installed();
    let out: Vec<_> = mine.iter().filter(|a| e.change.added.contains(&a.id)).collect();
    let back: Vec<String> = e.change.removed.iter().filter(|r| !mine.iter().any(|a| a.id == **r)).cloned().collect();
    out.iter().for_each(|a| say(&format!("  remove {}", a.id)));
    back.iter().for_each(|a| say(&format!("  install {a}")));
    if !agreed(o, "Undo?")? {
        return Ok(false);
    }
    for a in &out {
        let scope = if a.scope == "system" { "--system" } else { "--user" };
        if shown(&args(&["flatpak", "uninstall", scope, "-y", &a.id])) != 0 {
            return Err(1);
        }
    }
    if !back.is_empty() {
        let mut v = args(&["flatpak", "install", "--user", "-y", "flathub"]);
        v.extend(back);
        if shown(&v) != 0 {
            return Err(1);
        }
    }
    app_history(&mine, &format!("undo {}", e.id));
    Ok(true)
}

fn undo_packages(o: &Opts, e: &history::Entry) -> Result<bool, i32> {
    let here = o.x.installed();
    let mut out: Vec<String> = e.change.added.iter().filter(|n| here.contains_key(*n) && !vital(n)).cloned().collect();
    let back: Vec<String> = e.change.removed.iter().filter(|n| !here.contains_key(*n)).cloned().collect();
    // What something else has come to need stays
    if let Err(d) = only_unneeded(&o.x, &mut out) {
        plain::explain("Planning this", &d.all());
        return Err(1);
    }
    let mut p = None;
    if !back.is_empty() {
        match plan(&o.x, &[], &back) {
            Ok(f) => p = Some(f),
            Err(d) => {
                plain::explain("Planning this", &d.all());
                return Err(1);
            }
        }
    }
    if out.is_empty() && back.is_empty() {
        say("Nothing is left to undo: the packages are as they were, or something else needs them now.");
        return Ok(true);
    }
    if !out.is_empty() {
        part("Remove");
        say(&wrap(&out, 2));
    }
    if let Some(p) = &p {
        show_steps(o, &p.steps, &back);
        gap();
        say(&look::total(p.steps.iter().map(|s| s.download).sum(), disk(&o.x, &p.steps)));
    }
    if !agreed(o, "Undo?")? {
        return Ok(false);
    }
    let _admin = admin(&o.x)?;
    let what = format!("undo {}", e.id);
    if !out.is_empty() && take_out(o, &out, &what) != 0 {
        return Err(1);
    }
    if let Some(p) = p {
        if carry_out(o, &p, &[], &back, &what, "") != 0 {
            return Err(1);
        }
    }
    Ok(true)
}

/// Downloads that are neither installed nor the newest: a cleaned folder can still
/// put back what is installed. XBPS's own clean reads every file first, which takes long.
fn old_downloads(x: &Xbps, cache: &std::path::Path) -> Vec<String> {
    let newest = x.available();
    if newest.is_empty() {
        return Vec::new();
    }
    let mut good: std::collections::HashSet<String> = newest.into_iter().map(|p| format!("{}-{}", p.name, p.version)).collect();
    good.extend(x.installed().into_values().map(|p| format!("{}-{}", p.name, p.version)));
    let Ok(dir) = std::fs::read_dir(cache) else { return Vec::new() };
    dir.flatten()
        .filter_map(|f| f.file_name().into_string().ok())
        .filter(|f| {
            // name-1.0_1.x86_64.xbps, and the signature next to it
            let Some(base) = f.strip_suffix(".xbps").or_else(|| f.strip_suffix(".xbps.sig2")) else { return false };
            base.rsplit_once('.').is_some_and(|(pkgver, _)| split(pkgver).is_some() && !good.contains(pkgver))
        })
        .collect()
}

pub fn clean(o: &Opts) -> i32 {
    let mut left: Vec<Step> = orphans(&o.x);
    left.retain(|s| !vital(&s.name));
    let mut free: Vec<String> = left.iter().map(|s| s.name.clone()).collect();
    if only_unneeded(&o.x, &mut free).is_err() {
        free.clear();
    }
    left.retain(|s| free.contains(&s.name));
    let cache = o.x.path("/var/cache/xbps");
    let outdated = old_downloads(&o.x, &cache);
    let bytes: u64 = outdated.iter().filter_map(|f| cache.join(f).metadata().ok()).map(|m| m.len()).sum();
    let (cut, cut_files) = fetch::leftovers();
    if left.is_empty() && outdated.is_empty() && cut_files.is_empty() {
        say("Nothing to clean.");
        return 0;
    }
    if !left.is_empty() {
        part("Remove packages that nothing needs");
        say(&wrap(&left.iter().map(|s| s.name.clone()).collect::<Vec<_>>(), 2));
        say(&dim("  To keep one: tpm keep NAME"));
    }
    if !outdated.is_empty() {
        gap();
        say(&format!("{} {}", bold("Delete old downloads"), dim(&plural(outdated.iter().filter(|f| f.ends_with(".xbps")).count(), "package"))));
    }
    if cut > 0 {
        part("Delete unfinished downloads");
    }
    gap();
    say(&format!("Frees about {}", size(bytes + cut + left.iter().map(|s| s.installed_size).sum::<u64>())));
    match agreed(o, "Clean?") {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    for f in cut_files {
        let _ = std::fs::remove_file(f);
    }
    if left.is_empty() && outdated.is_empty() {
        return 0;
    }
    let _admin = match admin(&o.x) {
        Ok(a) => a,
        Err(c) => return c,
    };
    if !outdated.is_empty() {
        for some in outdated.chunks(1000) {
            let mut v = if o.x.needs_admin() { args(&["sudo"]) } else { Vec::new() };
            v.extend(args(&["rm", "-f", "--"]));
            v.extend(some.iter().map(|f| cache.join(f).to_string_lossy().into_owned()));
            let d = quiet(&v);
            if !d.ok {
                plain::explain("Deleting old downloads", &d.all());
                return 1;
            }
        }
    }
    if !left.is_empty() {
        return take_out(o, &left.into_iter().map(|s| s.name).collect::<Vec<_>>(), "clean");
    }
    done(&good("Done."), "Cleaned");
    0
}

/// An XBPS command for some packages, as administrator, with its result in words.
fn simple(o: &Opts, tool: &str, flags: &[&str], names: &[String], doing: &str, then: &str) -> i32 {
    if o.plan {
        say(&format!("Would run: {}", o.x.cmd(tool, flags).into_iter().chain(names.iter().cloned()).collect::<Vec<_>>().join(" ")));
        return 0;
    }
    let here = o.x.installed();
    if let Some(n) = names.iter().find(|n| !here.contains_key(*n)) {
        warn(&format!("{n} is not installed."));
        return 1;
    }
    let _admin = match admin(&o.x) {
        Ok(a) => a,
        Err(c) => return c,
    };
    let mut v = o.x.admin(tool, flags);
    v.extend(names.iter().cloned());
    let d = work(&v, names.len());
    if !d.ok {
        plain::explain(doing, &d.all());
        return 1;
    }
    done(then, then);
    0
}

pub fn hold(o: &Opts, names: &[String]) -> i32 {
    if names.is_empty() {
        let v = held_back(&o.x);
        if v.is_empty() {
            say("No package is held back.");
        }
        v.iter().for_each(|n| say(n));
        return 0;
    }
    simple(o, "pkgdb", &["-m", "hold"], names, "Holding back", &format!("Held back from updates: {}. Let go with: tpm unhold {}", names.join(" "), names.join(" ")))
}

pub fn unhold(o: &Opts, names: &[String]) -> i32 {
    simple(o, "pkgdb", &["-m", "unhold"], names, "Letting go", &format!("Updated again from now on: {}", names.join(" ")))
}

pub fn keep(o: &Opts, names: &[String]) -> i32 {
    simple(o, "pkgdb", &["-m", "manual"], names, "Keeping", &format!("tpm clean will never remove: {}", names.join(" ")))
}

pub fn repair(o: &Opts, names: &[String]) -> i32 {
    if names.is_empty() {
        return simple(o, "reconfigure", &["-f", "-a"], names, "Setting up again", "Every package was set up again.");
    }
    simple(o, "reconfigure", &["-f"], names, "Setting up again", &format!("Set up again: {}. If it still does not work: tpm reinstall {}", names.join(" "), names.join(" ")))
}

pub fn reinstall(o: &Opts, names: &[String]) -> i32 {
    let here = o.x.installed();
    if let Some(n) = names.iter().find(|n| !here.contains_key(*n)) {
        warn(&format!("{n} is not installed."));
        return 1;
    }
    match plan(&o.x, &["-f"], names) {
        Ok(p) => {
            // The first source may have another version than the one that is installed
            let other: Vec<&Step> = p.steps.iter().filter(|s| here.get(&s.name).is_some_and(|h| h.version != s.version)).collect();
            if !other.is_empty() {
                for s in &other {
                    warn(&format!("{} {} is installed, but {} has {}.", s.name, here[&s.name].version, s.repo, s.version));
                    let same = o.x.repos().into_iter().map(|r| r.1).find(|r| {
                        let one = Xbps { root: o.x.root.clone(), only: vec![r.clone()] };
                        one.value(&s.name, "pkgver", true) == format!("{}-{}", s.name, here[&s.name].version)
                    });
                    if let Some(r) = same {
                        warn(&format!("Take the same version from its own source: tpm reinstall {} --repo {r}", s.name));
                    }
                }
                warn("Nothing was changed.");
                return 1;
            }
            show_steps(o, &p.steps, names);
            match agreed(o, "Install again?") {
                Ok(true) => {}
                Ok(false) => return 0,
                Err(c) => return c,
            }
            let _admin = match admin(&o.x) {
                Ok(a) => a,
                Err(c) => return c,
            };
            carry_out(o, &p, &["-f"], names, &format!("reinstall {}", names.join(" ")), "")
        }
        Err(d) => {
            plain::explain("Planning this", &d.all());
            1
        }
    }
}

pub fn download(o: &Opts, names: &[String]) -> i32 {
    let p = match plan(&o.x, &[], names) {
        Ok(p) => p,
        Err(d) => {
            plain::explain("Planning this", &d.all());
            return 1;
        }
    };
    if p.steps.is_empty() {
        say("Everything of that is installed already.");
        return 0;
    }
    show_steps(o, &p.steps, names);
    gap();
    say(&look::total(p.steps.iter().map(|s| s.download).sum(), 0));
    match agreed(o, "Download?") {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    let _admin = match admin(&o.x) {
        Ok(a) => a,
        Err(c) => return c,
    };
    fetch::ahead(&o.x, &p.steps);
    let mut v = o.x.admin("install", if p.sync { &["-S", "-y", "-D"] } else { &["-y", "-D"] });
    v.extend(names.iter().cloned());
    let d = work(&v, p.steps.len());
    if !d.ok {
        plain::explain("The download", &d.all());
        return 1;
    }
    let text = format!("The packages are in {}. tpm install uses them.", o.x.path("/var/cache/xbps").display());
    done(&format!("{} {text}", good("Done.")), &text);
    0
}

pub fn check(o: &Opts, names: &[String]) -> i32 {
    let _admin = match admin(&o.x) {
        Ok(a) => a,
        Err(c) => return c,
    };
    busy("Comparing every file with its package");
    let mut v = o.x.admin("pkgdb", if names.is_empty() { &["-a"] } else { &[] });
    v.extend(names.iter().cloned());
    let d = lines(&v, |_| {});
    let text = d.all();
    let problems: Vec<&str> = text.lines().filter(|l| l.contains("ERROR") || l.contains("missing") || l.contains("mismatch") || l.contains("not installed")).collect();
    if problems.is_empty() && d.ok {
        done(&format!("{} Every package is whole.", good("Done:")), "Every package is whole.");
        return 0;
    }
    let mut damaged: Vec<String> = problems.iter().filter_map(|l| l.trim_start_matches("ERROR: ").split([':', ' ']).next().map(|n| split(n).map(|p| p.0).unwrap_or(n).to_string())).collect();
    damaged.sort();
    damaged.dedup();
    let here = o.x.installed();
    damaged.retain(|n| here.contains_key(n));
    problems.iter().take(20).for_each(|l| warn(&format!("  {}", l.trim_start_matches("ERROR: "))));
    if damaged.is_empty() {
        plain::explain("The check", &text);
    } else {
        warn(&format!("Damaged or changed: {}", damaged.join(" ")));
        warn(&format!("Install again with: tpm reinstall {}", damaged.join(" ")));
    }
    1
}

/// Programs that more than one package offers, like which `sh` or `vi` it is.
pub fn default(o: &Opts, words: &[String]) -> i32 {
    match words {
        [] => shown(&o.x.cmd("alternatives", &["-l"])),
        [pkg] => simple(o, "alternatives", &["-s"], std::slice::from_ref(pkg), "Choosing", &format!("{pkg} is the default now.")),
        [pkg, group] => simple(o, "alternatives", &["-g", group, "-s"], std::slice::from_ref(pkg), "Choosing", &format!("{pkg} is the default for {group} now.")),
        _ => crate::usage("tpm default takes a package, and the group if you want only one."),
    }
}

/// The settings file of a source that was added here.
fn source_file(url: &str) -> String {
    let name: String = url.trim_start_matches("https://").chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("90-tpm-{}.conf", name.trim_matches('-'))
}

pub fn sources(o: &Opts, words: &[String]) -> i32 {
    let (verb, url) = match words {
        [] => return look::sources(o),
        [v, u] if v == "add" || v == "remove" => (v.as_str(), u.trim_end_matches('/')),
        _ => return crate::usage("Use: tpm sources, tpm sources add URL, tpm sources remove URL"),
    };
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        warn("A source is an address that starts with https://");
        return 1;
    }
    let file = o.x.path("/etc/xbps.d").join(source_file(url));
    let known = o.x.repos().iter().any(|(_, r)| r == url);
    if verb == "remove" && !file.exists() {
        warn(if known { "That source came with the system. Only the ones added with tpm can be removed here." } else { "There is no such source." });
        return 1;
    }
    if verb == "add" && known {
        say("That source is there already.");
        return 0;
    }
    if verb == "add" {
        say(&format!("Whoever runs {url} can then change your system with the packages you take from it."));
    }
    match agreed(o, if verb == "add" { "Add it?" } else { "Remove it?" }) {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(c) => return c,
    }
    let _admin = match admin(&o.x) {
        Ok(a) => a,
        Err(c) => return c,
    };
    let sudo = |v: &[&str]| {
        let mut a = if o.x.needs_admin() { args(&["sudo"]) } else { Vec::new() };
        a.extend(args(v));
        a
    };
    let path = file.to_string_lossy().into_owned();
    if verb == "remove" {
        if !quiet(&sudo(&["rm", "-f", &path])).ok {
            warn("It could not be removed.");
            return 1;
        }
        say(&good("Removed."));
        return 0;
    }
    let tmp = history::folder().join("source");
    let _ = std::fs::create_dir_all(history::folder());
    if std::fs::write(&tmp, format!("# Added with tpm\nrepository={url}\n")).is_err() || !quiet(&sudo(&["install", "-D", "-m", "644", &tmp.to_string_lossy(), &path])).ok {
        warn("It could not be added.");
        return 1;
    }
    let _ = std::fs::remove_file(&tmp);
    // XBPS shows the key of a new source and asks about it: -y must not answer that
    let mut v = o.x.admin("install", &["-S"]);
    v.retain(|a| a != "-y");
    if shown(&v) != 0 || !o.x.repos().iter().any(|(n, r)| r == url && *n > 0) {
        quiet(&sudo(&["rm", "-f", &path]));
        warn("That address has no packages for this computer, or its key was refused, so it was not added.");
        return 1;
    }
    say(&good("Added."));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_source_has_its_own_file() {
        assert_eq!(source_file("https://example.org/void/current"), "90-tpm-example-org-void-current.conf");
        assert!(!source_file("https://../../etc/passwd").contains('/'));
    }
}
