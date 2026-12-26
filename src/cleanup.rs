use crate::{GIB, scan::Scan};
use std::{
    ffi::{CStr, CString},
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

pub const CACHES: [(&str, &str); 5] = [
    ("npm", ".npm/_cacache"),
    ("pip", "Library/Caches/pip/http-v2"),
    ("brew", "Library/Caches/Homebrew/downloads"),
    ("go", "Library/Caches/go-build"),
    ("yarn", "Library/Caches/Yarn/v6"),
];
const VAULT: &str = ".xlimpia-quarantine";
const FLAGS: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY;
fn check(dir: File, private: bool, dev: u64) -> io::Result<File> {
    let m = dir.metadata()?;
    if m.uid() != unsafe { libc::getuid() }
        || m.mode() & (if private { 0o077 } else { 0o022 }) != 0
        || m.dev() != dev
    {
        return Err(io::Error::other(
            "unsafe directory permissions, owner or volume",
        ));
    }
    Ok(dir)
}
fn child(parent: &File, name: &CStr, private: bool) -> io::Result<File> {
    // All names are single components from the fixed cache table or vault.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), FLAGS | libc::O_RDONLY) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    check(
        unsafe { File::from_raw_fd(fd) },
        private,
        parent.metadata()?.dev(),
    )
}
fn optional(parent: &File, name: &CStr, private: bool) -> io::Result<Option<File>> {
    match child(parent, name, private) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}
fn exclusive(from: &File, name: &CStr, to: &File, target: &CStr) -> io::Result<()> {
    // RENAME_EXCL also protects a destination created after preview.
    if unsafe {
        libc::renameatx_np(
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            target.as_ptr(),
            libc::RENAME_EXCL,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub enum Outcome {
    Status(bool),
    Preview {
        bytes: u64,
        warnings: usize,
        saved: bool,
        path: &'static str,
    },
    Absent,
    Restored,
    Quarantined,
}
impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(true) | Self::Quarantined => f.write_str("quarantined"),
            Self::Status(false) => f.write_str("no saved copy"),
            Self::Absent => f.write_str("cache absent"),
            Self::Restored => f.write_str("restored"),
            Self::Preview {
                bytes,
                warnings,
                saved,
                path,
            } => write!(
                f,
                "would {} {path} ({:.2} GiB, {warnings} scan warnings)",
                if *saved { "restore" } else { "stage" },
                *bytes as f64 / GIB
            ),
        }
    }
}
pub fn handle(home: &Path, action: &str, key: &str, apply: bool) -> io::Result<Outcome> {
    let (_, rel) = CACHES
        .iter()
        .find(|(k, _)| *k == key)
        .ok_or_else(|| io::Error::other("unknown cache"))?;
    let root = File::options().read(true).custom_flags(FLAGS).open(home)?;
    let dev = root.metadata()?.dev();
    let root = check(root, false, dev)?;
    let vault_name = CString::new(VAULT).unwrap();
    let slot = CString::new(key).unwrap();
    let vault = optional(&root, &vault_name, true)?;
    let saved = match &vault {
        Some(v) => optional(v, &slot, false)?.is_some(),
        None => false,
    };
    match action {
        "status" => return Ok(Outcome::Status(saved)),
        "stage" if saved => return Err(io::Error::other("already quarantined")),
        "restore" if !saved => return Err(io::Error::other("nothing quarantined")),
        "stage" | "restore" => {}
        _ => return Err(io::Error::other("invalid action")),
    }
    let mut parts = rel.split('/');
    let name = CString::new(parts.next_back().unwrap()).unwrap();
    let mut parent = root.try_clone()?;
    for part in parts {
        parent = child(&parent, &CString::new(part).unwrap(), false)?;
    }
    let live = optional(&parent, &name, false)?;
    if saved && live.is_some() {
        return Err(io::Error::other(
            "original path occupied, both versions preserved",
        ));
    }
    if !saved && live.is_none() {
        return Ok(Outcome::Absent);
    }
    if !apply {
        let path = if saved {
            home.join(VAULT).join(key)
        } else {
            home.join(rel)
        };
        let scan = Scan::default();
        let size = scan.walk(&path, dev, &|_, _| {});
        return Ok(Outcome::Preview {
            bytes: size,
            warnings: scan.warnings(),
            saved,
            path: rel,
        });
    }
    let vault = match vault {
        Some(v) => v,
        None => {
            if unsafe { libc::mkdirat(root.as_raw_fd(), vault_name.as_ptr(), 0o700) } != 0 {
                return Err(io::Error::last_os_error());
            }
            child(&root, &vault_name, true)?
        }
    };
    if saved {
        exclusive(&vault, &slot, &parent, &name)?;
        Ok(Outcome::Restored)
    } else {
        exclusive(&parent, &name, &vault, &slot)?;
        Ok(Outcome::Quarantined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_collision() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["first", "second"] {
            std::fs::create_dir(tmp.path().join(name)).unwrap();
        }
        let dir = File::open(tmp.path()).unwrap();
        let err = exclusive(&dir, c"first", &dir, c"second").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(tmp.path().join("first").is_dir());
    }
}
