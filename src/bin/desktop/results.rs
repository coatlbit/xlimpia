use super::ResultRow;
use slint::ModelRc;
use xlimpia::{DiskReport, GIB, health::Snapshot};

const NEUTRAL: i32 = 0;
const GOOD: i32 = 1;
const WATCH: i32 = 2;
const CRITICAL: i32 = 3;

fn item(label: &str, value: &str, tone: i32) -> ResultRow {
    ResultRow {
        label: label.into(),
        value: value.into(),
        tone,
        ..Default::default()
    }
}
fn heading(label: &str, value: &str) -> ResultRow {
    ResultRow {
        heading: true,
        ..item(label, value, NEUTRAL)
    }
}

fn swap(text: &str) -> Option<String> {
    let number = |key: &str| {
        text.split_once(key)?
            .1
            .split_whitespace()
            .next()?
            .trim_end_matches('M')
            .parse::<f64>()
            .ok()
    };
    let used = number("used =")? / 1024.;
    let total = number("total =")? / 1024.;
    Some(format!("{used:.1} of {total:.1} GiB"))
}

fn check(label: &str, value: &str) -> ResultRow {
    let unknown = || item(label, "Unavailable", NEUTRAL);
    match label {
        "macOS" => item(label, value, NEUTRAL),
        "Swap" => item(
            "Swap used",
            &swap(value).unwrap_or_else(|| "Unavailable".into()),
            NEUTRAL,
        ),
        s if s.starts_with("Memory pressure") => {
            let (text, tone) = match value {
                "1" => ("Normal", GOOD),
                "2" => ("Warning", WATCH),
                "4" => ("Critical", CRITICAL),
                _ => ("Unknown", NEUTRAL),
            };
            item("Memory pressure", text, tone)
        }
        "Thermal"
            if value.contains("No thermal warning") && value.contains("No performance warning") =>
        {
            item("Thermal status", "No warnings", GOOD)
        }
        "Thermal" if value.contains("warning level:") => item("Thermal status", "Review", WATCH),
        "SMART" if value.ends_with("Verified") => item("Drive health (SMART)", "Verified", GOOD),
        "SMART" if value.contains("Failing") => item("Drive health (SMART)", "Failing", CRITICAL),
        "Time Machine" if value == "Destination configured" => item(label, "Configured", GOOD),
        "Time Machine" if value == "No destinations configured" => {
            item(label, "Not configured", WATCH)
        }
        "FileVault" if value.starts_with("FileVault is On") => item(label, "On", GOOD),
        "FileVault" if value.starts_with("FileVault is Off") => item(label, "Off", WATCH),
        "Firewall" | "Gatekeeper" | "SIP" => {
            let name = if label == "SIP" {
                "System Integrity Protection"
            } else {
                label
            };
            if value.starts_with("Firewall is disabled")
                || value == "assessments disabled"
                || value == "System Integrity Protection status: disabled."
            {
                item(name, "Disabled", WATCH)
            } else if value.starts_with("Firewall is enabled")
                || value == "assessments enabled"
                || value == "System Integrity Protection status: enabled."
            {
                item(name, "Enabled", GOOD)
            } else {
                item(name, "Unknown", NEUTRAL)
            }
        }
        _ => unknown(),
    }
}
pub fn health(data: Snapshot) -> ModelRc<ResultRow> {
    let mut rows = vec![heading("System & performance", "Status")];
    if let Some((free, low)) = data.space {
        rows.push(item(
            "Available storage",
            &format!("{free:.1} GiB{}", if low { "  ·  Low" } else { "" }),
            if low { WATCH } else { NEUTRAL },
        ));
    }
    let mut security = vec![];
    for (key, value) in data.checks {
        let row = check(key, &value);
        if matches!(
            key,
            "Firewall" | "FileVault" | "SIP" | "Gatekeeper" | "Time Machine"
        ) {
            security.push(row)
        } else {
            rows.push(row)
        }
    }
    security.sort_by_key(|r| r.tone == GOOD);
    rows.push(heading("Security & backups", "Status"));
    rows.extend(security);
    for (metric, processes) in data.processes {
        let title = if metric == "CPU" {
            "Highest CPU usage"
        } else {
            "Highest memory usage"
        };
        rows.push(ResultRow {
            secondary: "CPU".into(),
            ..heading(title, "Memory")
        });
        for p in processes {
            rows.push(ResultRow {
                secondary: format!("{:.1}%", p.cpu).into(),
                ..item(&p.name, &format!("{:.0} MiB", p.mib), NEUTRAL)
            });
        }
    }
    ModelRc::from(rows.as_slice())
}
pub(super) fn size(bytes: u64) -> String {
    let n = bytes as f64;
    if n >= GIB {
        format!("{:.2} GiB", n / GIB)
    } else if bytes >= 1048576 {
        format!("{:.1} MiB", n / 1048576.)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", n / 1024.)
    } else {
        format!("{bytes} B")
    }
}
pub fn disk(data: DiskReport, home: &std::path::Path) -> ModelRc<ResultRow> {
    let mut rows = vec![];
    for group in data.groups {
        let Some(&(max, _)) = group.entries.first() else {
            continue;
        };
        rows.push(heading(group.name, "Size"));
        for (bytes, path) in group.entries {
            let target = if group.name == "Eligible caches" {
                let Some((_, rel)) = xlimpia::cleanup::CACHES
                    .iter()
                    .find(|(key, _)| path == std::path::Path::new(key))
                else {
                    continue;
                };
                home.join(rel)
            } else {
                group.directory.join(&path)
            };
            let target = super::browser::display_path(&target);
            let mut row = ResultRow {
                folder: true,
                fraction: bytes as f32 / max.max(1) as f32,
                measured_size: bytes as f32,
                ..item(&path.to_string_lossy(), &size(bytes), NEUTRAL)
            };
            super::browser::bind(&mut row, &target, home);
            rows.push(row);
        }
    }
    ModelRc::from(rows.as_slice())
}

pub fn arrange(ui: &super::Dashboard) {
    use slint::Model;
    let mut sections: Vec<(String, Vec<ResultRow>)> = vec![];
    let mut current = String::new();
    let mut seen = std::collections::HashSet::new();
    for mut row in ui.get_original().iter() {
        if row.heading {
            current = row.label.to_string();
            continue;
        }
        if ui.get_overview_group() != 0 && !row.path.is_empty() {
            if !seen.insert(row.path.clone()) {
                continue;
            }
            row.label = row.path.clone();
        }
        let key = match ui.get_overview_group() {
            1 => super::browser::bucket(Some(row.measured_size as u64)).to_string(),
            2 => "All locations".to_string(),
            _ => current.clone(),
        };
        if let Some((_, items)) = sections.iter_mut().find(|(k, _)| *k == key) {
            items.push(row)
        } else {
            sections.push((key, vec![row]))
        }
    }
    let mut rows = vec![];
    for (title, mut group) in sections {
        let max = group.iter().map(|r| r.measured_size).fold(1f32, f32::max);
        group.sort_by(|a, b| {
            let cmp = if ui.get_overview_sort() == 0 {
                a.label.to_lowercase().cmp(&b.label.to_lowercase())
            } else {
                a.measured_size.total_cmp(&b.measured_size)
            };
            if ui.get_overview_desc() {
                cmp.reverse()
            } else {
                cmp
            }
        });
        rows.push(heading(&title, "Size"));
        for mut r in group {
            r.fraction = r.measured_size / max;
            rows.push(r)
        }
    }
    ui.set_storage(ModelRc::from(rows.as_slice()));
}
