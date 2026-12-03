# UpdateHub

Detects installed apps and dev packages, checks whether they are up to date, and
updates them according to your policies. Windows + macOS, built with Tauri 2
(Rust core, React + TypeScript UI).

**Installing on a new machine, step by step: [Windows](WINDOWS.md) · [macOS](MACOS.md). Short overview: [INSTALL.md](INSTALL.md).**

## Status

All five planned stages are implemented. Implemented: **unused-apps report, per-operation rollback, installers, release workflow, optional self-update**, **project scanner + vulnerability audit (read-only)**, core, adapters **winget, Chocolatey, Scoop, PowerShell Gallery
modules, Homebrew, Mac App Store (mas), npm and pnpm (global), pipx, uv tool, rustup, cargo install,
conda/mamba (base), .NET tools, Ruby gems, Composer (global)**, update table, manual update with dry-run preview, audit log (SQLite),
CSV/JSON export, PL/EN UI, light/dark theme, CLI, **scheduler (interval + at start),
service window, battery / metered-connection gates, tray / menu-bar icon with update
counter, native notifications, autostart, running-app detection**.
Not yet: remaining adapters from the spec (pnpm/yarn, Node/Python version managers, Go,
Composer, SDKMAN, Windows Update / softwareupdate / .app info), on-demand elevation, a pass of the
unverified parts on real macOS / real tools (see RELEASING.md and "Test fixtures"). See "Known limitations".

## Requirements

- Rust (stable) and, on Windows, MSVC Build Tools; Node 20+.
- WebView2 on Windows (built in on Windows 11).
- The package managers themselves are optional. A missing one is shown greyed out.

## Run

```
cd ui && npm install
ui/node_modules/.bin/tauri dev   # GUI, from the repository root
cargo run -p updatehub-cli -- check
cargo test -p updatehub-core -p updatehub-cli
```

CLI: `updatehub check [--json]`, `updatehub upgrade --safe [--dry-run]`,
`updatehub upgrade <adapter:id> [--dry-run]`, `updatehub auto [--dry-run]` (one scheduler cycle,
for Task Scheduler / launchd), `updatehub history [--csv]`.
Nothing is upgraded without an explicit command.

Config and data live in `%APPDATA%\UpdateHub` / `~/Library/Application Support/UpdateHub`
(`config.toml`, `history.db`, `snapshots/`). Set `UPDATEHUB_DATA_DIR` to use a different folder
(useful for trying things out without touching your real history).

## Your data across new versions

History, version register, settings and snapshots live in the data folder (`%APPDATA%\UpdateHub`,
`~/Library/Application Support/UpdateHub`), separate from the program. Installing a new version over the old
one, or uninstalling and installing again, keeps them. Do not delete that folder.

Before a new build opens the database for the first time (and otherwise once a week) UpdateHub copies
`history.db` and `config.toml` to `backups/backup-<date-time>/` inside the data folder; the 10 newest copies
are kept. To restore: quit UpdateHub, copy the two files from a backup over the ones in the data folder
(delete `history.db-journal`, `-wal` or `-shm` files there if present), start the app.

The copies are on the same disk. To survive a disk failure or a new computer, copy the data folder elsewhere.

## Scheduling and automatic upgrades

Settings tab. Three independent layers must all agree before anything upgrades by itself:
1. master switch "Enable automatic updates" (off by default);
2. policy `auto` for that source/package (default is `notify`; majors need `allow_major`);
3. gates: service window (may cross midnight), not on battery, not on a metered connection.

Running applications are skipped (never closed or killed); a manual "run anyway" override
exists in the confirm dialog, the scheduler never uses it. Closing the window keeps the app
in the tray; "Quit" is in the tray menu. Autostart uses the OS login mechanism (registry Run
key on Windows, LaunchAgent on macOS) and starts minimised.

## Version register

Tab "Version register" / `updatehub software`: everything installed with its version, **including past
versions** and the period they were seen. When a vulnerability is announced:

```
updatehub software --scan                         # take a snapshot now
updatehub software xz --from 5.6.0 --below 5.6.2  # was an affected version ever here?
updatehub software --csv > register.csv
```

- Sources: installed programs / `.app` bundles, the operating system version, every available package
  manager, VS Code extensions, and `pip list` of the Python found on PATH.
- The app scans once a day, after upgrades and after scheduled checks (CLI: `--scan` or `updatehub auto`).
- History starts at the first scan. A version that came and went between two scans is not seen.
- Project dependencies and virtual environments are not recorded (see the Projects tab for those).
- A version that cannot be compared reliably is listed as "check manually" rather than hidden.
- A failed scan of a source leaves its history unchanged. Everything stays in the local `history.db`.

## Unused applications

Tab "Unused" / `updatehub unused [--days N]`: apps that have not been opened for a year (adjustable).
**UpdateHub only reports.** It never uninstalls anything: for each app it shows the command you can
copy (`winget uninstall --id …`, `brew uninstall --cask …`, or the registry uninstall string) and a
"Keep" button that hides the app from future reports.

- Windows evidence: the per-user *UserAssist* registry data (launches from Explorer, Start, shortcuts),
  matched to installed programs by install folder, icon path or name. macOS: Spotlight's last-used date.
- Three groups, by confidence: **not opened for a long time** (there is a last-launch date),
  **no launch evidence** (lower confidence: may run in the background or be started in other ways),
  and **terminal / developer tools** (Python, Node, Git, ...: launches from a terminal leave no trace,
  so they can't be judged). Components (redistributables, runtimes, SDKs, updates, drivers) are skipped,
  and recently installed apps are not flagged.
- Windows only records launches since the profile was created and cleaners can wipe it, so "no evidence"
  is not "unused". macOS needs Spotlight indexing on. The macOS path is fixture-tested only.

## Rollback

History tab: **Roll back** puts one package back to the version it had before that upgrade
(`updatehub rollback <operation-id> [--dry-run]`). It previews the exact commands, takes a snapshot
first, verifies the installed version afterwards, and logs the rollback. Supported where the manager
can reinstall a version reliably: npm, pipx, uv tool, cargo install, gems, Chocolatey (needs an
elevated process) and PowerShell modules. For winget, Homebrew, Scoop, mas, rustup, conda and
.NET tools the snapshot is a record only and the button is not offered. An upgrade can be rolled
back once.

## Installers and releases

See [RELEASING.md](RELEASING.md): local `tauri build`, CI release workflow, code signing, and the
(off by default) self-update.

## Projects (read-only report)

Add project folders in the Projects tab (or `updatehub scan <path>`). UpdateHub finds `package.json`,
`requirements*.txt`, `pyproject.toml` and `Cargo.toml` (up to 4 levels deep; skips `node_modules`,
`target`, venvs, hidden folders) and reports outdated dependencies and known vulnerabilities.

- **It never modifies a project.** Files are only read; the commands used are read-only queries
  (`npm outdated`, `npm audit`, `pip index versions`, `cargo search`, `pip-audit`). There is no
  upgrade function for projects at all. A test snapshots every file before and after a scan and
  checks that no mutating command is executed.
- Audit sources are separate switches. **Package-manager tools** (`npm audit`, `pip-audit` if
  installed) are on by default. **OSV.dev** is **off by default**; when enabled it receives only
  name, version and ecosystem of each package (via `curl`, nothing else is sent).
- npm: needs `package-lock.json` or `node_modules` for installed versions and for `npm audit`.
  Python: only `==` pins are checked (unpinned entries are counted and reported). Rust: versions
  come from `Cargo.lock`; vulnerability data for Rust comes from OSV.dev only.
- Latest versions for Python and Rust are looked up per dependency (first 60 per project).

## Adapters

| Adapter | OS | Notes |
|---|---|---|
| winget | Win | table parser; Store (msstore) rows are info only |
| Chocolatey | Win | machine-wide: needs an elevated process (see below) |
| Scoop | Win | `scoop status` / `scoop export`; held packages skipped |
| PowerShell modules | Win | PowerShellGet via Windows PowerShell 5.1; greyed out if PowerShellGet does not load |
| Homebrew | macOS | formulae + casks, pinned skipped |
| Mac App Store | macOS | `mas outdated` |
| npm global, pnpm global, pipx, uv tool | both | pip only inside tool venvs |
| Composer (global) | both | `composer global outdated --direct` |
| rustup | both | toolchains + rustup itself, **manual only, never auto** |
| cargo install | both | needs the `cargo-update` subcommand, otherwise greyed out |
| conda / mamba | both | **base environment only**; python in base is never auto |
| .NET tools | both | per-tool `dotnet tool search --exact-match` |
| Ruby gems | both | greyed out when Ruby is OS-managed (e.g. macOS system Ruby) |

Admin rights: adapters that need them (Chocolatey, machine-wide PowerShell modules) are listed,
but their upgrades are reported as `needs-elevation` unless you started UpdateHub elevated
yourself. The app never asks for or stores a password; an on-demand elevation flow is planned.

## Safety model

- Everything defaults to policy `notify`. `auto` is opt-in (per source or per package),
  and `auto` never applies major / unrecognised-version jumps unless `allow_major` is set.
- Only `policy::authorize_*` can create an `Authorization`; the engine runs no
  upgrade without one. Pinned and information-only (Microsoft Store) packages are refused.
- Every real upgrade is previewed first: the confirm dialog shows the exact commands.
- A snapshot is taken before each series; if it fails, that source's upgrades are aborted.
- No admin rights by default. winget `--ignore-security-hash` is never used.
- Python: pip is only ever run inside pipx / uv tool environments, never on system Python.
- Every command is logged (time, command line, exit code, stdout, stderr).

## Adding an adapter

1. Create `crates/updatehub-core/src/adapters/<name>.rs` implementing `PackageAdapter`
   (parsers as pure functions; commands built through `CommandSpec`).
2. Register it in `adapters::all()`.
3. Add fixtures under `tests/fixtures/<name>/` and parser tests in `tests/parsers.rs`.

No change to the core is needed.

## Test fixtures

Fixtures named `*_real*` were captured from real tools (winget, npm, Chocolatey, rustup).
Fixtures named `*_synthetic*` (Scoop, mas, PowerShell modules, cargo-update, conda, .NET
tools, gems, plus the Homebrew/pipx/uv ones) follow each tool's documented output format and
have **not** yet been verified against a real installation.

## Known limitations

- Homebrew and macOS code paths are tested on fixtures only; they get real runs on
  `macos-latest` in CI and need a manual pass on Apple Silicon.
- winget table parsing is position-based. Names with wide (CJK) characters can
  misalign columns. The planned fix is the `Microsoft.WinGet.Client` PowerShell module.
- winget `upgrade` skips packages that need explicit targeting (second table) and
  pins; they are not listed.
- Rollback is per package and only for the managers listed above; there is no whole-snapshot restore.
- Elevation flow (UAC / macOS auth dialog) is not implemented: operations that need it
  are reported as `needs-elevation` instead of being run.
- Running-app detection is heuristic (package id / name vs process name and file description).
  It can miss apps whose process name differs (e.g. Node.js vs `node`). It is not applied to
  npm/pipx/uv.
- Metered-connection detection exists on Windows only; on macOS (and when the OS gives no
  signal) it is treated as "not metered". Battery: `pmset` on macOS, WMI on Windows.
- Autostart uses the login Run key / LaunchAgent rather than Task Scheduler.
- Notifications are fired from an unpackaged dev build under a generic app identity; check
  the look on a packaged build in Stage 5.
- Version change type is heuristic (numeric prefix); unrecognised schemes count as major.
