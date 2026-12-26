use super::{Dashboard, ResultRow, results};
use objc2_foundation::{NSFileManager, NSURL};
use rayon::prelude::*;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
};

const PAGE: usize = 100;
pub(super) fn display_path(path: &Path) -> PathBuf {
    match path.strip_prefix("/System/Volumes/Data/Users") {
        Ok(rel) => Path::new("/Users").join(rel),
        Err(_) => path.to_owned(),
    }
}
pub(super) fn identity(m: &fs::Metadata) -> String {
    format!("{}:{}:{}:{}", m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

pub(super) fn allowed(home: &Path, path: &Path, m: &fs::Metadata) -> bool {
    let Ok(rel) = path.strip_prefix(home) else {
        return false;
    };
    if rel.as_os_str().is_empty()
        || !rel.components().all(|c| matches!(c, Component::Normal(_)))
        || rel.starts_with(".Trash")
        || rel.starts_with(".xlimpia-quarantine")
        || [
            "Library",
            "Applications",
            "Desktop",
            "Documents",
            "Downloads",
            "Movies",
            "Music",
            "Pictures",
            "Public",
        ]
        .iter()
        .any(|p| rel == Path::new(p))
    {
        return false;
    }
    (m.is_file() || m.is_dir())
        && m.uid() == unsafe { libc::getuid() }
        && home.metadata().is_ok_and(|h| h.dev() == m.dev())
        && path.canonicalize().is_ok_and(|p| p == path)
        && !path.to_string_lossy().chars().any(char::is_control)
}

pub(super) fn bind(row: &mut ResultRow, path: &Path, home: &Path) {
    let Some(text) = path.to_str() else { return };
    row.path = text.into();
    if let Ok(m) = path.symlink_metadata() {
        row.identity = identity(&m).into();
        row.trashable = allowed(home, path, &m);
        row.openable = m.is_file() || m.is_dir();
    }
}

pub(super) fn validate(path: &Path, expected: &str) -> io::Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    if identity(&meta) != expected {
        return Err(io::Error::other("Item changed. Refresh and try again."));
    }
    Ok(meta)
}

pub(crate) fn trash(home: &Path, path: &Path, expected: &str) -> io::Result<Option<PathBuf>> {
    let url = NSURL::from_file_path(path).ok_or_else(|| io::Error::other("Invalid path"))?;
    if !allowed(home, path, &validate(path, expected)?) {
        return Err(io::Error::other("This location is protected"));
    }
    let mut result = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut result))
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(result.and_then(|u| u.to_file_path()))
}

#[derive(Clone, Copy, Default)]
struct Order {
    sort: i32,
    group: i32,
    descending: bool,
    cloud: bool,
}

fn kind(path: &Path, m: &fs::Metadata) -> String {
    if m.is_dir() {
        "Folders".into()
    } else if m.is_symlink() {
        "Links".into()
    } else {
        path.extension()
            .and_then(|s| s.to_str())
            .map(|ext| format!("{} files", ext.to_uppercase()))
            .unwrap_or_else(|| "Other files".into())
    }
}
pub(super) fn bucket(size: Option<u64>) -> &'static str {
    match size {
        Some(1073741824..) => "1 GiB and larger",
        Some(104857600..) => "100 MiB to 1 GiB",
        Some(1048576..) => "1 to 100 MiB",
        Some(_) => "Under 1 MiB",
        None => "Unavailable",
    }
}
fn bucket_rank(size: Option<u64>) -> usize {
    [Some(1 << 30), Some(100 << 20), Some(1 << 20), Some(0), None]
        .iter()
        .position(|&min| size >= min)
        .unwrap()
}
type Sizes = std::collections::HashMap<PathBuf, Option<(u64, bool)>>;
struct Listing {
    order: Order,
    sizes: Sizes,
    entries: Vec<(PathBuf, fs::Metadata)>,
    total: usize,
    offset: usize,
    skipped: usize,
}
fn list(dir: &Path, offset: usize, order: Order, cancel: Arc<AtomicBool>) -> io::Result<Listing> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Not a directory"));
    }
    let mut entries = Vec::new();
    let mut skipped = 0;
    for entry in fs::read_dir(dir)? {
        match entry.and_then(|e| Ok((e.path(), e.metadata()?))) {
            Ok(pair) => entries.push(pair),
            Err(_) => skipped += 1,
        }
    }
    let dev = dir.metadata()?.dev();
    let sizes: Sizes = if order.sort == 1 || order.group == 2 {
        entries
            .par_iter()
            .filter(|(_, m)| m.is_dir() && m.dev() == dev)
            .map(|(path, _)| {
                let bytes = xlimpia::folder_size(path, dev, !order.cloud, cancel.clone());
                (path.clone(), bytes)
            })
            .collect()
    } else {
        Sizes::new()
    };
    let bytes = |path: &Path, m: &fs::Metadata| {
        if m.is_dir() {
            sizes.get(path).copied().flatten().map(|v| v.0)
        } else if m.is_file() {
            Some(m.len())
        } else {
            None
        }
    };
    entries.sort_by_cached_key(|(path, m)| {
        let n = bytes(path, m);
        let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
        let ty = if order.sort == 2 || order.group == 1 {
            kind(path, m)
        } else {
            String::new()
        };
        let group = match order.group {
            1 => (0, ty.clone()),
            2 => (bucket_rank(n), String::new()),
            _ => (0, String::new()),
        };
        let key = match order.sort {
            1 => (String::new(), n.unwrap_or_default() as i128),
            2 => (ty, 0),
            3 => (
                String::new(),
                m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128,
            ),
            _ => (name.clone(), 0),
        };
        (
            group,
            order.sort == 1 && n.is_none(),
            if order.descending {
                None
            } else {
                Some(key.clone())
            },
            std::cmp::Reverse(key),
            name,
            path.clone(),
        )
    });
    let total = entries.len();
    let offset = offset.min(total.saturating_sub(1) / PAGE * PAGE);
    let entries = entries.into_iter().skip(offset).take(PAGE).collect();
    Ok(Listing {
        order,
        sizes,
        entries,
        total,
        offset,
        skipped,
    })
}
// Apply results in place so the list keeps its scroll position and open menus.
fn measured(ui: &Dashboard, index: usize, size: Option<(u64, bool)>) {
    let model = ui.get_files();
    let Some(mut row) = model.row_data(index) else {
        return;
    };
    let Some((bytes, partial)) = size else {
        row.value = "Unavailable".into();
        model.set_row_data(index, row);
        return;
    };
    row.value = format!(
        "{}{}",
        if partial { "~ " } else { "" },
        results::size(bytes)
    )
    .into();
    row.measured_size = bytes as f32;
    let previous = model.iter().map(|r| r.measured_size).fold(0_f32, f32::max);
    let largest = previous.max(row.measured_size).max(1.);
    row.fraction = row.measured_size / largest;
    model.set_row_data(index, row);
    if bytes as f32 > previous {
        for i in 0..model.row_count() {
            let mut sibling = model.row_data(i).unwrap();
            if i != index && sibling.measured_size > 0. {
                sibling.fraction = sibling.measured_size / largest;
                model.set_row_data(i, sibling);
            }
        }
    }
}

fn render(
    ui: &Dashboard,
    home: &Path,
    dir: &Path,
    listing: Listing,
    notice: &str,
    cancelled: Arc<AtomicBool>,
) {
    let Listing {
        order,
        sizes,
        entries,
        total,
        offset,
        skipped,
    } = listing;
    let mut rows = Vec::new();
    let mut jobs = Vec::new();
    let local = !ui.get_cloud();
    let device = dir.metadata().ok().map(|m| m.dev());
    let count = entries.len();
    let mut last = String::new();
    let max = sizes
        .values()
        .flatten()
        .map(|x| x.0)
        .max()
        .unwrap_or(0)
        .max(1);
    for (path, m) in entries {
        let measured = sizes.get(&path).copied().flatten();
        let group = match order.group {
            1 => kind(&path, &m),
            2 => bucket(if m.is_file() {
                Some(m.len())
            } else {
                measured.map(|v| v.0)
            })
            .to_owned(),
            _ => String::new(),
        };
        if group != last {
            rows.push(ResultRow {
                label: group.as_str().into(),
                heading: true,
                value: "Size".into(),
                ..Default::default()
            });
            last = group;
        }
        let mut row = ResultRow {
            label: path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
                .into(),
            folder: m.is_dir(),
            fraction: measured.map_or(-1., |(b, _)| b as f32 / max as f32),
            value: if m.is_dir() {
                if local
                    && (path.ends_with("Library/Mobile Documents")
                        || path.ends_with("Library/CloudStorage"))
                {
                    "Excluded".into()
                } else if Some(m.dev()) != device {
                    "Other volume".into()
                } else if let Some((bytes, partial)) = measured {
                    format!(
                        "{}{}",
                        if partial { "~ " } else { "" },
                        results::size(bytes)
                    )
                    .into()
                } else if sizes.contains_key(&path) {
                    "Unavailable".into()
                } else {
                    jobs.push((rows.len(), path.clone(), m.dev()));
                    "Measuring…".into()
                }
            } else if m.is_symlink() {
                "Link".into()
            } else {
                results::size(m.len()).into()
            },
            ..Default::default()
        };
        bind(&mut row, &path, home);
        rows.push(row)
    }
    ui.set_location(dir.to_string_lossy().into_owned().into());
    ui.set_offset(offset as i32);
    ui.set_more(offset + count < total);
    let range = if total > PAGE {
        format!("{}–{} of ", offset + 1, offset + count)
    } else {
        String::new()
    };
    let warnings = if skipped > 0 {
        format!(" · {skipped} inaccessible")
    } else {
        String::new()
    };
    ui.set_summary(format!("{notice}{range}{total} items{warnings}").into());
    ui.set_files(ModelRc::new(VecModel::from(rows)));
    for (index, path, device) in jobs {
        let weak = ui.as_weak();
        let cancelled = cancelled.clone();
        rayon::spawn(move || {
            let size = xlimpia::folder_size(&path, device, local, cancelled.clone());
            if cancelled.load(Relaxed) {
                return;
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if !cancelled.load(Relaxed) {
                    measured(&ui, index, size)
                }
            });
        });
    }
}
pub fn connect(ui: &Dashboard, home: PathBuf) {
    let weak = ui.as_weak();
    let active = Arc::new(std::sync::Mutex::new(Arc::new(AtomicBool::new(false))));
    ui.on_file_action(move |action, row| {
        let active = active.clone();
        let ui = weak.unwrap();
        if ui.get_busy() {
            return;
        }
        let home = home.clone();
        let current = PathBuf::from(ui.get_location().as_str());
        let path = PathBuf::from(row.path.as_str());
        let report = ui.get_page() == 3;
        let target = row.path.to_string();
        let folder = row.folder;
        let id = row.identity.to_string();
        let mut offset = ui.get_offset() as usize;
        let action = action.to_string();
        let order = Order {
            sort: ui.get_sort_key(),
            group: ui.get_group_key(),
            descending: ui.get_descending(),
            cloud: ui.get_cloud(),
        };
        if action == "order" {
            offset = 0;
        }
        if action == "overview" {
            active.lock().unwrap().store(true, Relaxed);
            ui.set_location("".into());
            ui.set_summary(ui.get_overview());
            return;
        }
        let mut dir = current.clone();
        match action.as_str() {
            "home" => {
                dir = home.clone();
                offset = 0
            }
            "up" => {
                dir.pop();
                offset = 0
            }
            "previous" => offset = offset.saturating_sub(PAGE),
            "next" => offset += PAGE,
            "open" if row.folder => {
                dir = path.clone();
                offset = 0
            }
            _ => {}
        }
        let weak = ui.as_weak();
        let cancel = Arc::new(AtomicBool::new(false));

        ui.set_busy(true);
        ui.set_message(
            if action == "trash" {
                "Moving to Trash…"
            } else if order.sort == 1 || order.group == 2 {
                "Measuring and sorting…"
            } else {
                "Opening…"
            }
            .into(),
        );
        thread::spawn(move || {
            let mut moved = false;
            let mut trashed_path = None;
            let result = (|| -> io::Result<Option<Listing>> {
                match action.as_str() {
                    "trash" => {
                        trashed_path = trash(&home, &path, &id)?;
                        moved = true;
                        if report || current.as_os_str().is_empty() {
                            return Ok(None);
                        }
                    }
                    "open" | "reveal" => {
                        if action == "open" {
                            validate(&path, &id)?;
                        }
                        if action == "reveal" || !folder {
                            let mut command = Command::new("/usr/bin/open");
                            if action == "reveal" {
                                command.arg("-R");
                            }
                            if !command.arg(&path).status()?.success() {
                                return Err(io::Error::other("macOS could not open the item"));
                            }
                            return Ok(None);
                        }
                    }
                    "order" | "home" | "up" | "previous" | "next" | "reload" => {}
                    _ => return Err(io::Error::other("Invalid action")),
                }
                list(&dir, offset, order, cancel).map(Some)
            })();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if moved {
                    ui.set_storage(ModelRc::default());
                    ui.set_original(ModelRc::default());
                    ui.set_overview("Moved to Trash. Scan again for updated sizes.".into());
                }
                if report {
                    if moved {
                        let items = ui.get_findings();
                        for i in 0..items.row_count() {
                            let mut item = items.row_data(i).unwrap();
                            if item.path == target {
                                item.secondary = format!("Moved to Trash · {}", item.secondary).into();
                                item.path = trashed_path.as_deref().and_then(Path::to_str).unwrap_or_default().into();
                                item.trashable = false;
                                items.set_row_data(i, item);
                            }
                        }
                        ui.set_analysis_status("Moved to Trash. Recover in Finder. Run analysis again for fresh results.".into());
                        ui.set_location("".into());
                        ui.set_summary(ui.get_overview());
                    } else if let Err(e) = result {
                        ui.set_analysis_status(format!("Action failed · {e}").into());
                    }
                    ui.set_busy(false);
                    return;
                }
                match result {
                    Ok(Some(data)) => {
                        let cancelled = Arc::new(AtomicBool::new(false));
                        std::mem::replace(&mut *active.lock().unwrap(), cancelled.clone()).store(true, Relaxed);
                        render(&ui, &home, &dir, data, if moved { "Moved to Trash · " } else { "" }, cancelled)
                    }
                    Ok(None) if moved => ui.set_summary(ui.get_overview()),
                    Ok(None) => {}
                    Err(e) => ui.set_summary(format!("{}{e}", if moved { "Moved to Trash. Refresh failed. " } else { "" }).into()),
                }
                ui.set_busy(false);
            });
        });
    });
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use super::*;
    #[test]
    fn global_sort_and_groups() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..105 {
            fs::write(tmp.path().join(format!("file{i}.txt")), b"test").unwrap();
        }
        let last = tmp.path().join("z.bin");
        fs::write(&last, vec![1; 2000000]).unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        for (sort, group, desc) in [(1, 0, true), (0, 2, false), (2, 1, false), (0, 0, true)] {
            let page = list(
                &dir,
                0,
                Order {
                    sort,
                    group,
                    descending: desc,
                    cloud: false,
                },
                Arc::default(),
            )
            .unwrap();
            assert_eq!(page.entries[0].0.file_name().unwrap(), "z.bin");
        }
    }
    #[test]
    fn paged_directory() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..103 {
            fs::write(tmp.path().join(format!("file {i}")), b"test").unwrap();
        }
        let first = list(tmp.path(), 0, Order::default(), Arc::default()).unwrap();
        let second = list(tmp.path(), 100, Order::default(), Arc::default()).unwrap();
        assert_eq!(
            (first.total, first.entries.len(), second.entries.len()),
            (103, 100, 3)
        );
        assert!(first.entries.last().unwrap().0 < second.entries.first().unwrap().0);
    }
    #[test]
    fn protects_replacements_and_links() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let file = home.join("file");
        fs::write(&file, b"keep").unwrap();
        let id = identity(&file.metadata().unwrap());
        fs::rename(&file, home.join("original")).unwrap();
        fs::write(&file, b"new").unwrap();
        assert!(validate(&file, &id).is_err());
        let link = home.join("alias");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(!allowed(&home, &link, &link.symlink_metadata().unwrap()));
        assert!(!allowed(&home, &home, &home.metadata().unwrap()));
        assert!(!allowed(
            &home,
            &home.join(".xlimpia-quarantine/saved"),
            &file.metadata().unwrap()
        ));
        assert_eq!(fs::read(file).unwrap(), b"new");
    }
    #[test]
    fn trash_and_restore_disposable_file() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let file = home.join(format!(
            "xlimpia-test-{}.txt",
            home.file_name().unwrap().to_string_lossy()
        ));
        fs::write(&file, b"temporary test").unwrap();
        let id = identity(&file.metadata().unwrap());
        let saved = trash(&home, &file, &id).unwrap().unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read(&saved).unwrap(), b"temporary test");
        fs::rename(&saved, &file).unwrap();
        assert_eq!(fs::read(file).unwrap(), b"temporary test");
    }
}
