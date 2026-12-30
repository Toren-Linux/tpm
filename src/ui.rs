//! What the person sees: colours, sizes, questions and the progress line.

use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

fn colour() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

fn paint(code: &str, text: &str) -> String {
    if colour() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(t: &str) -> String {
    paint("1", t)
}
pub fn dim(t: &str) -> String {
    paint("2", t)
}
pub fn good(t: &str) -> String {
    paint("32", t)
}
pub fn accent(t: &str) -> String {
    paint("36", t)
}

pub fn bad(t: &str) -> String {
    paint("31", t)
}

// The commands that change something have a heading and a margin, like `toren update`,
// when a person looks on. Programs that read the output get the lines as they always were.
static HEADING: OnceLock<&str> = OnceLock::new();
/// A line of `busy` is on the screen, and the next text replaces it.
static WAITS: AtomicBool = AtomicBool::new(false);
/// Only the heading was shown so far.
static FIRST: AtomicBool = AtomicBool::new(false);

pub fn fancy() -> bool {
    HEADING.get().is_some()
}

pub fn heading(text: &'static str) {
    if io::stdout().is_terminal() {
        let _ = HEADING.set(text);
        say(&format!("\n{} {}", accent("◆"), bold(text)));
        FIRST.store(true, Relaxed);
    }
}

pub fn margin() -> &'static str {
    if fancy() { "  " } else { "" }
}

fn indented(text: &str) -> String {
    text.split('\n').map(|l| if l.is_empty() { String::new() } else { format!("{}{l}", margin()) }).collect::<Vec<_>>().join("\n")
}

/// Takes the line of `busy` away.
pub fn settle() {
    if WAITS.swap(false, Relaxed) {
        let _ = write!(io::stdout(), "\r\x1b[2K");
        let _ = io::stdout().flush();
    }
}

/// Prints a line. A reader that has gone away (`| head`) ends the program quietly,
/// but never in the middle of a change.
pub fn say(text: &str) {
    settle();
    if FIRST.swap(false, Relaxed) && !text.is_empty() && !text.starts_with('\n') {
        say("");
    }
    if writeln!(io::stdout(), "{}", indented(text)).is_err() && !crate::run::changing() {
        std::process::exit(0);
    }
}

pub fn warn(text: &str) {
    // the first thing after the heading is why it does not go on
    if FIRST.load(Relaxed) {
        return fail(text);
    }
    settle();
    let text = if io::stderr().is_terminal() { indented(text) } else { text.to_string() };
    let _ = writeln!(io::stderr(), "{text}");
}

/// What went wrong, before the details.
pub fn fail(text: &str) {
    FIRST.store(false, Relaxed);
    if fancy() && io::stderr().is_terminal() { warn(&format!("\n{} {text}", bad("✗"))) } else { warn(text) }
}

/// Something that takes a moment.
pub fn busy(text: &str) {
    if fancy() {
        let _ = write!(io::stdout(), "\r\x1b[2K{}{}", margin(), dim(text));
        let _ = io::stdout().flush();
        WAITS.store(true, Relaxed);
    } else {
        say(&dim(text));
    }
}

/// An empty line between two parts.
pub fn gap() {
    if fancy() {
        say("");
    }
}

/// The name of a part. The heading says it already when there is only that.
pub fn part(text: &str) {
    gap();
    if HEADING.get() != Some(&text) {
        say(&bold(text));
    }
}

/// The last line. `lines` is what a program gets to read.
pub fn done(lines: &str, text: &str) {
    if fancy() { say(&format!("\n{} {text}", good("✓"))) } else { say(lines) }
}

/// Columns, each as wide as its widest text.
pub fn table(mark: &str, rows: &[[String; 3]]) {
    let wide = |c: usize| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0).min(40);
    let (a, b) = (wide(0), wide(1));
    for [name, version, more] in rows {
        let line = format!("{name:<a$}  {}  {}", dim(&format!("{version:<b$}")), dim(more));
        say(&format!("{mark} {}", if more.is_empty() { format!("{name:<a$}  {}", dim(version)) } else { line }));
    }
}

pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes < 1000 {
        format!("{bytes} B")
    } else if b < 1e6 {
        format!("{:.0} kB", b / 1e3)
    } else if b < 1e9 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.1} GB", b / 1e9)
    }
}

pub fn width() -> usize {
    let mut w: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut w) } == 0;
    if ok && w.ws_col > 20 {
        w.ws_col as usize
    } else {
        100
    }
}

pub fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
    s = s.trim_end().to_string();
    s.push('…');
    s
}

/// The words in lines, indented.
pub fn wrap(words: &[String], indent: usize) -> String {
    let max = width().min(100).saturating_sub(margin().len());
    let mut out = String::new();
    let mut line = " ".repeat(indent);
    for w in words {
        if line.trim().is_empty() {
            line.push_str(w);
        } else if line.chars().count() + 2 + w.chars().count() > max {
            out.push_str(line.trim_end());
            out.push('\n');
            line = " ".repeat(indent) + w;
        } else {
            line.push_str("  ");
            line.push_str(w);
        }
    }
    out.push_str(&line);
    out
}

pub enum Answer {
    Yes,
    No,
    /// There is nobody to ask.
    Nobody,
}

/// Asks before anything changes. Enter means yes.
pub fn ask(question: &str, yes: bool) -> Answer {
    if yes {
        return Answer::Yes;
    }
    if !io::stdin().is_terminal() {
        return Answer::Nobody;
    }
    settle();
    if fancy() {
        print!("\n{}{} {} ", margin(), bold(question), dim("[Y/n]"));
    } else {
        print!("{question} [Y/n] ");
    }
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().read_line(&mut line) {
        Ok(n) if n > 0 => match line.trim().to_ascii_lowercase().as_str() {
            "" | "y" | "yes" => Answer::Yes,
            _ => Answer::No,
        },
        _ => {
            println!();
            Answer::No
        }
    }
}

/// One line that is written over; only in a terminal.
pub struct Progress {
    on: bool,
}

impl Progress {
    pub fn new() -> Self {
        Self { on: io::stdout().is_terminal() }
    }
    pub fn show(&self, text: &str) {
        if self.on {
            WAITS.store(false, Relaxed);
            let mut line = cut(text, width().saturating_sub(1 + margin().len()));
            // coloured after the cut, which counts letters
            for (part, colour) in [('━', accent as fn(&str) -> String), ('─', dim)] {
                let b: String = line.chars().filter(|c| *c == part).collect();
                if !b.is_empty() {
                    line = line.replace(&b, &colour(&b));
                }
            }
            let _ = write!(io::stdout(), "\r\x1b[2K{}{line}", margin());
            let _ = io::stdout().flush();
        }
    }
    /// Like show, and a line of its own where nothing can be written over: a program
    /// that runs tpm, like `toren update`, shows it.
    pub fn step(&self, text: &str) {
        if self.on { self.show(text) } else { say(text) }
    }
    /// The package it is at.
    pub fn count(&self, n: usize, all: usize, name: &str) {
        let text = format!("{n} of {all}  {name}");
        if self.on { self.show(&format!("{}  {text}", bar(n as u64, all as u64))) } else { say(&text) }
    }
    pub fn clear(&self) {
        if self.on {
            let _ = write!(io::stdout(), "\r\x1b[2K");
            let _ = io::stdout().flush();
        }
    }
}

pub fn bar(done: u64, all: u64) -> String {
    let n = (done.min(all) * 20).checked_div(all).unwrap_or(0) as usize;
    format!("{}{}", "━".repeat(n), "─".repeat(20 - n))
}

pub fn time_left(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds} s left"),
        _ => format!("{} min {} s left", seconds / 60, seconds % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_and_cuts() {
        assert_eq!(size(999), "999 B");
        assert_eq!(size(182_296), "182 kB");
        assert_eq!(size(99_123_861), "99.1 MB");
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(bar(5, 10).matches('━').count(), 10);
        assert_eq!(bar(9, 0).matches('━').count(), 0);
    }
}
