# UpdateHub on Windows: exact steps from a fresh machine

Everything below is meant to be copy-pasted into **PowerShell** (Start menu -> type "PowerShell" -> open),
one block at a time. Lines starting with `#` are comments, you do not type them.
You do **not** need to run PowerShell as administrator; Windows will ask for permission (UAC) when an
installer needs it.

## Quick way: ready installer (no tools needed)

Download **[UpdateHub_0.1.0_x64-setup.exe](https://github.com/rafalkaraczun/update-app/releases/download/v0.1.0/UpdateHub_0.1.0_x64-setup.exe)**
(or pick a file on the [Releases page](https://github.com/rafalkaraczun/update-app/releases/latest)), then continue at [step 4](#4-install-and-open-it).

## Building it yourself

Steps 1-3 are only needed to build from source. On a fresh machine expect 30-60 minutes, mostly
downloading and compiling, and about 15 GB of free disk space to be comfortable.

Supported: Windows 11 and Windows 10 (64-bit).

---

## 1. Install the build tools (once)

### 1a. Check winget

```powershell
winget --version
```

It prints a version on Windows 11. If the command is not found (some Windows 10 machines), install
**App Installer** from the Microsoft Store, then open a new PowerShell window.

### 1b. Git, Node.js and Rust

```powershell
winget install --id Git.Git --exact
winget install --id OpenJS.NodeJS.LTS --exact
winget install --id Rustlang.Rustup --exact
```

### 1c. Microsoft C++ build tools (needed by Rust)

This is the big download (several GB):

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

If Build Tools or Visual Studio are already installed, open **Visual Studio Installer** -> **Modify** and
make sure **Desktop development with C++** is ticked.

### 1d. WebView2 (Windows 10 only)

Windows 11 already has it. On Windows 10:

```powershell
winget install --id Microsoft.EdgeWebView2Runtime --exact
```

("Already installed" is fine.)

### 1e. Restart and check

**Close PowerShell and open a new window** (restart the PC if the installers ask), then:

```powershell
git --version
node --version      # must be v20 or newer
rustup default stable-msvc
cargo --version
```

All of them must print a version.

---

## 2. Download the code

```powershell
cd $HOME
git clone https://github.com/rafalkaraczun/update-app.git
cd update-app
```

(If the repository is private, a browser window opens so you can sign in to GitHub.)

---

## 3. Build the app

Run these from the `update-app` folder:

```powershell
cd ui
npm.cmd ci
cd ..
.\ui\node_modules\.bin\tauri.cmd build
```

Write `npm.cmd`, not just `npm`: a fresh Windows blocks PowerShell scripts, and plain `npm` then fails with
"running scripts is disabled on this system".

The first build takes a while. At the end it lists the finished bundles:

| What | Where |
|---|---|
| Installer (recommended) | `target\release\bundle\nsis\UpdateHub_0.1.0_x64-setup.exe` |
| MSI installer | `target\release\bundle\msi\UpdateHub_0.1.0_x64_en-US.msi` |

The `-setup.exe` file also works on other Windows PCs: copy it there, no build tools needed.

---

## 4. Install and open it

Double-click the downloaded `-setup.exe`. If you built it yourself:

```powershell
.\target\release\bundle\nsis\UpdateHub_0.1.0_x64-setup.exe
```

 The installer is **not signed**, so SmartScreen may warn:
**More info -> Run anyway**. It installs for your user only.

Start **UpdateHub** from the Start menu. It lives in the **system tray** (next to the clock, possibly behind
the `^` arrow). Closing the window only hides it; to quit, right-click the tray icon -> **Quit**.

---

## 5. First use

1. **Updates** tab -> **Check**. winget and any other tools you have (Chocolatey, Scoop, npm, pipx, ...) are
   listed; missing ones are greyed out. You do not need to install them.
2. The default policy for every package is **notify**: nothing is upgraded unless you click **Update**.
3. Click **Update** on one harmless package. First you see a **dry-run preview** with the exact command;
   confirm to run it. The result is in **History** and **Logs**.
4. **Installed** tab -> **Load** lists installed programs with last-used date and size. **Unused** shows apps
   not opened for a year. UpdateHub never removes anything; you do it yourself.
5. **Version register** tab -> **Scan now** records everything installed with its version and keeps old
   versions, so you can later check whether you had a vulnerable one. Do this early: history starts with
   the first scan.
6. Optional: **Settings** -> language, theme, schedule, notifications, start with Windows.

Updates that need administrator rights are reported as `needs-elevation`. UpdateHub runs them only if you
started it yourself with **Run as administrator**.

Where your data lives: `%APPDATA%\UpdateHub\` (settings, history, version register, snapshots).

---

## 6. Optional: only the command line tool

No window, no tray icon, same engine (steps 1-2 are still needed):

```powershell
cargo build --release -p updatehub-cli
.\target\release\updatehub.exe check
.\target\release\updatehub.exe inventory --unmanaged
.\target\release\updatehub.exe software --scan
.\target\release\updatehub.exe upgrade --safe --dry-run
```

## 7. Optional: run from source while developing

```powershell
cd ui; npm.cmd ci; cd ..
.\ui\node_modules\.bin\tauri.cmd dev
```

Tests: `cargo test --workspace`.

---

## Updating UpdateHub itself

Quit the app from the tray first, then:

```powershell
cd $HOME\update-app
git pull
cd ui; npm.cmd ci; cd ..
.\ui\node_modules\.bin\tauri.cmd build
.\target\release\bundle\nsis\UpdateHub_0.1.0_x64-setup.exe
```

Your settings, history and version register are kept (they live in `%APPDATA%\UpdateHub`, and a backup copy
is made automatically before the new version first uses them). You can simply install over the old version.

## Uninstall

1. If you enabled autostart, turn it off in **Settings** first.
2. Quit from the tray, then Windows **Settings** -> **Apps** -> **Installed apps** -> UpdateHub -> **Uninstall**.
3. Optionally delete `%APPDATA%\UpdateHub\` (this also deletes your version history).

To free disk space after building, delete the `target` folder inside `update-app` (it is several GB).
Copy the installer elsewhere first if you want to keep it.

---

## Troubleshooting

| Problem | Fix |
|---|---|
| `git`, `node` or `cargo` is "not recognized" | Close PowerShell and open a new window; if it persists, restart the PC. |
| `npm : ... running scripts is disabled on this system` | Use `npm.cmd` instead of `npm`. |
| `linker 'link.exe' not found` or `msvc ... not found` | The C++ build tools are missing: repeat step 1c, then open a new window. |
| `npm.cmd ci` complains about the Node version | `winget upgrade --id OpenJS.NodeJS.LTS --exact`, then check `node --version`. |
| `tauri.cmd` is not found | Run it from the `update-app` folder, after `npm.cmd ci`. |
| The MSI step fails (`light.exe`) | Build only the setup file: `.\ui\node_modules\.bin\tauri.cmd build --bundles nsis`. |
| Build fails with "Access is denied" on `updatehub-app.exe` | UpdateHub is still running: quit it from the tray and build again. |
| Windows or the antivirus blocks a freshly built file | The build is unsigned. Check the antivirus log to see exactly which file and why before allowing anything. A security test file (`crates\updatehub-core\tests\security.rs`) contains sample attack strings and has been flagged by Bitdefender; the app builds without it, only the tests use it. |
| Another Rust error | `rustup update stable`, then build again; if it still fails send the last 30 lines. |
| winget is greyed out in the app | Run `winget list` once in PowerShell and accept the agreements, then check again. |

## What to send back if something is wrong

- What you clicked or typed, what you expected, what happened.
- The **Logs** tab: every command UpdateHub ran with its exit code and output.
- The output of `winver` (Windows version).
