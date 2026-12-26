use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    process::Command,
};
struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    cache: PathBuf,
    vault: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let cache = home.join(".npm/_cacache");
        let vault = home.join(".xlimpia-quarantine");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("sample"), b"keep\0").unwrap();
        Self {
            _tmp: tmp,
            home,
            cache,
            vault,
        }
    }
    fn run(&self, args: &str, success: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_xlimpia"))
            .env("HOME", &self.home)
            .args(args.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
}
#[test]
fn preview_and_round_trip() {
    let f = Fixture::new();
    let inode = f.cache.metadata().unwrap().ino();
    symlink(&f.home, f.cache.join("loop")).unwrap();
    assert!(f.run("stage npm", true).contains("0 scan warnings"));
    assert!(!f.vault.exists());
    f.run("stage npm --apply", true);
    assert!(!f.cache.exists());
    assert!(f.run("status npm", true).contains("quarantined"));
    f.run("restore npm", true);
    assert!(f.vault.join("npm").is_dir());
    f.run("restore npm --apply", true);
    assert_eq!(f.cache.metadata().unwrap().ino(), inode);
    assert_eq!(fs::read(f.cache.join("sample")).unwrap(), b"keep\0");
    assert!(f.cache.join("loop").is_symlink());
}
#[test]
fn occupied_restore() {
    let f = Fixture::new();
    f.run("stage npm --apply", true);
    fs::create_dir(&f.cache).unwrap();
    f.run("restore npm --apply", false);
    f.run("stage npm --apply", false);
    assert!(f.cache.is_dir() && f.vault.join("npm/sample").exists());
}
#[test]
fn parent_symlink() {
    let f = Fixture::new();
    let parent = f.cache.parent().unwrap();
    let other = f.home.join("other");
    fs::rename(parent, &other).unwrap();
    symlink(other, parent).unwrap();
    f.run("stage npm --apply", false);
    assert!(!f.vault.exists());
}
#[test]
fn vault_symlink() {
    let f = Fixture::new();
    symlink(&f.home, &f.vault).unwrap();
    f.run("stage npm --apply", false);
    assert!(f.cache.exists());
}
#[test]
fn permissions() {
    let f = Fixture::new();
    fs::set_permissions(&f.cache, fs::Permissions::from_mode(0o777)).unwrap();
    f.run("stage npm --apply", false);
    assert!(!f.vault.exists());
}
#[test]
fn invalid_actions() {
    let f = Fixture::new();
    for args in [
        "stage --apply",
        "stage ../project --apply",
        "status npm --apply",
        "restore npm --apply",
        "purge npm",
        "stage npm yarn --apply",
    ] {
        f.run(args, false);
    }
    assert!(!f.vault.exists());
}
