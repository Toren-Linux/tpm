//! Which source a name means.

use crate::flatpak;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Xbps,
    Flathub,
    Mise,
}

/// Short names that mean an app of another source. They were `toren pkg`'s.
const SHORT: [(&str, From, &str); 19] = [
    ("obsidian", From::Flathub, "md.obsidian.Obsidian"),
    ("spotify", From::Flathub, "com.spotify.Client"),
    ("discord", From::Flathub, "com.discordapp.Discord"),
    ("cursor", From::Flathub, "com.cursor.Cursor"),
    ("zed", From::Flathub, "dev.zed.Zed"),
    ("bitwarden", From::Flathub, "com.bitwarden.desktop"),
    ("steam", From::Flathub, "com.valvesoftware.Steam"),
    ("vscode", From::Flathub, "com.visualstudio.code"),
    ("libreoffice", From::Flathub, "org.libreoffice.LibreOffice"),
    ("kdenlive", From::Flathub, "org.kde.kdenlive"),
    ("obs", From::Flathub, "com.obsproject.Studio"),
    ("lazygit", From::Mise, "lazygit"),
    ("lazydocker", From::Mise, "lazydocker"),
    ("uv", From::Mise, "uv"),
    ("bun", From::Mise, "bun"),
    ("node", From::Mise, "node"),
    ("python", From::Mise, "python"),
    ("rust", From::Mise, "rust"),
    ("go", From::Mise, "go"),
];

/// The other source a short name stands for, when that source is here.
pub fn short(name: &str) -> Option<(From, &'static str)> {
    let (_, from, id) = SHORT.iter().find(|s| s.0 == name)?;
    let ready = match from {
        From::Flathub => flatpak::here(),
        From::Mise => crate::run::have("mise").is_some(),
        From::Xbps => true,
    };
    ready.then_some((*from, *id))
}

pub fn short_names() -> impl Iterator<Item = &'static str> {
    SHORT.iter().map(|s| s.0).filter(|n| short(n).is_some())
}

/// Parts the computer needs to start, to sign in, or to install anything again.
pub fn vital(name: &str) -> bool {
    const PARTS: [&str; 34] = [
        "base-system", "base-files", "base-minimal", "glibc", "bash", "dash", "coreutils", "util-linux", "shadow", "pam", "sudo", "xbps",
        "runit", "runit-void", "eudev", "elogind", "dbus", "seatd", "turnstile", "dracut", "grub", "cryptsetup", "btrfs-progs", "kmod",
        "NetworkManager", "greetd", "mesa", "hyprland", "quickshell", "toren", "ca-certificates", "void-repo-nonfree", "e2fsprogs", "curl",
    ];
    PARTS.contains(&name) || (name.starts_with("grub-") && !name.contains("theme")) || kernel(name)
}

/// linux, linux6.18: the kernel. Not linux-headers or linux-firmware's documents.
fn kernel(name: &str) -> bool {
    name == "linux" || name == "linux-lts" || name == "linux-mainline" || name == "linux-base" || name.strip_prefix("linux").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// How many letters differ, for names that were typed almost right.
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (row[j + 1] + 1).min(row[j] + 1).min(last + usize::from(ca != *cb));
            last = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vital_parts() {
        for n in ["glibc", "linux", "linux6.18", "grub-x86_64-efi", "toren", "hyprland"] {
            assert!(vital(n), "{n}");
        }
        for n in ["linux-tools", "linux6.18-headers", "htop", "grub-btrfs-theme", "brave-browser"] {
            assert!(!vital(n), "{n}");
        }
    }
    #[test]
    fn almost_right() {
        assert_eq!(distance("firefox", "firefox"), 0);
        assert_eq!(distance("firefix", "firefox"), 1);
        assert_eq!(distance("gmip", "gimp"), 2);
    }
}
