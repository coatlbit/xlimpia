use crate::{DATA, GIB};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn run(command: &[&str]) -> String {
    let Ok(mut child) = Command::new(command[0])
        .args(&command[1..])
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return "Unavailable".into();
    };
    let start = Instant::now();
    // Drain both pipes while waiting, including on large process lists.
    let output = thread::scope(|scope| {
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let out = scope.spawn(move || std::io::read_to_string(stdout).unwrap_or_default());
        let err = scope.spawn(move || std::io::read_to_string(stderr).unwrap_or_default());
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(15) => {
                    thread::sleep(Duration::from_millis(5))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return "Unavailable".into();
                }
            }
        }
        let text = out.join().unwrap();
        if text.is_empty() {
            err.join().unwrap()
        } else {
            text
        }
    });
    output.trim().to_owned()
}
#[derive(Default)]
pub struct Snapshot {
    pub space: Option<(f64, bool)>,
    pub checks: Vec<(&'static str, String)>,
    pub processes: Vec<(&'static str, Vec<Process>)>,
}
#[derive(Clone)]
pub struct Process {
    pub cpu: f32,
    pub mib: f64,
    pub name: String,
}
fn processes(text: &str, snapshot: &mut Snapshot) {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(cpu), Some(mem)) = (
            parts.next().and_then(|x| x.parse::<f32>().ok()),
            parts.next().and_then(|x| x.parse::<u64>().ok()),
        ) {
            rows.push((cpu, mem, parts.collect::<Vec<_>>().join(" ")));
        }
    }
    for metric in ["CPU", "resident memory"] {
        if metric == "CPU" {
            rows.sort_unstable_by(|a, b| b.0.total_cmp(&a.0))
        } else {
            rows.sort_unstable_by_key(|row| std::cmp::Reverse(row.1))
        }
        snapshot.processes.push((
            metric,
            rows.iter()
                .take(5)
                .map(|(cpu, rss, name)| Process {
                    cpu: *cpu,
                    mib: *rss as f64 / 1024.,
                    name: name.clone(),
                })
                .collect(),
        ));
    }
}
pub fn snapshot() -> Snapshot {
    let mut snapshot = Snapshot::default();
    let checks: &[(&str, &[&str])] = &[
        ("macOS", &["/usr/bin/sw_vers", "-productVersion"]),
        ("Swap", &["/usr/sbin/sysctl", "-n", "vm.swapusage"]),
        (
            "Memory pressure (1 normal, 2 warning, 4 critical)",
            &[
                "/usr/sbin/sysctl",
                "-n",
                "kern.memorystatus_vm_pressure_level",
            ],
        ),
        ("Thermal", &["/usr/bin/pmset", "-g", "therm"]),
        ("FileVault", &["/usr/bin/fdesetup", "status"]),
        ("SIP", &["/usr/bin/csrutil", "status"]),
        ("Gatekeeper", &["/usr/sbin/spctl", "--status"]),
        (
            "Firewall",
            &[
                "/usr/libexec/ApplicationFirewall/socketfilterfw",
                "--getglobalstate",
            ],
        ),
        ("SMART", &["/usr/sbin/diskutil", "info", DATA]),
        ("Time Machine", &["/usr/bin/tmutil", "destinationinfo"]),
        ("Processes", &["/bin/ps", "-A", "-o", "pcpu=,rss=,ucomm="]),
    ];
    let mut stats = std::mem::MaybeUninit::uninit();
    if unsafe { libc::statfs(c"/System/Volumes/Data".as_ptr(), stats.as_mut_ptr()) } == 0 {
        let s = unsafe { stats.assume_init() };
        snapshot.space = Some((
            s.f_bavail as f64 * s.f_bsize as f64 / GIB,
            s.f_bavail < s.f_blocks / 10,
        ));
    }
    thread::scope(|scope| {
        let jobs: Vec<_> = checks
            .iter()
            .map(|(label, args)| (*label, scope.spawn(|| run(args))))
            .collect();
        for (label, job) in jobs {
            let output = job.join().unwrap();
            let value = match label {
                "Processes" => {
                    processes(&output, &mut snapshot);
                    continue;
                }
                "SMART" => output
                    .lines()
                    .find(|line| line.contains("SMART Status"))
                    .unwrap_or("Unknown")
                    .trim(),
                "Time Machine" if output.contains("Kind") => "Destination configured",
                "Time Machine" if output.contains("No destinations configured") => {
                    "No destinations configured"
                }
                "Time Machine" => "Unknown",
                _ if output.is_empty() => "Unavailable",
                _ => &output,
            };
            snapshot.checks.push((label, value.to_owned()));
        }
    });
    snapshot
}
pub fn report() -> String {
    let data = snapshot();
    let mut report = String::new();
    if let Some((space, low)) = data.space {
        line!(report, "Data volume available {space:.1} GiB");
        if low {
            line!(report, "Review disk space (under 10% available)")
        }
    }
    for (label, value) in data.checks {
        line!(report, "{label:<12} | {value}")
    }
    for (metric, rows) in data.processes {
        line!(report, "Top processes by {metric}");
        for Process { cpu, mib, name } in rows {
            line!(report, "{cpu:6.1}% {mib:7.0} MiB  {name:?}")
        }
    }
    report
}
