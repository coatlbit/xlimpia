#[path = "../src/bin/desktop.rs"]
mod desktop;
use slint::{ComponentHandle, Model};
use std::{fs, time::Duration};
fn click(ui: &desktop::Dashboard, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let button = PointerEventButton::Left;
    let position = slint::LogicalPosition::new(x, y);
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
}
fn capture(ui: &desktop::Dashboard, name: &str) {
    let screen = ui.window().take_snapshot().unwrap();
    let file = fs::File::create(format!("target/{name}.png")).unwrap();
    let mut png = png::Encoder::new(file, screen.width(), screen.height());
    png.set_color(png::ColorType::Rgba);
    png.write_header()
        .unwrap()
        .write_image_data(screen.as_bytes())
        .unwrap();
}
fn main() {
    if std::env::var_os("XLIMPIA_SMART_PREVIEW").is_some() {
        return smart_preview();
    }
    if std::env::var_os("XLIMPIA_FIX_TEST").is_some() {
        return real_fix();
    }
    if std::env::var_os("XLIMPIA_REAL_TEST").is_some() {
        return real_mac();
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    for (_, path) in xlimpia::cleanup::CACHES {
        fs::create_dir_all(home.join(path)).unwrap();
    }
    fs::create_dir_all(home.join("Users/Creative work")).unwrap();
    fs::create_dir_all(home.join("Users/Creative work/Assets")).unwrap();
    let asset = home.join("Users/Creative work/Assets/sample.bin");
    fs::write(&asset, vec![9; 131072]).unwrap();
    fs::write(home.join("Users/Project notes.txt"), b"test").unwrap();
    let sample = home.join(".npm/_cacache/sample");
    fs::write(&sample, vec![1; 131072]).unwrap();
    let untouched = home.join("Library/Caches/go-build/keep");
    fs::write(&untouched, vec![2; 65536]).unwrap();
    let ui = desktop::window(home.clone()).unwrap();
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    let mut step = 0;
    let start = std::time::Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(250),
        move || {
            assert!(start.elapsed() < Duration::from_secs(45));
            let ui = weak.unwrap();
            if ui.get_busy() {
                return;
            }
            if ui.get_files().iter().any(|r| r.value == "Measuring…") {
                return;
            }
            match step {
                0 => {
                    assert_eq!(ui.get_caches().row_count(), 5);
                    assert_eq!(ui.get_page(), 4);
                    assert_eq!(ui.get_selected_count(), 2);
                    assert_eq!(ui.get_estimate(), "192.0 KiB");
                    capture(&ui, "smart-test");
                    click(&ui, 41., 208.);
                }
                30 => {
                    assert_eq!(ui.get_selected_count(), 0);
                    assert_eq!(ui.get_estimate(), "0 B");
                    click(&ui, 760., 585.);
                    assert!(!ui.get_review());
                    click(&ui, 41., 208.);
                }
                31 => {
                    assert_eq!(ui.get_selected_count(), 2);
                    click(&ui, 43., 320.);
                }
                20 => {
                    assert_eq!(ui.get_selected_count(), 1);
                    assert_eq!(ui.get_estimate(), "128.0 KiB");
                    click(&ui, 760., 585.);
                }
                21 => {
                    assert!(ui.get_review());
                    capture(&ui, "smart-confirm");
                    click(&ui, 542., 469.);
                }
                22 => {
                    assert!(!ui.get_review() && sample.exists());
                    click(&ui, 760., 585.);
                }
                23 => {
                    assert!(ui.get_review());
                    click(&ui, 625., 469.);
                }
                24 => {
                    assert!(!sample.exists(), "{}", ui.get_scan_status());
                    assert!(ui.get_can_undo());
                    assert_eq!(fs::read(&untouched).unwrap(), vec![2; 65536]);
                    assert_eq!(ui.get_selected_count(), 0);
                    ui.invoke_undo_clean();
                }
                25 => {
                    assert_eq!(fs::read(&sample).unwrap(), vec![1; 131072]);
                    assert!(!ui.get_can_undo());
                    ui.set_page(0);
                }
                26 => {
                    capture(&ui, "desktop-test");
                    click(&ui, 780., 245.);
                }
                10 => {
                    assert!(sample.exists());
                    click(&ui, 610., 425.);
                }
                1 => {
                    assert!(home.join(".xlimpia-quarantine/npm/sample").exists());
                    assert!(ui.get_caches().iter().any(|r| r.saved && r.key == "npm"));
                    ui.invoke_move_cache("npm".into(), true);
                }
                2 => {
                    assert_eq!(fs::read(&sample).unwrap(), vec![1; 131072]);
                    ui.set_page(1);
                    ui.invoke_refresh(1);
                }
                3 => {
                    assert!(ui.get_health().iter().any(|r| r.label == "Firewall"));
                    capture(&ui, "health-test");
                    let data = xlimpia::DiskReport {
                        directories: 12,
                        seconds: 0.5,
                        denied: 1,
                        warnings: 0,
                        groups: ["Data volume", "Home"]
                            .into_iter()
                            .map(|name| xlimpia::FolderGroup {
                                directory: home.clone(),
                                name,
                                entries: [
                                    "Users",
                                    "System",
                                    "opt",
                                    "private",
                                    "Library",
                                    "Applications",
                                    "usr",
                                    "Downloads",
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(i, p)| (140_000_000_000u64 >> i, p.into()))
                                .collect(),
                            })
                            .collect(),
                    };
                    ui.set_original(desktop::results::disk(data, &home));
                    ui.invoke_arrange();
                    ui.set_summary("12 folders  ·  0.5 s  ·  1 permission error".into());
                    ui.set_page(2);
                }
                4 => {
                    capture(&ui, "disk-test");
                    click(&ui, 105., 326.);
                }
                5 => {
                    assert!(
                        ui.get_location().ends_with("/Users"),
                        "{}",
                        ui.get_summary()
                    );
                    assert_eq!(ui.get_files().row_count(), 2);
                    let folder = ui.get_files().row_data(0).unwrap();
                    assert_eq!(folder.value, "128.0 KiB");
                    assert_eq!(folder.fraction, 1.);
                    capture(&ui, "browser-test");
                    let file = ui.get_files().row_data(1).unwrap();
                    assert!(file.trashable && !file.folder);
                    click(&ui, 814., 332.);
                }
                11 => {
                    capture(&ui, "menu-test");
                    click(&ui, 730., 458.);
                }
                6 => {
                    assert!(ui.get_pending().path.ends_with("Project notes.txt"));
                    capture(&ui, "confirm-test");
                    click(&ui, 540., 432.);
                }
                7 => {
                    assert!(ui.get_pending().path.is_empty());
                    assert!(home.join("Users/Project notes.txt").exists());
                    click(&ui, 95., 292.);
                }
                8 => {
                    assert!(ui.get_location().ends_with("Creative work"));
                    assert_eq!(ui.get_files().row_data(0).unwrap().value, "128.0 KiB");
                    fs::write(&asset, vec![8; 262144]).unwrap();
                    ui.invoke_file_action("reload".into(), Default::default());
                }
                12 => {
                    assert_eq!(ui.get_files().row_data(0).unwrap().value, "256.0 KiB");
                    ui.invoke_file_action("up".into(), Default::default());
                }
                9 => {
                    assert!(ui.get_location().ends_with("/Users"));
                    ui.invoke_file_action("overview".into(), Default::default());
                    assert!(ui.get_location().is_empty());
                    assert_eq!(ui.get_storage().row_count(), 18);
                    println!("Desktop render, quarantine, restore and health checks passed");
                    slint::quit_event_loop().unwrap();
                }
                _ => unreachable!(),
            }
            step = match step {
                0 => 30,
                30 => 31,
                31 => 20,
                26 => 10,
                10 => 1,
                5 => 11,
                11 => 6,
                8 => 12,
                12 => 9,
                n => n + 1,
            };
        },
    );
    ui.run().unwrap();
    assert_eq!(ui.get_storage().row_count(), 18);
}

// Explicit opt-in. This path never dispatches file-changing actions.
fn real_mac() {
    let home = xlimpia::initialize().unwrap();
    let ui = desktop::window(home).unwrap();
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    let mut step = 0;
    let start = std::time::Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(350),
        move || {
            assert!(start.elapsed() < Duration::from_secs(240));
            let ui = weak.unwrap();
            if ui.get_busy() {
                return;
            }
            match step {
                0 => {
                    ui.set_page(2);
                    ui.invoke_file_action("home".into(), Default::default())
                }
                1 | 2 => {
                    let name = if step == 1 {
                        "Library"
                    } else {
                        "Application Support"
                    };
                    let row = ui.get_files().iter().find(|r| r.label == name).unwrap();
                    ui.invoke_file_action("open".into(), row);
                }
                3 => {
                    assert!(ui.get_location().ends_with("Application Support"));
                    ui.set_sort_key(1);
                    ui.set_descending(true);
                    ui.set_group_key(1);
                    ui.invoke_file_action("order".into(), Default::default());
                }
                4 => {
                    let model = ui.get_files();
                    assert!(model.iter().any(|r| r.heading));
                    let sizes: Vec<_> = model
                        .iter()
                        .filter(|r| r.folder && r.fraction >= 0.)
                        .map(|r| r.fraction)
                        .collect();
                    assert!(sizes.len() > 1 && sizes.windows(2).all(|pair| pair[0] >= pair[1]));
                    println!(
                        "Real browser results: {}, {} measured folders",
                        ui.get_summary(),
                        sizes.len()
                    );
                    capture(&ui, "real-browser");
                    ui.invoke_analyze("run".into());
                }
                _ => {
                    assert!(
                        ui.get_findings().iter().any(|r| r.label == "Scan coverage"),
                        "{}",
                        ui.get_analysis_status()
                    );
                    for row in ui.get_findings().iter() {
                        println!(
                            "{} {} {}",
                            row.label,
                            row.value,
                            if row.label == "Scan coverage" {
                                row.secondary.as_str()
                            } else {
                                ""
                            }
                        );
                    }
                    capture(&ui, "real-report");
                    ui.invoke_analyze("save".into());
                    println!("{}", ui.get_analysis_status());
                    assert!(ui.get_analysis_status().starts_with("Saved "));
                    slint::quit_event_loop().unwrap();
                }
            }
            step += 1;
        },
    );
    ui.run().unwrap();
    assert!(!ui.get_findings().iter().collect::<Vec<_>>().is_empty());
}

// Exercise Fix against an isolated copy. The original cache remains read-only.
fn real_fix() {
    let source = std::env::home_dir().unwrap().join(".npm/_cacache");
    assert!(source.symlink_metadata().unwrap().is_dir());
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let cache = home.join(".npm/_cacache");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    assert!(
        std::process::Command::new("/bin/cp")
            .args(["-cR"])
            .arg(&source)
            .arg(&cache)
            .status()
            .unwrap()
            .success()
    );
    use std::os::unix::fs::MetadataExt;
    let dev = cache.metadata().unwrap().dev();
    let bytes = xlimpia::folder_size(&cache, dev, true, Default::default()).unwrap();
    assert!(!bytes.1);
    let report = xlimpia::DiskReport {
        directories: 1,
        seconds: 0.,
        denied: 0,
        warnings: 0,
        groups: vec![xlimpia::FolderGroup {
            directory: home.clone(),
            name: "Eligible caches",
            entries: vec![(bytes.0, "npm".into())],
        }],
    };
    let ui = desktop::window(home.clone()).unwrap();
    let items = desktop::analysis::inspect(&home, &report);
    ui.set_findings(desktop::analysis::model(&home, items));
    ui.set_page(3);
    let weak = ui.as_weak();
    let mut step = 0;
    let timer = slint::Timer::default();
    let start = std::time::Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(400),
        move || {
            assert!(start.elapsed() < Duration::from_secs(40));
            let ui = weak.unwrap();
            if ui.get_busy() {
                return;
            }
            match step {
                0 => {
                    let row = ui.get_findings().row_data(2).unwrap();
                    assert!(row.trashable && row.path == cache.to_str().unwrap());
                    click(&ui, 790., 348.);
                }
                1 => {
                    assert_eq!(ui.get_pending().path, cache.to_str().unwrap());
                    capture(&ui, "fix-confirm");
                    click(&ui, 635., 432.);
                }
                _ => {
                    let row = ui.get_findings().row_data(2).unwrap();
                    assert!(!cache.exists(), "{}", ui.get_analysis_status());
                    assert!(!row.trashable);
                    let moved = std::path::Path::new(row.path.as_str());
                    assert!(moved.is_dir());
                    fs::rename(moved, &cache).unwrap();
                    assert_eq!(
                        xlimpia::folder_size(&cache, dev, true, Default::default()).unwrap(),
                        bytes
                    );
                    assert!(source.is_dir());
                    println!(
                        "Confirmed Trash and restore of copied npm cache, {} bytes",
                        bytes.0
                    );
                    slint::quit_event_loop().unwrap();
                }
            }
            step += 1;
        },
    );
    ui.run().unwrap();
    assert!(ui.get_analysis_status().starts_with("Moved to Trash"));
}

fn smart_preview() {
    let home = xlimpia::initialize().unwrap();
    let start = std::time::Instant::now();
    let ui = desktop::window(home).unwrap();
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    let mut settled = false;
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(250),
        move || {
            let ui = weak.unwrap();
            if ui.get_busy() {
                return;
            }
            if !settled {
                settled = true;
                return;
            }
            println!(
                "Scan and render in {:.2}s · {} selected · {}",
                start.elapsed().as_secs_f64(),
                ui.get_selected_count(),
                ui.get_estimate()
            );
            if !ui.get_review() && ui.get_selected_count() > 0 {
                capture(&ui, "smart-live");
                ui.set_review(true);
            } else {
                capture(&ui, "smart-live-confirm");
                ui.set_review(false);
                slint::quit_event_loop().unwrap();
            }
        },
    );
    ui.run().unwrap();
}
