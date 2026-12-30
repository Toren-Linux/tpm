//! tpm: Toren's package manager. XBPS and Flatpak do the installing.

mod change;
mod fetch;
mod flatpak;
mod history;
mod look;
mod names;
mod plain;
mod run;
mod trial;
mod ui;
mod xbps;

use names::From;

const HELP: &str = "\
tpm, Toren's package manager

  tpm search WORDS       find an app or a package
  tpm install NAME...    install it, with what it needs
  tpm remove NAME...     remove it
  tpm update [NAME...]   update everything, or only these
  tpm list [WORDS]       what is installed
  tpm info NAME          about one package

  tpm history            what tpm changed
  tpm undo [NUMBER]      go back one change, or that one
  tpm clean              remove old downloads and packages nothing needs

  tpm files NAME         the files of a package
  tpm owner FILE         the package a file or command belongs to
  tpm needs NAME         what it needs
  tpm why NAME           what needs it

  tpm check [NAME...]    look for damaged packages
  tpm repair [NAME...]   set packages up again
  tpm reinstall NAME...  install the same version again
  tpm download NAME...   only download
  tpm hold [NAME...]     keep back from updates; alone, the ones that are
  tpm unhold NAME...     update them again
  tpm keep NAME...       never clean it away
  tpm default [PACKAGE]  which package answers to a command, like vi
  tpm sources            where packages come from; also: add URL, remove URL
  tpm xbps TOOL ...      run an XBPS tool as it is, like: tpm xbps query -l

Options
  -y, --yes              agree without being asked
  -n, --plan             show the plan and change nothing
  -a, --all              show everything
  --no-snapshot          update without Toren's snapshot
  --from SOURCE          only void, flathub or mise
  --repo URL             only this XBPS repository
  --root FOLDER          work on the system in that folder
";

#[derive(Default)]
pub struct Opts {
    pub yes: bool,
    pub plan: bool,
    pub all: bool,
    pub from: Option<From>,
    /// Whoever runs tpm took one already.
    pub no_snapshot: bool,
    pub x: xbps::Xbps,
}

impl Opts {
    pub fn wants(&self, from: From) -> bool {
        self.from.is_none_or(|f| f == from)
    }
}

pub fn usage(problem: &str) -> i32 {
    ui::warn(problem);
    ui::warn("See all commands with: tpm help");
    2
}

fn read(argv: Vec<String>) -> Result<(Opts, Vec<String>), String> {
    let mut o = Opts::default();
    let mut words = Vec::new();
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = |what: &str| inline.clone().or_else(|| it.next()).filter(|v| !v.is_empty()).ok_or(format!("{flag} needs {what}."));
        match flag.as_str() {
            "-y" | "--yes" => o.yes = true,
            "-n" | "--plan" | "--dry-run" => o.plan = true,
            "-a" | "--all" => o.all = true,
            "--no-snapshot" => o.no_snapshot = true,
            // -flatpak, -mise and -repo are what `toren pkg` calls them
            "-flatpak" | "--flatpak" => o.from = Some(From::Flathub),
            "-mise" | "--mise" => o.from = Some(From::Mise),
            "--from" => {
                o.from = Some(match value("void, flathub or mise")?.as_str() {
                    "void" | "xbps" | "toren" => From::Xbps,
                    "flathub" | "flatpak" => From::Flathub,
                    "mise" => From::Mise,
                    other => return Err(format!("{other} is not a source. Use void, flathub or mise.")),
                })
            }
            "-repo" | "--repo" => {
                let r = value("the address of a repository")?;
                o.x.only.push(r.trim_end_matches('/').to_string());
                o.from = Some(From::Xbps);
            }
            "--root" => {
                let r = value("a folder")?;
                let p = std::path::Path::new(&r).canonicalize().map_err(|e| format!("{r}: {e}"))?;
                o.x.root = if p.as_os_str() == "/" { String::new() } else { p.to_string_lossy().into_owned() };
            }
            "-h" | "--help" => words.insert(0, "help".into()),
            "-V" | "--version" => words.insert(0, "version".into()),
            "--" => {
                words.extend(it);
                break;
            }
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("{f} is not an option of tpm.")),
            _ => {
                words.push(a);
                // the rest belongs to the XBPS tool
                if words.len() == 1 && words[0] == "xbps" {
                    words.extend(it);
                    break;
                }
            }
        }
    }
    Ok((o, words))
}

/// An XBPS tool as it is. The ones that change the system run as administrator.
fn raw(o: &Opts, words: &[String]) -> i32 {
    let Some(tool) = words.first() else {
        return usage("Use: tpm xbps TOOL ..., like: tpm xbps query -l");
    };
    let tool = tool.trim_start_matches("xbps-");
    if run::have(&format!("xbps-{tool}")).is_none() || tool.contains('/') {
        return usage(&format!("XBPS has no tool called {tool}."));
    }
    let rest: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    let looks = rest.iter().any(|a| matches!(*a, "-h" | "--help" | "-V" | "--version" | "-n" | "--dry-run" | "-l" | "--list"));
    let changes = matches!(tool, "install" | "remove" | "pkgdb" | "reconfigure" | "alternatives") && !looks;
    run::shown(&if changes { o.x.admin(tool, &rest) } else { o.x.cmd(tool, &rest) })
}

fn main() {
    std::process::exit(go(std::env::args().skip(1).collect()));
}

fn go(argv: Vec<String>) -> i32 {
    let (o, words) = match read(argv) {
        Ok(r) => r,
        Err(e) => return usage(&e),
    };
    let verb = words.first().map(String::as_str).unwrap_or("help");
    let rest = if words.is_empty() { &[][..] } else { &words[1..] };
    if verb == "help" {
        print!("{HELP}");
        return 0;
    }
    if verb == "version" {
        println!("tpm {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if run::have("xbps-query").is_none() {
        ui::warn("tpm needs XBPS, Void Linux's package tools, and they are not on this computer.");
        return 1;
    }
    let several = |f: fn(&Opts, &[String]) -> i32| if rest.is_empty() { usage(&format!("tpm {verb} needs a name.")) } else { f(&o, rest) };
    let one = |f: fn(&Opts, &str) -> i32| if rest.len() == 1 { f(&o, &rest[0]) } else { usage(&format!("tpm {verb} needs one name.")) };
    let title = match verb {
        "install" | "add" => "Install",
        "remove" | "uninstall" => "Remove",
        "update" | "upgrade" => "Update",
        "reinstall" => "Install again",
        "undo" => "Undo",
        "clean" => "Clean",
        "check" => "Check",
        "repair" => "Repair",
        "download" => "Download",
        _ => "",
    };
    // wrong use is only explained
    let named = !rest.is_empty() || !matches!(verb, "install" | "add" | "remove" | "uninstall" | "reinstall" | "download");
    if !title.is_empty() && named {
        ui::heading(title);
    }
    match verb {
        "search" | "find" => several(look::search),
        "install" | "add" => several(change::install),
        "remove" | "uninstall" => several(change::remove),
        "update" | "upgrade" => change::update(&o, rest),
        "list" => look::list(&o, rest),
        "info" | "show" => one(look::info),
        "history" => change::past(&o),
        "undo" => {
            if rest.len() > 1 {
                return usage("tpm undo takes one number.");
            }
            change::undo(&o, rest.first())
        }
        "clean" => change::clean(&o),
        "files" => one(look::files),
        "owner" => one(look::owner),
        "needs" => one(look::needs),
        "why" => one(look::why),
        "check" => change::check(&o, rest),
        "repair" => change::repair(&o, rest),
        "reinstall" => several(change::reinstall),
        "download" => several(change::download),
        "hold" => change::hold(&o, rest),
        "unhold" => several(change::unhold),
        "keep" => several(change::keep),
        "default" => change::default(&o, rest),
        "sources" => change::sources(&o, rest),
        "xbps" => raw(&o, rest),
        other => usage(&format!("tpm has no command called {other}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(line: &str) -> Result<(Opts, Vec<String>), String> {
        read(line.split_whitespace().map(String::from).collect())
    }
    #[test]
    fn options_can_be_anywhere() {
        let (o, w) = r("install -y htop --from void").unwrap();
        assert!(o.yes && o.from == Some(From::Xbps));
        assert_eq!(w, ["install", "htop"]);
        let (o, w) = r("-flatpak install x").unwrap();
        assert_eq!((o.from, w.len()), (Some(From::Flathub), 2));
        assert_eq!(r("-repo https://r/ search a").unwrap().0.x.only, ["https://r"]);
        assert!(r("install --force x").is_err());
        assert!(r("install --from").is_err());
        assert!(r("search --from snap x").is_err());
    }
    #[test]
    fn the_rest_goes_to_xbps() {
        let (o, w) = r("xbps install -y htop").unwrap();
        assert!(!o.yes);
        assert_eq!(w, ["xbps", "install", "-y", "htop"]);
    }
}
