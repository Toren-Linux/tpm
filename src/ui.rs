//! What the person sees: colours, sizes, questions and the progress line.

use std::io::{self, IsTerminal, Write};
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

/// Prints a line. A reader that has gone away (`| head`) ends the program quietly,
/// but never in the middle of a change.
pub fn say(text: &str) {
    if writeln!(io::stdout(), "{text}").is_err() && !crate::run::changing() {
        std::process::exit(0);
    }
}

pub fn warn(text: &str) {
    let _ = writeln!(io::stderr(), "{text}");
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
    let max = width().min(100);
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
    print!("{question} [Y/n] ");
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
            let _ = write!(io::stdout(), "\r\x1b[2K{}", cut(text, width().saturating_sub(1)));
            let _ = io::stdout().flush();
        }
    }
    /// Like show, and a line of its own where nothing can be written over: a program
    /// that runs tpm, like `toren update`, shows it.
    pub fn step(&self, text: &str) {
        if self.on { self.show(text) } else { say(text) }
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
