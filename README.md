# Xlimpia for macOS

The Rust CLI and Slint desktop app share a Rust scanner, health checks and reversible cache moves. The CLI builds independently with libc and Rayon. It calls built-in macOS utilities directly for system status.

## Install

Use a regular macOS account with current stable Rust and Xcode Command Line Tools. Run from the project folder. The first build downloads Cargo dependencies.

```sh
./install.sh
open "$HOME/Applications/Xlimpia.app"
xlimpia audit --quick
```

Use `./install.sh cli` or `./install.sh desktop` for one interface. The CLI lives in `~/.cargo/bin`. If that directory is outside your PATH, use `"$HOME/.cargo/bin/xlimpia"`. The app is signed locally for this Mac. It has no Apple Developer ID or notarization. For upgrades, quit Xlimpia and move the previous app and CLI aside before reinstalling. Run without sudo.

## Desktop

### Smart Scan

The home tab scans five developer cache locations in parallel at launch. **Scan again** repeats the scan and selects all eligible nonempty caches. Empty, quarantined, inaccessible or incompletely measured caches are excluded. Clear individual checkboxes or use Select all to change the selection. The estimated total updates before confirmation.

Choose **Clean selected** to review paths and sizes. Close related apps and check that packages are available for download before confirming **Move to Trash**. Xlimpia checks each cache again and skips changed or unavailable items. No projects, personal documents or arbitrary folder selections are included. The estimate reflects allocated blocks. Actual savings depend on APFS sharing, snapshots and cache regeneration. Moving to Trash alone does not reclaim the space.

**Undo cleanup** restores the last recoverable batch in the current session. It refuses to overwrite a recreated cache. If you quit or clean again, use Finder to recover earlier items from Trash. Xlimpia never empties Trash.

### Other tabs

- **Caches** measures supported folders at launch. Select Quarantine or Restore and review the confirmation. Adjust row density and size bars in View options.
- **System health** runs the same checks as the quick CLI report. Refresh for a new reading.
- **Disk usage** runs the local scan on demand. Select Include cloud folders for the broader scan. Select a folder to browse it. Select Home to start browsing without a scan. Up opens the parent folder and Overview returns to scan results. Subfolders show recursive allocated sizes as they finish scanning. A ~ marks partial results, and Unavailable means the folder could not be measured. Refresh recalculates sizes. Bars compare folders within each group or browser page. Nested totals overlap.
- **File actions** are in the ••• menu beside each item. Open a file in its default app, show it in Finder, or select Move to Trash. Check the path and confirm. Moving a folder includes its contents. Changes in synced folders may propagate to other devices. Restore items from macOS Trash before emptying it. Xlimpia never empties Trash.
- **Trash protection** limits moves to your own files and folders on the home volume under your home directory. System locations, links, standard home folder roots, Trash and the quarantine directory are protected. After a move, run Scan disk again for new totals.

## Disk usage

Sort the overview by name or size. Its groups can show locations, size ranges, or a flat list. Within a folder, sort by name, size, type or modification date, and group by type or size range. Ordering is applied before pagination. Sorting or grouping by size waits for recursive measurements across the whole folder. Unavailable sizes sort last.

Choose **Analyze disk** to scan the startup Data volume, including when browsing a subfolder. **Save report** writes a private text file to Downloads. Reports include paths. Review before sharing.

- Review available space (flagged below 10%), SMART status, scan coverage, large downloads (500 MiB or more), and large build or dependency folders (1 GiB or more among the top scan results).
- **Fix…** is offered for eligible developer caches of at least 100 MiB and unfinished .part or .crdownload files older than 30 days at the top of Downloads. Close related apps and confirm the individual path. The fix uses macOS Trash. Finder can recover items until Trash is emptied. Space is still occupied while items are in Trash.
- Xlimpia does not repair filesystems, empty Trash, or change permissions. Scan results can be incomplete. Run again after changes.

## Terminal

```sh
xlimpia audit --quick
xlimpia audit --local
xlimpia audit
xlimpia stage
xlimpia status
```

## Coverage

- `audit --quick` samples disk space, memory pressure, swap, CPU, resident memory, thermal warnings, SMART, Time Machine configuration and system protection settings. A snapshot cannot detect malware or verify backup contents.
- `audit --local` adds a scan of the writable startup Data volume, skipping directories ending in `Library/Mobile Documents` and `Library/CloudStorage`. Other sync providers can still be present.
- `audit` includes those cloud folders. Metadata requests may wait on sync providers. Both scans skip other mounts, symlink targets and inaccessible folders. Review warnings for incomplete coverage. Reports can include private path and process names.
- `stage` previews eligible caches. `status` lists saved versions.

## Move and undo

Close related apps, builds and package installs. Verify backups and package availability first. A cache can contain your only offline copy. Select one of `yarn`, `go`, `npm`, `pip` or `brew`.

```sh
xlimpia stage yarn
xlimpia stage yarn --apply
xlimpia restore yarn
xlimpia restore yarn --apply
```

In the CLI, only --apply moves data. Each operation uses a same-volume exclusive rename between a fixed cache directory and `~/.xlimpia-quarantine/<key>`. No purge command exists. If a tool recreates the original directory, both versions are preserved. Close the tool and move the recreated directory to an unused name before retrying restore. The original parent must still exist.

**Quarantine frees zero bytes.** Rebuilding caches can increase disk use. Reclaiming space while retaining data requires separate storage and a verified copy before retiring local data. Projects, dependencies, media and databases are outside the cache quarantine list.

## Performance and testing

The scanner batches metadata with Darwin getattrlistbulk, reuses a buffer per worker and counts hard-linked files once per scan. The first worker to encounter a shared file accounts for its size, so attribution between directories may vary. Nested totals overlap. APFS clones and snapshots affect actual savings.

The default uses up to eight workers. To tune concurrency, run `RAYON_NUM_THREADS=4 xlimpia audit --local`. The release profile enables thin LTO and one code generation unit.

On the development Mac, an eight-worker scan of the 16.08 GiB Yarn cache took 0.88 seconds in a warm benchmark. The local scan covered 477,926 directories in 13.29 seconds. The broader scan covered 479,612 in 52.56 seconds. Both encountered 756 permission errors. Timings vary with filesystem caches, sync delays and system load.

```sh
cargo test --release --locked
cargo test --profile desktop --features desktop --test desktop --locked
cargo clippy --profile desktop --features desktop --all-targets --locked -- -D warnings
cargo fmt --check
```

Tests run moves against temporary homes and exercise restore conflicts, symlinks, permissions, hard links and invalid inputs.

The desktop integration test opens a Slint window in a logged-in graphical session. It uses a temporary home, clicks the quarantine and confirmation controls, restores a sample, checks system health and closes the test window.

### Opt-in macOS tests

```sh
XLIMPIA_SMART_PREVIEW=1 cargo test --locked --profile desktop --features desktop --test desktop
XLIMPIA_REAL_TEST=1 cargo test --locked --profile desktop --features desktop --test desktop
XLIMPIA_FIX_TEST=1 cargo test --locked --profile desktop --features desktop --test desktop
```

The preview measures live developer caches without moving them. The real-data test browses the current user's Application Support folder, checks ordering, runs analysis and saves a real report in Downloads. The fix test requires a local npm cache of at least 100 MiB on APFS. It clones that cache into a temporary home, confirms Fix through the desktop UI and restores the clone from Trash before removing the temporary fixture.
