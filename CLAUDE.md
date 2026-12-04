# UpdateHub: instructions for Claude Code

Desktop app (Tauri 2, Rust core, React + TypeScript UI, CLI) for Windows and macOS. It lists installed
software, checks what is outdated and upgrades it according to the user's rules.

## If you are on a Mac: what the user most likely wants

Build UpdateHub from scratch on this machine, install it and test it. Do this without waiting for a
detailed request, but start by saying what you found and what you are about to install.

1. **Look first** (read-only): `sw_vers`, `uname -m`, `pwd`, `git status -sb`, `git log --oneline -3`,
   `xcode-select -p`, and `--version` for `brew`, `git`, `node`, `npm`, `cargo`.
   If the working tree is clean, `git pull --ff-only`.
2. **Install only what is missing**, following steps 1a-1d of [MACOS.md](MACOS.md). Node must be v20+.
   - `xcode-select --install` opens a window, and the Homebrew installer asks for the password: ask the
     user to run those themselves in Terminal, then continue.
   - Do not `brew upgrade` anything that already works just to build this app.
   - On an Intel Mac Homebrew may compile packages from source (very slow). If Node is missing there,
     suggest the installer from nodejs.org instead of `brew install node`.
3. **Test:** `cargo test -p updatehub-core -p updatehub-cli`, then `cd ui && npm ci && npm run build && cd ..`,
   then `cargo test -p updatehub-app`. If a test fails, show the output and fix the cause.
4. **Build:** from the repository root, `ui/node_modules/.bin/tauri build`. The first build takes long: run it
   in the background. If only the `.dmg` step fails, the `.app` is enough.
5. **Install:** UpdateHub may already be installed from a downloaded `.dmg`. Ask the user to quit it
   (menu-bar icon -> Quit), check that no upgrade it started is still running (`pgrep -fl brew`), then replace
   `/Applications/UpdateHub.app` with `target/release/bundle/macos/UpdateHub.app`. Confirm before replacing.
   If macOS blocks it: `xattr -cr /Applications/UpdateHub.app`.
6. **Check that data survived:** it lives in `~/Library/Application Support/UpdateHub/`, with automatic copies
   in `backups/`. Never delete or reset that folder without an explicit request.
7. **Verify on the real machine:** CLI first (`cargo run --release -p updatehub-cli -- check`), then go through
   [MACOS-TEST.md](MACOS-TEST.md) with the user. You cannot see the menu bar or window unless you have a
   screen tool, so ask the user what they see and do not mark GUI items as passed yourself.

## Open items for macOS (state in December 2026; check whether still true)

- macOS had not been verified beyond one report: installed apps were detected, and some Homebrew upgrades
  failed with `process has already locked .../Cellar/...`. Commit `21f53bb` makes UpdateHub run one change per
  package manager at a time, shortens the error text and gives Homebrew upgrades 2 hours. It has not been
  confirmed on a Mac, and it cannot prevent a clash with a `brew` started outside UpdateHub.
  The process that held the lock in that report was never identified: if it happens again, run
  `pgrep -fl brew` and read the Logs tab (or `history.db`) before drawing conclusions.
- `The following taps are not trusted`: Homebrew ignores those third-party taps. Trusting them is the user's
  decision; never run `brew trust` or `brew untap` on your own.
- Release `v0.1.1` has no macOS files because GitHub assigned no macOS runner. Downloadable `.dmg` files are
  version `0.1.0`. Building from `main` gives newer code than both.

## Rules

- Never run a real upgrade (`brew upgrade`, `updatehub upgrade` without `--dry-run`, `updatehub auto`) unless
  the user asks for that specific one. Use `--dry-run` and fixtures.
- UpdateHub never uninstalls software, never kills running apps, and never upgrades major versions
  automatically. Keep it that way.
- Do not push tags or publish releases without the user's confirmation (a `v*` tag publishes immediately).
- Commit and push to `main` only when the user agrees. This repository is public: put no personal data,
  logs from the user's machine or lists of their installed software into it.
- Reply in the language the user writes in (usually Polish or English).

## Layout

| Path | Contents |
|---|---|
| `crates/updatehub-core` | Engine, package-manager adapters, policies, scheduler, history, version register, backups |
| `crates/updatehub-cli` | `updatehub` command line tool |
| `src-tauri` | Desktop shell: tray / menu bar, commands for the UI |
| `ui` | React interface; texts in `ui/src/i18n.ts` need both Polish and English |

External commands go through `CommandRunner`; tests use `MockRunner` or fixtures and never touch the real
system. Add a test with every fix. User data must stay readable across versions.

More: [README.md](README.md), [MACOS.md](MACOS.md), [WINDOWS.md](WINDOWS.md), [RELEASING.md](RELEASING.md).
