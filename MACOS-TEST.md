# macOS test checklist

macOS support has so far only been checked with captured/synthetic command output and CI builds, never
on a real Mac. This list is what to try first and what to report back.

## 0. Get the app

Follow [MACOS.md](MACOS.md) (ready `.dmg` on the Releases page, or build it yourself). It is not notarized:
right-click -> Open, or `xattr -cr /Applications/UpdateHub.app`.

## 1. Quick CLI check (no GUI, 2 minutes)

```
cargo build --release -p updatehub-cli
./target/release/updatehub check
./target/release/updatehub inventory --unmanaged
./target/release/updatehub unused
```

Expected: Homebrew listed with its outdated formulae/casks; `mas` listed only if installed and signed in;
`inventory` lists your `.app` bundles with a last-used date (Spotlight) and size.

## 2. The PATH test (most likely problem)

A GUI app launched from Finder has a minimal `PATH`. UpdateHub asks your login shell for its real
`PATH` at startup and adds the usual Homebrew/cargo/pipx folders. Check:

1. Launch UpdateHub **from Finder / Launchpad** (not from the terminal).
2. Updates tab -> Check. Homebrew, npm, pipx, cargo etc. must NOT be greyed out if they work in your terminal.

If a manager is greyed out here but works in Terminal: note which one and where it lives (`which <tool>`).
Tools set up only in files that a login shell does not read (rare) are the usual cause.

## 3. GUI

- Menu-bar icon appears, with a counter badge when updates exist; readable in light and dark menu bars.
- Close the window with the red button: the app stays in the menu bar. Click the Dock icon: the window comes back.
- Cmd+Q and the menu-bar "Quit" really quit.
- First launch asks for notification permission. After a manual upgrade finishes with the window hidden, a notification appears.
- Settings -> Autostart on: `~/Library/LaunchAgents/` gets an UpdateHub plist; log out/in, the app starts minimized.
- Installed tab -> Load: apps from `/Applications` and `~/Applications` with last-used dates.
- Unused tab: apps not opened for the threshold; "Copy removal command" gives `brew uninstall --cask <name>` for casks, otherwise "Move to Trash: <path>".

- Version register tab -> Scan now: macOS version, apps and Homebrew packages listed; a second scan reports 0 new / 0 gone.

## 4. Upgrade flow (use a harmless package)

Pick one outdated, unimportant formula. Click Update -> a dry-run preview shows the exact `brew upgrade --formula <name>`; confirm; check Logs and History.
Rollback is record-only for Homebrew by design.

## 5. What to send back

For anything that looks wrong: what you did, what you expected, what you saw, and (if a tool was missing)
the output of `which brew npm cargo pipx mas` in Terminal. The Logs tab shows every command UpdateHub ran
with its exit code and output, which is usually enough to find the cause.

## Known limits on macOS

- Metered-connection detection does not exist on macOS (treated as unknown, never blocks).
- Not implemented: macOS system updates (`softwareupdate`), apps that update themselves (Sparkle), on-demand admin elevation.
- The app is not notarized, so Gatekeeper warns on first launch.
