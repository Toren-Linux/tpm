//! A copy of XBPS's list of installed packages, to try holds on. XBPS plans there as it
//! would on the system, which is not touched, and no password is needed.

use crate::run::quiet;
use crate::xbps::Xbps;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Trial {
    pub x: Xbps,
    dir: PathBuf,
}

impl Trial {
    /// Makes the copy and fetches the newest lists of packages into it.
    pub fn new(x: &Xbps) -> Result<Trial, String> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("tpm-plan-{}-{nanos}", std::process::id()));
        // fails if something is there already
        std::fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| e.to_string())?;
        let t = Trial { x: Xbps { root: dir.to_string_lossy().into_owned(), only: x.only.clone() }, dir };
        t.fill(&x.path("/")).map_err(|e| e.to_string())?;
        let d = quiet(&t.x.cmd("install", &["-S"]));
        if d.ok { Ok(t) } else { Err(d.all()) }
    }

    fn fill(&self, from: &Path) -> std::io::Result<()> {
        let from = from.canonicalize()?;
        // the settings are only read
        for d in ["etc", "usr"] {
            symlink(from.join(d), self.dir.join(d))?;
        }
        let (old, new) = (from.join("var/db/xbps"), self.dir.join("var/db/xbps"));
        std::fs::create_dir_all(&new)?;
        symlink(old.join("keys"), new.join("keys"))?;
        let list = std::fs::read_dir(&old)?
            .flatten()
            .find(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("pkgdb-") && n.ends_with(".plist")))
            .ok_or_else(|| std::io::Error::other("XBPS's list of installed packages was not found"))?;
        std::fs::copy(list.path(), new.join(list.file_name()))?;
        Ok(())
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        // links are removed, not what they lead to
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
