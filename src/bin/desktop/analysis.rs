use super::{Dashboard, ResultRow, browser, results};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};
use xlimpia::{DiskReport, cleanup::CACHES, health};

pub struct Finding {
    pub title: String,
    pub detail: String,
    pub value: String,
    pub path: Option<PathBuf>,
    pub fix: bool,
}
fn info(title: &str, detail: &str, value: &str) -> Finding {
    Finding {
        title: title.into(),
        detail: detail.into(),
        value: value.into(),
        path: None,
        fix: false,
    }
}
pub fn inspect(home: &Path, disk: &DiskReport) -> Vec<Finding> {
    let system = health::snapshot();
    let mut rows = vec![];
    if let Some((free, low)) = system.space {
        rows.push(info(
            if low {
                "Low disk space"
            } else {
                "Available space"
            },
            if low {
                "Under 10% free. Review large items below."
            } else {
                "Startup data volume"
            },
            &format!("{free:.1} GiB"),
        ));
    } else {
        rows.push(info(
            "Available space",
            "Could not read volume statistics",
            "Unknown",
        ))
    }
    let smart = system
        .checks
        .iter()
        .find(|(k, _)| *k == "SMART")
        .map(|(_, v)| v.rsplit(':').next().unwrap().trim())
        .unwrap_or("Unknown");
    rows.push(info(
        "Drive health (SMART)",
        match smart {
            "Verified" => "Drive reports no SMART failure.",
            "Failing" => "Back up your files and arrange service.",
            _ => "Check this drive with Disk Utility.",
        },
        smart,
    ));
    let mut builds = vec![];
    for group in &disk.groups {
        for (bytes, name) in &group.entries {
            if group.name == "Eligible caches" && *bytes >= 100 * 1024 * 1024 {
                let Some((key, rel)) = CACHES.iter().find(|(k, _)| Path::new(k) == name) else {
                    continue;
                };
                rows.push(Finding {
                    title: format!("Large {key} cache"),
                    detail: format!("~/{rel}"),
                    value: results::size(*bytes),
                    path: Some(home.join(rel)),
                    fix: true,
                });
            } else if group.name.starts_with("Builds") && *bytes >= 1 << 30 {
                builds.push(Finding {
                    title: "Large build or dependency folder".into(),
                    detail: name.to_string_lossy().into_owned(),
                    value: results::size(*bytes),
                    path: Some(home.join(name)),
                    fix: false,
                });
            }
        }
    }
    let downloads = home.join("Downloads");
    if downloads.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        match fs::read_dir(&downloads) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let Ok(m) = entry.metadata() else { continue };
                    if !m.is_file() {
                        continue;
                    }
                    let old = m
                        .modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(30 * 86400));
                    let incomplete = old
                        && matches!(
                            path.extension().and_then(|ext| ext.to_str()),
                            Some("crdownload" | "part")
                        );
                    if incomplete || m.len() >= 500 * 1024 * 1024 {
                        rows.push(Finding {
                            title: if incomplete {
                                "Incomplete download · over 30 days old"
                            } else {
                                "Large download"
                            }
                            .into(),
                            detail: entry.file_name().to_string_lossy().into_owned(),
                            value: results::size(m.len()),
                            path: Some(path),
                            fix: incomplete,
                        });
                    }
                }
            }
            Err(_) => rows.push(info("Downloads", "Could not read this folder", "Skipped")),
        }
    }
    rows.extend(builds);
    rows.push(info(
        "Scan coverage",
        &format!(
            "{} folders · {} permission errors · {} other warnings",
            disk.directories, disk.denied, disk.warnings
        ),
        &format!("{:.1} s", disk.seconds),
    ));
    rows
}
pub fn model(home: &Path, items: Vec<Finding>) -> ModelRc<ResultRow> {
    let rows = items
        .into_iter()
        .map(|f| {
            let mut row = ResultRow {
                label: f.title.into(),
                secondary: f.detail.into(),
                value: f.value.into(),
                ..Default::default()
            };
            if let Some(path) = f.path {
                browser::bind(&mut row, &path, home);
                row.trashable &= f.fix;
                row.folder = path.is_dir();
            }
            row
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn save(home: &Path, ui: &Dashboard) -> io::Result<PathBuf> {
    let dir = home.join("Downloads");
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Downloads unavailable"));
    }
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let path = dir.join(format!("Xlimpia-report-{time}.txt"));
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    writeln!(
        file,
        "Xlimpia disk analysis\nEstimates may overlap. Trash still occupies disk space.\n"
    )?;
    for row in ui.get_findings().iter() {
        writeln!(
            file,
            "{}    {}\n  {}\n  {}\n",
            row.label, row.value, row.secondary, row.path
        )?;
    }
    Ok(path)
}

pub fn connect(ui: &Dashboard, home: PathBuf) {
    let weak = ui.as_weak();
    ui.on_analyze(move |action| {
        let ui = weak.unwrap();
        if ui.get_busy() {
            return;
        }
        if action == "save" {
            ui.set_analysis_status(
                match save(&home, &ui) {
                    Ok(p) => format!("Saved {}", p.display()),
                    Err(e) => format!("Could not save report · {e}"),
                }
                .into(),
            );
            return;
        }
        ui.set_page(3);
        ui.set_busy(true);
        ui.set_message("Analyzing storage and checking drive health…".into());
        ui.set_findings(ModelRc::default());
        let home = home.clone();
        let local = !ui.get_cloud();
        let weak = ui.as_weak();
        thread::spawn(move || {
            let data = xlimpia::disk_report(&home, local).map(|disk| inspect(&home, &disk));
            let _ = weak.upgrade_in_event_loop(move |ui| {
                match data {
                    Ok(rows) => {
                        let report = model(&home, rows);
                        let count = report.iter().filter(|r| r.trashable).count();
                        ui.set_findings(report);
                        ui.set_analysis_status(format!("{count} cleanup candidates · Review each item before moving it to Trash.").into());
                    }
                    Err(e) => ui.set_analysis_status(format!("Scan failed · {e}").into()),
                }
                ui.set_busy(false);
            });
        });
    });
}
