# Installing UpdateHub on a new machine

Two ways: **A) download a ready installer** from the [Releases page](https://github.com/rafalkaraczun/update-app/releases/latest) or **B) build it yourself**.

## A. Ready installer (GitHub Releases)

Installers are built by GitHub Actions when a version tag is pushed (`git tag v0.1.0 && git push origin v0.1.0`).
Then open the repository -> **Releases** and download:

| System | File |
|---|---|
| Windows | `UpdateHub_<version>_x64-setup.exe` (or the `.msi`) |
| macOS | `UpdateHub_<version>_*.dmg` (aarch64 = Apple Silicon, x64 = Intel) |

### Windows

**Full step-by-step guide from a fresh machine (tools, build, install, troubleshooting): [WINDOWS.md](WINDOWS.md).**

1. Double-click the `.exe`. The installer is unsigned, so SmartScreen may warn:
   **More info -> Run anyway**.
2. It installs per user; no administrator rights are needed.
3. Start "UpdateHub" from the Start menu. It lives in the system tray (close = hide to tray).
   WebView2 is built into Windows 11; on Windows 10 the installer fetches it if missing.

### macOS

**Full step-by-step guide (tools, build, install, troubleshooting): [MACOS.md](MACOS.md).**
1. Open the `.dmg` and drag UpdateHub to **Applications**.
2. The app is not signed or notarized, so Gatekeeper blocks it at first.
   Right-click the app -> **Open** -> **Open**. If that is not enough:
   System Settings -> Privacy & Security -> **Open Anyway**, or run
   `xattr -cr /Applications/UpdateHub.app`.
3. UpdateHub appears in the menu bar.

## B. Build from source

Needed on the new machine: Git, Rust (stable), Node 20+.

- **Windows:** install "Visual Studio Build Tools" with the *Desktop development with C++* workload
  (`winget install Microsoft.VisualStudio.2022.BuildTools`), then `winget install Rustlang.Rustup OpenJS.NodeJS.LTS Git.Git`.
- **macOS:** `xcode-select --install`, then `brew install rustup node` and `rustup default stable`.

Then, in a terminal:

```
git clone https://github.com/rafalkaraczun/update-app
cd update-app
cd ui && npm ci && cd ..
ui/node_modules/.bin/tauri build        # Windows: ui\node_modules\.bin\tauri.cmd build
```

Run it from the repository root. The first build takes several minutes.
Results land in `target/release/bundle/`:

- Windows: `nsis/*-setup.exe`, `msi/*.msi`
- macOS: `macos/UpdateHub.app`, `dmg/*.dmg`

Only the CLI (no GUI): `cargo build --release -p updatehub-cli`, binary `target/release/updatehub`.

## First run

1. Open the **Updates** tab -> it scans the package managers it finds (missing ones are greyed out).
   Installing winget/Homebrew/npm etc. is up to you; UpdateHub only uses what is there.
2. Default policy is `notify`: nothing is upgraded without your click. Try **Dry-run** first.
3. Optional: **Settings** -> schedule, autostart, language, theme. Automatic upgrades need the
   master switch *and* a per-adapter or per-package `auto` rule.
4. Your data (config, history, snapshots) is in `%APPDATA%\UpdateHub` (Windows) or
   `~/Library/Application Support/UpdateHub` (macOS). Delete that folder to reset.

## Uninstall

- Windows: Settings -> Apps -> UpdateHub -> Uninstall.
- macOS: drag UpdateHub from Applications to the Trash.

Optionally also remove the data folder above.

## Notes

- Operations that need administrator rights report `needs-elevation` unless UpdateHub itself was started as administrator.
- macOS support has not yet been tested on real hardware; report problems in the repository's Issues.
- Self-update is off until an update endpoint is set in Settings (see `RELEASING.md`).
