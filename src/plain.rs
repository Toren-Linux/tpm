//! XBPS's errors in plain words.

/// What went wrong and what to do, from what XBPS printed.
pub fn why(text: &str) -> Option<String> {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    let s = if has(&["import pubkey", "import this public key"]) {
        "The key of a package source is not known yet, and only a person can accept it. Do that with: tpm xbps install -S"
    } else if has(&["No address record", "Could not resolve", "Transient resolver", "Network is unreachable", "No route to host", "Temporary failure in name"]) {
        "The package servers could not be reached. Check the internet connection and try again."
    } else if has(&["Connection refused", "Connection timed out", "Connection reset", "Operation timed out", "Service Unavailable", "Bad Gateway"]) {
        "The package server did not answer. Try again in a few minutes, or use another one: toren mirror fastest"
    } else if has(&["No space left", "Not enough free space", "not enough free space", "nsufficient disk space"]) {
        "There is not enough free space on the disk. Free some with: tpm clean"
    } else if has(&["signature is not valid", "failed to verify"]) {
        "A downloaded package was damaged or not signed by its maker, so it was thrown away. Try again."
    } else if has(&["Resource temporarily unavailable", "pkgdb is locked", "failed to lock"]) {
        "Another install or update is running. Wait until it is done and try again."
    } else if has(&["must be updated"]) {
        "The package tools themselves must be updated first: tpm update"
    } else if has(&["unresolvable shlib", "unresolved dependencies", "unresolved shlibs", "unresolvable dependency"]) {
        "A package needs a newer version of something that is installed. Bring everything up to date first: tpm update"
    } else if has(&["conflicts with", "conflicting packages", "file conflict"]) {
        "Two packages contain the same files, so they cannot be installed together."
    } else if has(&["Permission denied", "Operation not permitted"]) {
        "The system did not allow it."
    } else {
        return None;
    };
    Some(s.to_string())
}

/// XBPS's own last words, for the cases above and for unknown ones.
pub fn details(text: &str) -> Vec<String> {
    let errors: Vec<&str> = text.lines().filter(|l| l.contains("ERROR") || l.contains("unresolvable") || l.contains("breaks installed")).collect();
    let from: Vec<&str> = if errors.is_empty() {
        text.lines().filter(|l| !l.trim().is_empty()).collect()
    } else {
        errors
    };
    let skip = if from.len() > 6 { from.len() - 6 } else { 0 };
    from[skip..].iter().map(|l| l.trim_start_matches("ERROR: ").trim().to_string()).collect()
}

pub fn explain(doing: &str, text: &str) {
    crate::ui::fail(&why(text).unwrap_or_else(|| format!("{doing} did not work. This is what XBPS said:")));
    for l in details(text) {
        crate::ui::warn(&format!("  {l}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_errors_are_plain() {
        assert!(why("ERROR: [reposync] failed to fetch file `https://x': No address record").unwrap().contains("internet"));
        assert!(why("ERROR: tree-2.3.2_1: the RSA signature is not valid!").unwrap().contains("damaged"));
        assert!(why("x-1_1: broken, unresolvable shlib `libfoo.so.3'").unwrap().contains("tpm update"));
        assert!(why("something new").is_none());
        assert_eq!(details("a\nERROR: b\nc"), ["b"]);
        assert_eq!(details("one\n\ntwo"), ["one", "two"]);
    }
}
