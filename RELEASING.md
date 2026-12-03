# Releasing UpdateHub

Release `v0.1.0` was built by the release workflow (Windows, macOS Apple Silicon and Intel). The downloaded
files have not been installed and tested. For `v0.1.1` the Windows files were published; the macOS jobs
were cancelled because GitHub assigned no macOS runner (use "Re-run failed jobs" on that run).

Earlier status: the Windows installers (`.msi` and NSIS `.exe`, both unsigned) were built locally and the
release executable was run to confirm it renders its embedded UI. They were not installed. The macOS build, code signing, notarization
and the auto-update flow have been **written but not run** (no Mac, no certificates, no update
server were available). Treat them as a checklist to verify on the first release.

## Build locally

```
cd ui && npm install
# run from the repository root (the CLI looks for src-tauri in sub-folders)
cd .. && ui/node_modules/.bin/tauri build   # Windows: .msi (WiX) + .exe (NSIS); macOS: .app + .dmg
```

Output: `target/release/bundle/`. Local builds are **unsigned**: Windows SmartScreen and macOS
Gatekeeper will warn. Tauri downloads WiX and NSIS on the first Windows build.

## Code signing (optional, needs your certificates)

Add these repository secrets, then push a tag `vX.Y.Z` (workflow: `.github/workflows/release.yml`):

| Secret | Purpose |
|---|---|
| `WINDOWS_CERTIFICATE`, `WINDOWS_CERTIFICATE_PASSWORD` | Authenticode: base64 of a `.pfx` |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` | macOS Developer ID signing |
| `APPLE_ID`, `APPLE_PASSWORD` (app-specific), `APPLE_TEAM_ID` | notarization |

Without them the workflow still builds, unsigned.

## Auto-update of UpdateHub itself

Implemented but **off by default**: it does nothing until you enter an HTTPS manifest URL in
Settings. An update is downloaded and installed only after a click, and only if its signature
verifies against the public key embedded in `src-tauri/tauri.conf.json`.

1. The signing key pair was generated with `tauri signer generate`. The **private key** is in
   `~/.tauri/updatehub.key` (empty password). It is not in the repository: back it up and keep
   it secret. If it is lost, installed copies can no longer be updated.
2. In CI set secrets `TAURI_SIGNING_PRIVATE_KEY` (the key file content) and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (empty).
3. To produce signed update packages and `latest.json`, set `bundle.createUpdaterArtifacts` to
   `true` (or build with `--config`). Host the artifacts and `latest.json` over HTTPS, then put
   the URL of `latest.json` in Settings, e.g. a GitHub Releases `latest.json` asset.
4. Test with a lower version installed and a higher one published before relying on it.
