use rayon::prelude::*;
use slint::{ComponentHandle, ModelRc, SharedString};
use std::{path::Path, thread};
use xlimpia::{
    GIB,
    cleanup::{self, CACHES, Outcome},
    disk_report, health,
};

slint::slint! { #[edition = "1.19"] export {Dashboard, Cache, ResultRow, QuickItem} from "ui/app.slint"; }

#[path = "desktop/analysis.rs"]
pub(crate) mod analysis;
#[path = "desktop/browser.rs"]
pub(crate) mod browser;
#[path = "desktop/results.rs"]
pub(crate) mod results;
#[path = "desktop/smart.rs"]
mod smart;
struct Entry {
    identity: Option<String>,
    key: &'static str,
    detail: String,
    saved: bool,
    bytes: Option<u64>,
}
fn preview(home: &Path, key: &'static str) -> Entry {
    let id = || {
        let (_, rel) = CACHES.iter().find(|(name, _)| *name == key)?;
        let path = home.join(rel);
        let meta = path.symlink_metadata().ok()?;
        (meta.is_dir() && browser::allowed(home, &path, &meta)).then(|| browser::identity(&meta))
    };
    let mut row = Entry {
        identity: id(),
        key,
        detail: String::new(),
        saved: false,
        bytes: None,
    };
    let result = cleanup::handle(home, "status", key, false).and_then(|status| {
        row.saved = matches!(status, Outcome::Status(true));
        cleanup::handle(
            home,
            if row.saved { "restore" } else { "stage" },
            key,
            false,
        )
    });
    row.detail = match result {
        Ok(Outcome::Preview {
            bytes,
            warnings: 0,
            path,
            ..
        }) => {
            row.bytes = Some(bytes);
            format!("~/{path}")
        }
        Ok(Outcome::Preview { warnings, .. }) => format!("Incomplete scan ({warnings} warnings)"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "Folder absent".into(),
        Err(e) => e.to_string(),
        Ok(other) => other.to_string(),
    };
    if row.identity != id() {
        row.identity = None;
    }
    row
}
fn scan_caches(home: &Path) -> Vec<Entry> {
    let mut rows: Vec<_> = CACHES
        .par_iter()
        .map(|(key, _)| preview(home, key))
        .collect();
    rows.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    rows
}
fn render(ui: &Dashboard, entries: Vec<Entry>) {
    let sum = entries.iter().filter_map(|e| e.bytes).sum::<u64>();
    let partial = entries.iter().any(|e| e.bytes.is_none());
    ui.set_total(
        format!(
            "{:.2} GiB {}",
            sum as f64 / GIB,
            if partial { "measured" } else { "in caches" }
        )
        .into(),
    );
    let model = entries
        .into_iter()
        .map(|e| Cache {
            key: e.key.into(),
            name: match e.key {
                "brew" => "Homebrew",
                "go" => "Go build",
                "yarn" => "Yarn",
                k => k,
            }
            .into(),
            detail: e.detail.into(),
            size: e
                .bytes
                .map(|b| format!("{:.2} GiB", b as f64 / GIB))
                .unwrap_or_else(|| "—".into())
                .into(),
            saved: e.saved,
            available: e.bytes.is_some(),
            fraction: e.bytes.unwrap_or(0) as f32 / sum.max(1) as f32,
        })
        .collect::<Vec<_>>();
    ui.set_caches(ModelRc::from(model.as_slice()));
}

fn refresh(ui: &Dashboard, home: std::path::PathBuf, page: i32, action: Option<(String, bool)>) {
    if ui.get_busy() {
        return;
    }
    ui.set_busy(true);
    ui.set_message(
        if action.is_some() {
            "Updating cache…"
        } else {
            match page {
                0 => "Scanning developer caches…",
                1 => "Checking system health…",
                _ => "Scanning disk…",
            }
        }
        .into(),
    );
    let weak = ui.as_weak();
    thread::spawn(move || {
        let fresh = action.is_none();
        let mut snapshot = None;
        let mut disk = None;
        let mut rows = vec![];
        let message: String;
        if page == 0 {
            if let Some((key, saved)) = action {
                message = match cleanup::handle(
                    &home,
                    if saved { "restore" } else { "stage" },
                    &key,
                    true,
                ) {
                    Ok(outcome) => format!("{key} · {outcome}"),
                    Err(e) => format!("Move skipped · {e}"),
                };
            } else {
                message = "Review a cache before moving it.".into()
            }
            rows = scan_caches(&home);
        } else if page == 1 {
            snapshot = Some(health::snapshot());
            message = String::new();
        } else {
            match disk_report(&home, page == 2) {
                Ok(data) => {
                    message = format!(
                        "{} folders  ·  {:.1} s  ·  {} permission errors  ·  {} other warnings",
                        data.directories, data.seconds, data.denied, data.warnings
                    );
                    disk = Some(data);
                }
                Err(e) => message = e.to_string(),
            }
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if page == 0 {
                ui.set_cache_message(message.as_str().into());
                smart::present(&ui, &home, &rows, fresh);
                render(&ui, rows)
            }
            if let Some(data) = snapshot {
                ui.set_health(results::health(data))
            }
            if page >= 2 {
                ui.set_summary(message.as_str().into());
                ui.set_original(disk.map(|d| results::disk(d, &home)).unwrap_or_default());
                results::arrange(&ui);
                ui.set_overview(ui.get_summary());
                ui.set_location("".into());
            }
            ui.set_busy(false);
        });
    });
}

#[cfg(not(test))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let home = xlimpia::initialize()?;
    let ui = window(home)?;
    ui.run()?;
    Ok(())
}
pub fn window(home: std::path::PathBuf) -> Result<Dashboard, slint::PlatformError> {
    let ui = Dashboard::new()?;
    ui.set_summary("Folder sizes are estimates. Nested totals overlap.".into());
    let weak = ui.as_weak();
    let refresh_home = home.clone();
    ui.on_refresh(move |page| refresh(&weak.unwrap(), refresh_home.clone(), page, None));
    let weak = ui.as_weak();
    let move_home = home.clone();
    ui.on_move_cache(move |key: SharedString, saved| {
        refresh(
            &weak.unwrap(),
            move_home.clone(),
            0,
            Some((key.to_string(), saved)),
        )
    });
    browser::connect(&ui, home.clone());
    analysis::connect(&ui, home.clone());
    let weak = ui.as_weak();
    ui.on_arrange(move || results::arrange(&weak.unwrap()));
    refresh(&ui, home, 0, None);
    Ok(ui)
}
