//! Running other programs.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

static CHANGING: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop(_: libc::c_int) {
    STOPPED.store(true, Ordering::Relaxed);
}

/// From here on the system is being changed. Ctrl-C still stops the program that is
/// running, but tpm itself stays to tidy up and to write down what was done.
pub fn begin() {
    if !CHANGING.swap(true, Ordering::Relaxed) {
        let f = on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
        unsafe {
            for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                libc::signal(s, f);
            }
        }
    }
}

pub fn changing() -> bool {
    CHANGING.load(Ordering::Relaxed)
}

pub fn stopped() -> bool {
    STOPPED.load(Ordering::Relaxed)
}

pub struct Done {
    pub ok: bool,
    pub code: i32,
    /// What it printed: first the normal output, then the errors.
    pub out: String,
    pub err: String,
}

impl Done {
    pub fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

pub fn have(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

fn command(argv: &[String]) -> Command {
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]).env("LC_ALL", "C");
    c
}

fn missing(argv: &[String], e: std::io::Error) -> Done {
    Done { ok: false, code: 127, out: String::new(), err: format!("{}: {e}", argv[0]) }
}

/// Runs it and keeps what it prints.
pub fn quiet(argv: &[String]) -> Done {
    match command(argv).stdin(Stdio::null()).output() {
        Ok(o) => Done {
            ok: o.status.success(),
            code: o.status.code().unwrap_or(1),
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => missing(argv, e),
    }
}

/// Like quiet, but gives up after a while.
pub fn within(argv: &[String], limit: Duration) -> Option<Done> {
    let mut child = command(argv).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = pipe.read_to_end(&mut s);
        let _ = tx.send(String::from_utf8_lossy(&s).into_owned());
    });
    let got = rx.recv_timeout(limit);
    if got.is_err() {
        let _ = child.kill();
    }
    let code = child.wait().ok()?.code().unwrap_or(1);
    Some(Done { ok: code == 0, code, out: got.ok()?, err: String::new() })
}

/// Runs it with the terminal, so it can show and ask what it likes.
pub fn shown(argv: &[String]) -> i32 {
    crate::ui::settle();
    match Command::new(&argv[0]).args(&argv[1..]).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            crate::ui::warn(&format!("{}: {e}", argv[0]));
            127
        }
    }
}

/// Runs it, passes each line on while it works, and keeps them all. It cannot ask
/// anything: nobody would see the question.
pub fn lines(argv: &[String], mut each: impl FnMut(&str)) -> Done {
    let mut child = match command(argv).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return missing(argv, e),
    };
    let mut errs = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = errs.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    let mut out = String::new();
    let mut pipe = BufReader::new(child.stdout.take().unwrap());
    let mut raw = Vec::new();
    while pipe.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
        let line = String::from_utf8_lossy(&raw).trim_end().to_string();
        each(&line);
        out.push_str(&line);
        out.push('\n');
        raw.clear();
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    Done { ok: code == 0, code, out, err: reader.join().unwrap_or_default() }
}

pub fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// The password is asked for once, and stays valid until this is dropped.
pub struct Admin(Option<Arc<AtomicBool>>);

impl Admin {
    pub fn ask() -> Result<Admin, String> {
        if unsafe { libc::geteuid() } == 0 {
            return Ok(Admin(None));
        }
        if have("sudo").is_none() {
            return Err("This needs administrator rights, and sudo is not installed.".into());
        }
        if shown(&args(&["sudo", "-v", "-p", &format!("{}Your password: ", crate::ui::margin())])) != 0 {
            return Err("The password was not accepted, so nothing was changed.".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let seen = stop.clone();
        std::thread::spawn(move || {
            let mut n = 0u32;
            while !seen.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                n += 1;
                if n.is_multiple_of(60) {
                    quiet(&args(&["sudo", "-n", "-v"]));
                }
            }
        });
        Ok(Admin(Some(stop)))
    }
}

impl Drop for Admin {
    fn drop(&mut self) {
        if let Some(stop) = &self.0 {
            stop.store(true, Ordering::Relaxed);
        }
    }
}
