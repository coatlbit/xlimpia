//! Batched Darwin directory metadata. No file contents are read.
use libc::*;
use rayon::prelude::*;
use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::OsStr,
    fs::File,
    io,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

const ERROR: u32 = 0x20000000; // ATTR_CMN_ERROR in sys/attr.h
const COMMON: u32 =
    ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_OBJTYPE | ATTR_CMN_FILEID | ERROR;
const FILE: u32 = ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE;
const DIR: u32 = ATTR_DIR_MOUNTSTATUS | ATTR_DIR_ALLOCSIZE;
thread_local! { static BUFFER:RefCell<Vec<u64>>=RefCell::new(vec![0;8192]); }

#[derive(Default)]
pub struct Scan {
    pub local: bool,
    pub(crate) cancelled: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    links: Mutex<HashSet<u64>>,
    pub errors: AtomicUsize,
    pub denied: AtomicUsize,
    pub dirs: AtomicUsize,
}
fn word(b: &[u8], i: usize) -> u32 {
    u32::from_ne_bytes(b[i..i + 4].try_into().unwrap())
}
fn wide(b: &[u8], i: usize) -> u64 {
    u64::from_ne_bytes(b[i..i + 8].try_into().unwrap())
}

impl Scan {
    fn warn(&self, e: io::Error) {
        if e.kind() == io::ErrorKind::PermissionDenied {
            self.denied.fetch_add(1, Relaxed);
        } else {
            self.errors.fetch_add(1, Relaxed);
        }
    }
    pub fn warnings(&self) -> usize {
        self.denied.load(Relaxed) + self.errors.load(Relaxed)
    }

    // Header: length, five returned attribute masks, then optional error.
    // Remaining attributes are packed in bit order on four-byte boundaries.
    fn record(&self, r: &[u8], path: &Path, children: &mut Vec<PathBuf>) -> io::Result<u64> {
        let invalid = io::ErrorKind::InvalidData;
        if r.len() < 24 {
            return Err(invalid.into());
        }
        let mask = word(r, 4);
        let mut i = 24;
        if mask & ERROR != 0 {
            if r.len() < 28 {
                return Err(invalid.into());
            }
            let code = word(r, i);
            if code != 0 {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            i += 4;
        }
        if mask & !ERROR != COMMON & !ERROR || r.len() < i + 24 {
            return Err(invalid.into());
        }
        let kind = word(r, i + 8);
        let attrs = i + 20;
        if kind == 2 {
            // VDIR
            let flags = word(r, 12);
            if flags & ATTR_DIR_MOUNTSTATUS == 0 {
                return Err(invalid.into());
            }
            if word(r, attrs) & 1 != 0 {
                return Ok(0);
            }
            let start = i + word(r, i) as usize;
            let end = start + word(r, i + 4) as usize;
            let name = r
                .get(start..end)
                .and_then(|s| s.strip_suffix(&[0]))
                .ok_or(invalid)?;
            if name.is_empty()
                || name == b"."
                || name == b".."
                || name.contains(&b'/')
                || name.contains(&0)
            {
                return Err(invalid.into());
            }
            children.push(path.join(OsStr::from_bytes(name)));
            if flags & ATTR_DIR_ALLOCSIZE == 0 {
                return Ok(0);
            }
        } else {
            if word(r, 16) & FILE != FILE {
                return Err(invalid.into());
            }
            if word(r, attrs) > 1 && !self.links.lock().unwrap().insert(wide(r, i + 12)) {
                return Ok(0);
            }
        }
        if r.len() < attrs + 12 {
            return Err(invalid.into());
        }
        Ok(wide(r, attrs + 4))
    }

    fn list(&self, path: &Path, dev: u64, children: &mut Vec<PathBuf>) -> io::Result<u64> {
        let dir = File::options()
            .read(true)
            .custom_flags(O_DIRECTORY | O_NOFOLLOW_ANY)
            .open(path)?;
        if dir.metadata()?.dev() != dev {
            return Ok(0);
        }
        self.dirs.fetch_add(1, Relaxed);
        let mut attrs = attrlist {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: COMMON,
            volattr: 0,
            dirattr: DIR,
            fileattr: FILE,
            forkattr: 0,
        };
        let mut total = 0;
        BUFFER.with_borrow_mut(|buf| {
            loop {
                // The kernel writes at most the supplied length into an aligned buffer.
                let n = unsafe {
                    getattrlistbulk(
                        dir.as_raw_fd(),
                        (&raw mut attrs).cast(),
                        buf.as_mut_ptr().cast(),
                        buf.len() * 8,
                        0,
                    )
                };
                if n < 0 {
                    return Err(io::Error::last_os_error());
                }
                if n == 0 {
                    return Ok(total);
                }
                // All bit patterns of the initialized backing storage are valid bytes.
                let mut bytes =
                    unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len() * 8) };
                for _ in 0..n {
                    if bytes.len() < 4 {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let length = word(bytes, 0) as usize;
                    if length < 24 || length > bytes.len() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let (record, rest) = bytes.split_at(length);
                    bytes = rest;
                    match self.record(record, path, children) {
                        Ok(size) => total += size,
                        Err(e) => self.warn(e),
                    }
                }
            }
        })
    }
    pub fn walk(&self, path: &Path, dev: u64, visit: &(impl Fn(&Path, u64) + Sync)) -> u64 {
        if self
            .cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(Relaxed))
        {
            return 0;
        }
        if self.local
            && (path.ends_with("Library/Mobile Documents")
                || path.ends_with("Library/CloudStorage"))
        {
            return 0;
        }
        let mut children = Vec::new();
        let local = self.list(path, dev, &mut children).unwrap_or_else(|e| {
            self.warn(e);
            0
        });
        let size = local
            + children
                .par_iter()
                .map(|child| self.walk(child, dev, visit))
                .sum::<u64>();
        visit(path, size);
        size
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    #[test]
    fn links_and_allocated_size() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let file = root.join("sample");
        fs::write(&file, vec![7; 8192]).unwrap();
        fs::hard_link(&file, root.join("duplicate")).unwrap();
        symlink(&root, root.join("loop")).unwrap();
        let scan = Scan::default();
        let bytes = scan.walk(&root, root.metadata().unwrap().dev(), &|_, _| {});
        assert_eq!(
            bytes,
            (file.metadata().unwrap().blocks()
                + root.join("loop").symlink_metadata().unwrap().blocks())
                * 512
        );
        assert_eq!(scan.warnings(), 0);
        assert_eq!(scan.dirs.load(Relaxed), 1);
    }
    #[test]
    fn invalid_records() {
        let scan = Scan::default();
        for len in 0..80 {
            assert!(
                scan.record(&vec![0; len], Path::new("/"), &mut vec![])
                    .is_err()
            )
        }
    }
}
