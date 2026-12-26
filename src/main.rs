use rayon::prelude::*;
use std::{env, io};
use xlimpia::{
    cleanup::{self, CACHES},
    health, initialize, inventory,
};
const HELP: &str = "xlimpia audit [--quick | --local]
xlimpia status [CACHE]
xlimpia stage|restore [CACHE] [--apply]
Caches: npm pip brew go yarn. Moves require one cache and --apply.";
fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() || args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let home = initialize()?;
    if args == ["audit"] || args == ["audit", "--quick"] || args == ["audit", "--local"] {
        print!("{}", health::report());
        return if args != ["audit", "--quick"] {
            let mut report = String::new();
            eprintln!("Scanning Data volume…");
            inventory(&home, args.len() == 2, &mut report)?;
            print!("{report}");
            Ok(())
        } else {
            Ok(())
        };
    }
    let action = args[0].as_str();
    let (keys, apply) = match &args[1..] {
        [keys @ .., flag] if flag == "--apply" => (keys, true),
        keys => (keys, false),
    };
    if !matches!(action, "stage" | "restore" | "status")
        || keys.len() > 1
        || apply && (keys.is_empty() || action == "status")
        || keys
            .first()
            .is_some_and(|s| !CACHES.iter().any(|(k, _)| k == s))
    {
        return Err(io::Error::other(HELP));
    }
    if action != "status" {
        println!("Close related tools before moving. Quarantine frees zero disk space.")
    }
    let results: Vec<_> = CACHES
        .par_iter()
        .filter(|(key, _)| keys.is_empty() || keys[0] == *key)
        .map(|(key, _)| (*key, cleanup::handle(&home, action, key, apply)))
        .collect();
    let mut failed = false;
    for (key, result) in results {
        match result {
            Ok(msg) => println!("{key}  {msg}"),
            Err(err) => {
                failed = true;
                eprintln!("{key} skipped, {err}")
            }
        }
    }
    if failed {
        return Err(io::Error::other("some operations skipped"));
    }
    Ok(())
}
