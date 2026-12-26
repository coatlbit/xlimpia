macro_rules! line { ($out:expr, $($args:tt)*) => {{ use std::fmt::Write as _; writeln!($out,$($args)*).unwrap() }}; }
pub mod cleanup;
pub mod health;
mod scan;
use cleanup::CACHES;
use std::{
    env, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::Ordering::Relaxed},
    time::Instant,
};
pub const GIB: f64 = 1073741824.;
const DATA: &str = "/System/Volumes/Data";

/// Measure one browser folder with the same allocation and link rules as the audit.
pub fn folder_size(
    path: &Path,
    device: u64,
    local: bool,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Option<(u64, bool)> {
    let mut scan = scan::Scan::default();
    scan.local = local;
    scan.cancelled = Some(cancelled.clone());
    let bytes = scan.walk(path, device, &|_, _| {});
    if cancelled.load(Relaxed) || scan.dirs.load(Relaxed) == 0 {
        return None;
    }
    Some((bytes, scan.warnings() != 0))
}

pub struct FolderGroup {
    pub directory: PathBuf,
    pub name: &'static str,
    pub entries: Vec<(u64, PathBuf)>,
}
pub struct DiskReport {
    pub groups: Vec<FolderGroup>,
    pub directories: usize,
    pub seconds: f64,
    pub denied: usize,
    pub warnings: usize,
}
pub fn disk_report(home: &Path, local: bool) -> io::Result<DiskReport> {
    let start = Instant::now();
    let root = Path::new(DATA);
    let home = root.join(home.strip_prefix("/").map_err(io::Error::other)?);
    let parents = [
        root.to_owned(),
        home.clone(),
        home.join("Library"),
        home.join("Library/Application Support"),
        home.join("Library/Caches"),
        home.join("Dev"),
    ];
    let labels = [
        "Data volume",
        "Home",
        "Library",
        "Application Support",
        "Caches",
        "Projects",
        "Builds and dependencies (review only)",
        "Eligible caches",
    ];
    let eligible = CACHES.map(|(key, rel)| (key, home.join(rel)));
    let groups = labels.map(|_| Mutex::new(Vec::<(u64, PathBuf)>::new()));
    let add = |idx: usize, path: &Path, size: u64| {
        let mut rows = groups[idx].lock().unwrap();
        rows.push((size, path.to_owned()));
        rows.sort_unstable_by(|a, b| b.cmp(a));
        rows.truncate(12);
    };
    let mut scan = scan::Scan::default();
    scan.local = local;
    scan.walk(root, root.metadata()?.dev(), &|path, size| {
        let Some(name) = path.file_name() else { return };
        if let Some(i) = parents
            .iter()
            .position(|parent| Some(parent.as_os_str()) == path.parent().map(Path::as_os_str))
        {
            add(i, Path::new(name), size);
        }
        if matches!(
            name.to_str(),
            Some("node_modules" | ".venv" | "target" | "DerivedData" | ".next" | ".build")
        ) && let Ok(rel) = path.strip_prefix(&home)
        {
            add(6, rel, size)
        }
        if let Some((key, _)) = eligible
            .iter()
            .find(|(_, p)| p.as_os_str() == path.as_os_str())
        {
            add(7, Path::new(key), size)
        }
    });
    if scan.dirs.load(Relaxed) == 0 {
        return Err(io::Error::other("cannot scan Data volume"));
    }
    Ok(DiskReport {
        groups: labels
            .into_iter()
            .zip(groups)
            .enumerate()
            .map(|(index, (name, rows))| FolderGroup {
                directory: parents.get(index).unwrap_or(&home).clone(),
                name,
                entries: rows.into_inner().unwrap(),
            })
            .collect(),
        directories: scan.dirs.load(Relaxed),
        seconds: start.elapsed().as_secs_f64(),
        denied: scan.denied.load(Relaxed),
        warnings: scan.errors.load(Relaxed),
    })
}

pub fn inventory(home: &Path, local: bool, report: &mut String) -> io::Result<()> {
    let disk = disk_report(home, local)?;
    if local {
        line!(
            report,
            "Skipping Library/Mobile Documents and Library/CloudStorage"
        )
    }
    line!(
        report,
        "Scanning Data volume with {} workers",
        rayon::current_num_threads()
    );
    for group in disk.groups {
        line!(report, "\n{} (GiB)", group.name);
        for (size, path) in group.entries {
            line!(report, "{:8.2}  {path:?}", size as f64 / GIB)
        }
    }
    line!(
        report,
        "{} directories in {:.2}s. Nested estimates overlap.",
        disk.directories,
        disk.seconds
    );
    if disk.denied + disk.warnings > 0 {
        line!(
            report,
            "Partial scan, {} permission errors, {} other warnings",
            disk.denied,
            disk.warnings
        )
    }
    Ok(())
}

pub fn initialize() -> io::Result<PathBuf> {
    if unsafe { libc::getuid() == 0 || libc::getuid() != libc::geteuid() } {
        return Err(io::Error::other("run as a regular user"));
    }
    let home = env::home_dir().ok_or_else(|| io::Error::other("missing home"))?;
    let workers = std::thread::available_parallelism()?.get().min(8);
    if env::var_os("RAYON_NUM_THREADS").is_none() {
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build_global()
            .map_err(io::Error::other)?
    }
    Ok(home)
}
