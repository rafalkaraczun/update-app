# UpdateHub on macOS: exact steps

Everything below is meant to be copy-pasted into **Terminal** (Applications -> Utilities -> Terminal),
one block at a time. Lines starting with `#` are comments, you do not type them.

> macOS support has not been tested on a real Mac yet. After step 6, please also go through
> [MACOS-TEST.md](MACOS-TEST.md) and report what does not work.

## With Claude Code (it does the steps with you)

```bash
curl -fsSL https://claude.ai/install.sh | bash     # installs Claude Code, once; then open a new Terminal window
xcode-select --install                             # once; gives you git. Click Install and wait
git clone https://github.com/rafalkaraczun/update-app.git ~/update-app
cd ~/update-app
claude
```

Then write: **build and install UpdateHub on this Mac**. Claude Code reads [CLAUDE.md](CLAUDE.md) from the
folder, which tells it what to check, build, install and test. If you already cloned the code, just
`cd ~/update-app && git pull && claude`.

## Quick way: ready download (no tools needed)

1. Check your processor: Apple menu -> **About This Mac** (Apple M1/M2/M3/M4 or Intel).
2. Download [Apple Silicon](https://github.com/rafalkaraczun/update-app/releases/download/v0.1.0/UpdateHub_0.1.0_aarch64.dmg) or [Intel](https://github.com/rafalkaraczun/update-app/releases/download/v0.1.0/UpdateHub_0.1.0_x64.dmg)
   (all files: [Releases page](https://github.com/rafalkaraczun/update-app/releases)).
   These links are version 0.1.0. If the Releases page shows a newer version with `.dmg` files, take that one
   (0.1.1 adds automatic data backups).
3. Open the `.dmg`, drag UpdateHub to **Applications**, then in Terminal:

```bash
xattr -cr /Applications/UpdateHub.app
open /Applications/UpdateHub.app
```

The `xattr` line is needed because the app is not signed with an Apple developer certificate.
Then continue at [step 5](#5-first-use).

## Building it yourself

Steps 1-4 are only needed to build from source. It takes about 15-25 minutes the first time,
most of it waiting for the compiler.

Supported: macOS 11 or newer, Apple Silicon (M1/M2/M3/M4) and Intel.

---

## 1. Install the build tools (once)

### 1a. Apple command line tools

```bash
xcode-select --install
```

A window opens: click **Install**, wait until it finishes. If it says the tools are already installed, continue.

### 1b. Homebrew (the package manager UpdateHub itself will also manage)

Check first:

```bash
brew --version
```

If that prints a version, skip to 1c. Otherwise install it:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
```

At the end Homebrew prints "Next steps". On **Apple Silicon** that means running these two lines
(on Intel Macs Homebrew is already on the path, skip them):

```bash
echo 'eval "$(/opt/homebrew/bin/brew shellenv)"' >> ~/.zprofile
eval "$(/opt/homebrew/bin/brew shellenv)"
```

Check: `brew --version` prints a version.

### 1c. Git and Node.js

```bash
brew install git node
node --version     # must be v20 or newer
```

### 1d. Rust

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
cargo --version
```

Close and reopen Terminal afterwards so every new window knows about Rust.

---

## 2. Download the code

```bash
cd ~
git clone https://github.com/rafalkaraczun/update-app.git
cd update-app
```

(If the repository is private, Git asks you to sign in. Use your GitHub user name and a
[personal access token](https://github.com/settings/tokens) as the password.)

---

## 3. Build the app

```bash
cd ui
npm ci
cd ..
ui/node_modules/.bin/tauri build
```

Run these from the `update-app` folder. The first build downloads and compiles a lot, so be patient.
When it finishes you will see "Finished ... bundles". The results are here:

| What | Where |
|---|---|
| The app | `target/release/bundle/macos/UpdateHub.app` |
| Disk image | `target/release/bundle/dmg/UpdateHub_0.1.1_<arch>.dmg` |

If only the `.dmg` step fails, the `.app` is still there and that is all you need.

---

## 4. Install and open it

```bash
cp -R target/release/bundle/macos/UpdateHub.app /Applications/
open /Applications/UpdateHub.app
```

An app you built yourself normally opens right away. If macOS says it is **damaged** or **from an unidentified
developer** (this happens with a `.dmg` downloaded from somewhere):

```bash
xattr -cr /Applications/UpdateHub.app
open /Applications/UpdateHub.app
```

or right-click the app -> **Open** -> **Open**, or System Settings -> Privacy & Security -> **Open Anyway**.

On first start macOS asks for permission to show **notifications**: allow it, otherwise you will not see
update notices. UpdateHub appears in the **menu bar** (top right) with a counter when updates exist.

Closing the window with the red button only hides it. Click the menu-bar icon or the Dock icon to bring it
back. To quit: menu-bar icon -> **Quit** (or Cmd+Q).

---

## 5. First use

1. **Updates** tab -> **Check**. Homebrew and the other tools it finds are listed; missing ones are greyed out.
2. The default policy for every package is **notify**: nothing is upgraded unless you click **Update**.
3. Click **Update** on one harmless package. First you see a **dry-run preview** with the exact command
   (for example `brew upgrade --formula wget`); confirm to run it. The result is in **History** and **Logs**.
4. Optional: **Installed** tab -> **Load** lists everything in `/Applications` with last-opened date and size.
   **Unused** shows apps not opened for a year. UpdateHub never removes anything; you do it yourself.

5. **Version register** tab -> **Scan now** records everything installed with its version (macOS itself, apps,
   Homebrew and other packages) and keeps old versions, so you can later check whether you had a vulnerable one.

Where your data lives: `~/Library/Application Support/UpdateHub/` (settings, history, snapshots).
Delete that folder to reset everything.

---

## 6. Optional: only the command line tool

No window, no menu-bar icon, same engine:

```bash
cargo build --release -p updatehub-cli
./target/release/updatehub check
./target/release/updatehub inventory --unmanaged
./target/release/updatehub unused
./target/release/updatehub upgrade --safe --dry-run
```

Copy `target/release/updatehub` to `/usr/local/bin/` if you want it everywhere.

## 7. Optional: run from source while developing

```bash
cd ui && npm ci && cd ..
ui/node_modules/.bin/tauri dev
```

Tests: `cargo test --workspace`.

---

## Updating UpdateHub itself

```bash
cd ~/update-app
git pull
cd ui && npm ci && cd ..
ui/node_modules/.bin/tauri build
```

then repeat step 4 (quit the running app first). Your settings, history and version register are kept; a
backup copy is made automatically before the new version first uses them
(`~/Library/Application Support/UpdateHub/backups/`).

## Uninstall

Quit the app, drag `UpdateHub.app` from Applications to the Trash. Optionally delete
`~/Library/Application Support/UpdateHub/`. If you enabled autostart, turn it off in Settings first
(it adds a file to `~/Library/LaunchAgents/`).

---

## Troubleshooting

| Problem | Fix |
|---|---|
| `command not found: cargo` | Run `source "$HOME/.cargo/env"` or open a new Terminal window. |
| `command not found: brew` (Apple Silicon) | Run the two `brew shellenv` lines from step 1b. |
| `xcrun: error` / `cc not found` / linker errors | Run `xcode-select --install` and retry. |
| `npm ci` complains about the Node version | `brew upgrade node`, then `node --version` must be v20+. |
| `tauri: command not found` | Use the full path `ui/node_modules/.bin/tauri` from the `update-app` folder, after `npm ci`. |
| Build fails with a Rust error | Run `rustup update stable` and retry; if it still fails send me the last 30 lines. |
| App says "damaged" / "unidentified developer" | `xattr -cr /Applications/UpdateHub.app`, then open it again. |
| Homebrew (or npm, cargo...) is greyed out inside the app but works in Terminal | UpdateHub asks your login shell for its `PATH` at start. Send me the output of `which brew npm cargo` and `echo $SHELL`. |
| Upgrade fails with `process has already locked .../Cellar/...` | Another `brew` is still running (a Terminal window, or an upgrade left running after UpdateHub was quit). `pgrep -fl brew` shows it; wait for it to finish (or restart the Mac), then retry. |
| `The following taps are not trusted` | Homebrew ignores packages from those third-party taps. If you installed them on purpose, run the `brew trust --formula ...` / `--cask ...` command printed in the warning. |
| Intel Mac: upgrades are very slow | Homebrew no longer builds ready packages for Intel, so some are compiled from source. Leave UpdateHub running until it reports a result. |
| No notifications | System Settings -> Notifications -> UpdateHub -> Allow. |
| macOS asks to let UpdateHub access Documents / Desktop | Only happens if you add project folders there in the Projects tab (read-only scan). Allow or pick another folder. |
| Dock icon does nothing | Click the menu-bar icon -> Open UpdateHub, and tell me; this was added but is untested. |

## What to send back if something is wrong

- What you clicked, what you expected, what happened.
- The **Logs** tab: every command UpdateHub ran with its exit code and output.
- `sw_vers` and `uname -m` (macOS version and Intel/Apple Silicon).
