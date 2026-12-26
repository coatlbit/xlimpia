use super::{Dashboard, Entry, QuickItem, browser, preview, render, results, scan_caches};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    ffi::CString,
    io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    rc::Rc,
    thread,
};
use xlimpia::cleanup::CACHES;

#[derive(Clone)]
struct Candidate {
    key: &'static str,
    path: PathBuf,
    bytes: u64,
    id: String,
}

fn update(ui: &Dashboard, items: &[Candidate]) {
    let model = ui.get_candidates();
    let mut lines = Vec::new();
    let mut bytes = 0;
    for (row, item) in model.iter().zip(items) {
        if row.selected {
            bytes += item.bytes;
            lines.push(format!("{}    ·    {}", row.detail, row.size));
        }
    }
    ui.set_estimate(results::size(bytes).into());
    ui.set_selected_count(lines.len() as i32);
    ui.set_selection(lines.join("\n").into());
}

pub(super) fn present(ui: &Dashboard, home: &Path, entries: &[Entry], fresh: bool) {
    let mut items = Vec::new();
    let mut rows = Vec::new();
    let mut skipped = 0;
    for e in entries {
        if e.saved
            || e.bytes == Some(0)
            || e.detail == "Folder absent"
            || e.detail == "cache absent"
        {
            continue;
        }
        let (Some(bytes), Some(id)) = (e.bytes, &e.identity) else {
            skipped += 1;
            continue;
        };
        let Some((_, rel)) = CACHES.iter().find(|(key, _)| *key == e.key) else {
            continue;
        };
        items.push(Candidate {
            key: e.key,
            path: home.join(rel),
            bytes,
            id: id.clone(),
        });
        rows.push(QuickItem {
            name: match e.key {
                "brew" => "Homebrew downloads",
                "go" => "Go build cache",
                "pip" => "pip downloads",
                "yarn" => "Yarn packages",
                _ => "npm packages",
            }
            .into(),
            detail: e.detail.as_str().into(),
            size: results::size(bytes).into(),
            selected: fresh,
            fraction: bytes as f32 / items[0].bytes as f32,
        });
    }
    ui.set_candidates(ModelRc::new(VecModel::from(rows)));
    ui.set_scan_status(if skipped > 0 {
        format!("{skipped} unavailable or incomplete caches skipped.").into()
    } else {
        "Scan complete · Projects and personal files are excluded.".into()
    });
    update(ui, &items);
    let items = Rc::new(items);
    let selection = items.clone();
    let weak = ui.as_weak();
    ui.on_toggle_item(move |index, checked| {
        let ui = weak.unwrap();
        if ui.get_busy() || ui.get_review() {
            return;
        }
        let model = ui.get_candidates();
        for i in 0..model.row_count() {
            if index < 0 || index as usize == i {
                let mut row = model.row_data(i).unwrap();
                row.selected = checked;
                model.set_row_data(i, row);
            }
        }
        update(&ui, &selection);
    });
    let weak = ui.as_weak();
    let home = home.to_owned();
    ui.on_clean_selected(move || {
        let ui = weak.unwrap();
        if !ui.get_review() || ui.get_busy() || ui.get_page() != 4 {
            return;
        }
        let selected: Vec<_> = ui
            .get_candidates()
            .iter()
            .zip(items.iter())
            .filter(|(r, _)| r.selected)
            .map(|(_, e)| e.clone())
            .collect();
        if !selected.is_empty() {
            run(&ui, home.clone(), Work::Clean(selected))
        }
    });
}

#[derive(Clone)]
struct Recovery {
    from: PathBuf,
    id: String,
    destination: PathBuf,
    parent_inode: u64,
    key: &'static str,
}
fn move_one(home: &Path, item: &Candidate) -> io::Result<Option<Recovery>> {
    let check = preview(home, item.key);
    if check.saved || check.identity.as_ref() != Some(&item.id) || check.bytes != Some(item.bytes) {
        return Err(io::Error::other("Cache changed since scan"));
    }
    let parent_inode = item.path.parent().unwrap().metadata()?.ino();
    let moved = browser::trash(home, &item.path, &item.id)?;
    Ok(moved.and_then(|from| {
        let id = browser::identity(&from.symlink_metadata().ok()?);
        Some(Recovery {
            from,
            id,
            destination: item.path.clone(),
            parent_inode,
            key: item.key,
        })
    }))
}

fn restore(entry: &Recovery) -> io::Result<()> {
    let parent = entry.destination.parent().unwrap();
    if parent.canonicalize()? != parent
        || parent.metadata()?.ino() != entry.parent_inode
        || !browser::validate(&entry.from, &entry.id)?.is_dir()
    {
        return Err(io::Error::other("Original location or saved cache changed"));
    }
    let src = CString::new(entry.from.as_os_str().as_bytes())?;
    let dst = CString::new(entry.destination.as_os_str().as_bytes())?;
    // Never replace a new cache created since the move.
    if unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

enum Work {
    Clean(Vec<Candidate>),
    Undo(Vec<Recovery>),
}
fn run(ui: &Dashboard, home: PathBuf, work: Work) {
    ui.set_busy(true);
    ui.set_message(
        match work {
            Work::Clean(_) => "Rechecking selected caches and moving them to Trash…",
            Work::Undo(_) => "Restoring caches…",
        }
        .into(),
    );
    let weak = ui.as_weak();
    thread::spawn(move || {
        let mut recovery = Vec::new();
        let mut failures = Vec::new();
        let mut count = 0;
        let undo = matches!(work, Work::Undo(_));
        match work {
            Work::Clean(items) => {
                for item in items {
                    match move_one(&home, &item) {
                        Ok(saved) => {
                            count += 1;
                            recovery.extend(saved)
                        }
                        Err(_) => failures.push(item.key),
                    }
                }
            }
            Work::Undo(entries) => {
                for entry in entries {
                    if restore(&entry).is_ok() {
                        count += 1
                    } else {
                        failures.push(entry.key);
                        recovery.push(entry);
                    }
                }
            }
        }
        let mut status = if undo {
            format!("Restored {count} caches.")
        } else {
            format!("Moved {count} to Trash. Recover there before emptying it.")
        };
        if !failures.is_empty() {
            status.push_str(&format!(
                " Skipped {}. Check permissions or changes.",
                failures.join(", ")
            ))
        }
        let entries = scan_caches(&home);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if undo || count > 0 {
                ui.set_can_undo(!recovery.is_empty());
                let weak = ui.as_weak();
                let undo_home = home.clone();
                ui.on_undo_clean(move || {
                    let ui = weak.unwrap();
                    if !ui.get_busy() && !ui.get_review() && ui.get_can_undo() {
                        run(&ui, undo_home.clone(), Work::Undo(recovery.clone()));
                    }
                });
                ui.set_storage(ModelRc::default());
                ui.set_original(ModelRc::default());
                ui.set_location("".into());
                ui.set_summary("Scan again for updated disk usage.".into());
                ui.set_findings(ModelRc::default());
            }
            present(&ui, &home, &entries, false);
            render(&ui, entries);
            ui.set_cache_message(status.as_str().into());
            ui.set_scan_status(status.into());
            ui.set_busy(false);
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn undo_keeps_recreated_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let saved = home.join("saved");
        let live = home.join("live");
        std::fs::create_dir(&saved).unwrap();
        std::fs::create_dir(&live).unwrap();
        std::fs::write(saved.join("old"), b"original").unwrap();
        let recovery = super::Recovery {
            from: saved.clone(),
            id: super::browser::identity(&saved.metadata().unwrap()),
            destination: live.clone(),
            parent_inode: std::os::unix::fs::MetadataExt::ino(&home.metadata().unwrap()),
            key: "npm",
        };
        assert_eq!(
            super::restore(&recovery).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert!(live.is_dir() && saved.join("old").exists());
    }
    #[test]
    fn changed_cache_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let path = home.join(".npm/_cacache");
        std::fs::create_dir_all(&path).unwrap();
        let file = path.join("sample");
        std::fs::write(&file, b"initial").unwrap();
        let initial = super::preview(&home, "npm");
        let candidate = super::Candidate {
            key: "npm",
            path,
            bytes: initial.bytes.unwrap(),
            id: initial.identity.unwrap(),
        };
        std::fs::write(&file, vec![4; 131072]).unwrap();
        assert!(super::move_one(&home, &candidate).is_err());
        assert_eq!(file.metadata().unwrap().len(), 131072);
    }
}
