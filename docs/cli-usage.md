# Checktoli Headless / UI-less CLI Guide

Checktoli ships a universal (Apple Silicon + Intel) headless CLI binary inside `Checktoli.app` that shares **100% of the Rust core** with the SwiftUI desktop app:

```
/Applications/Checktoli.app/Contents/MacOS/checktoli-cli
```

Opening `Checktoli.app` normally (Finder / `open -a Checktoli`) launches the SwiftUI app unchanged (`Contents/MacOS/checktoli`). Invoking `checktoli-cli` runs completely UI-less over SSH without touching AppKit or WindowServer.

Optional PATH symlink:

```sh
mkdir -p ~/.local/bin
ln -sf /Applications/Checktoli.app/Contents/MacOS/checktoli-cli ~/.local/bin/checktoli-cli
```

Because `checktoli-cli` resolves its real binary path via symlink canonicalization, invoking it through `~/.local/bin/checktoli-cli` or `/usr/local/bin/checktoli-cli` automatically loads the bundled packs from `Checktoli.app/Contents/Resources/packs/`.

---

## Commands

Every command supports human-readable output (default) and `--json` for automation. In `--json` mode, `stdout` emits a single valid JSON object and diagnostics/prompts never pollute `stdout`.

### 1. `scan` — Hardware, MDM, security, battery, and SSD inspection
```sh
checktoli-cli scan [--serial S] [--made MM/YYYY] [--chip C] [--ram GB] [--ssd GB] \
                   [--new] [--out DIR] [--no-save] [--load MIN] [--ram-gb GB] \
                   [--admin] [--fixture NAME] [--json]
```
- Runs the same read-only inspection engine as the GUI (`Session::new`).
- `--admin` runs the read-only DEP enrollment, kernel panic log, and Intel firmware password check via `sudo -A` using Checktoli's private Askpass socket.
- Hands-on / GUI-only checks (iCloud UI, Erase & Reactivate, Parts & Service UI, Recovery, Apple Diagnostics, speakers/mic/camera/keyboard/trackpad/display/Touch ID/physical ports) are emitted in `limitations` as `LIMITATION (GUI required)` and skipped cleanly.

### 2. `status` / `list` — Pack & per-tool readiness
```sh
checktoli-cli status [--pack marketing-ai] [--tool ID ...] [--packs] [--json]
checktoli-cli list   [--pack marketing-ai] [--tool ID ...] [--packs] [--json]
```
Per-tool `status` values strictly enforce the *usable after install* rule:
- `ready` — Installed, verified (signature / probes), reachable in a fresh login+interactive shell (`zsh -l -i` / `bash -l -i`), and zero open setup requirements.
- `needs_setup` — Installed, but has CLI/SSH-actionable setup gaps (e.g. missing from `PATH`, or `colima` VM not started).
- `needs_manual_gui_setup` — Installed and CLI-verified, but still requires manual GUI permissions or sign-in. **Never falsely reported as `ready`.**
- `not_installed` — Not installed.
- `partial` — Broken install (missing executable, invalid code signature, failing probe, or broken embedded `app_cli`).

### 3. `install` — Install tools or packs over SSH
```sh
checktoli-cli install [--pack marketing-ai] [--tool ID ... | --retry-failed] \
                      [--skip-sudo] [--non-interactive] \
                      [--sudo-stdin | --sudo-pass-fd FD] [--json]
```
- Reuses atomic `.app` staging + rollback, HTTP/1.1 stream-interruption fallback, code-signature + Gatekeeper checks, and login-shell `PATH` verification.
- `--retry-failed` retries tools that failed/cancelled in the previous CLI run (`~/Library/Application Support/Checktoli/cli-last-run.json`) plus any currently `partial`/broken tools.
- `SIGINT` (`Ctrl-C`) / `SIGTERM` cleanly terminates active child process groups, detaches mounted DMGs, cleans temporary work directories, wipes askpass sockets, and exits `130` / `143`.
- App Store-only tools (e.g. `pdfgear`) never attempt to launch App Store over SSH; they emit `phase: "limitation"` with manual instructions and skip cleanly.

### 4. `check` / `setup` — Verify usability & repair PATH
```sh
checktoli-cli check [--pack marketing-ai] [--tool ID ... | --all] [--fix] \
                    [--confirm TOOL:KEY] [--unconfirm TOOL:KEY] [--json]
```
- Verifies binaries, signatures, login-shell `PATH` reachability, and per-tool readiness items.
- `--fix` (or `--fix-path`) registers missing CLI commands into the user's shell profile inside Checktoli's managed `# >>> checktoli >>>` block and re-verifies in a fresh login+interactive shell.
- `--confirm` / `--unconfirm` shares `~/Library/Application Support/Checktoli/confirmed.json` with the GUI app.

### 5. `configure` — Apply default settings with automatic backups
```sh
checktoli-cli configure [--dock] [--trackpad] [--path] [--all] [--pack marketing-ai] [--json]
```
- `--dock`: Backs up `com.apple.dock` plist to `~/Library/Application Support/Checktoli/Backups/` before applying Dock defaults.
- `--trackpad`: Captures prior trackpad settings to `trackpad-prior.json` before enabling tap-to-click on laptops (cleanly skipped on desktop Macs such as Mac mini / Mac Studio / iMac).
- `--path`: Ensures Homebrew `shellenv` and CLI `PATH` entries for installed pack tools.

### 6. `rollback` — Restore backups & revoke Checktoli-managed PATH
```sh
checktoli-cli rollback [--dock] [--trackpad] [--path] [--all] [--json]
```
- Restores the earliest pre-Checktoli Dock backup plist, reverts trackpad defaults to their captured prior state (including deleting keys that were previously unset), and strips only Checktoli's `# >>> checktoli >>> ... # <<< checktoli <<<` blocks without touching user-authored shell profile lines.

### 7. `uninstall` — Clean per-tool removal
```sh
checktoli-cli uninstall --tool ID [--tool ID ...] [--pack marketing-ai] \
                        [--yes] [--force] [--sudo-stdin | --sudo-pass-fd FD] [--json]
```
- Quits running apps gracefully before removal, unlinks `.local/bin` symlinks pointing inside the removed bundle, removes unused managed `PATH` entries, clears saved confirmations, and verifies post-uninstall absence.
- **Safety rules:**
  - Non-shared tools require `--yes` (or interactive TTY confirmation).
  - Shared dependencies (e.g. `brew` or `node` when dependent tools are installed, or Homebrew with managed packages) require `--force` (even if `--yes` is passed).

---

## Admin Password Security Model (SSH / Zero-Leak)

- **Forbidden:** Passing a password as a CLI argument (`--password`, `-p`, `--sudo-password`) is rejected immediately with exit code `2` because command-line arguments are visible in `ps aux`.
- **Supported secure channels (pick one):**
  1. **Interactive hidden TTY prompt** (default on interactive SSH with `-t`): disables terminal echo via `termios`, allows up to 3 attempts (matching the GUI), then cleanly skips admin-only tools during `install`.
  2. **`--sudo-stdin`**: reads one line from `stdin`:
     ```sh
     printf '%s\n' "$PASS" | checktoli-cli install --tool brew --sudo-stdin --non-interactive
     ```
  3. **`--sudo-pass-fd <fd>`**: reads one line from an open file descriptor without writing to disk:
     ```sh
     checktoli-cli install --tool brew --sudo-pass-fd 3 --non-interactive 3<<<"$PASS"
     ```
  4. **`CHECKTOLI_ADMIN_PASS_FILE`**: reads once from a `0600` file into a zero-on-drop `Secret` buffer:
     ```sh
     CHECKTOLI_ADMIN_PASS_FILE=/tmp/admin.pw checktoli-cli install --tool brew --non-interactive
     ```
- Passwords live only in zero-on-drop memory, are served to `sudo -A` over a `0600` Unix domain socket (`admin::Askpass`), are redacted from all captured command output and logs, and are cleaned up unconditionally on exit or `SIGINT`/`SIGTERM`.
- Passing `--skip-sudo` (or `--non-interactive` with no password source during `install`) skips administrator-only tools cleanly without blocking.

---

## Explicit GUI-Only Limitations

In headless/SSH mode, Checktoli **never** hangs waiting on a GUI dialog and **never** fakes readiness. Every GUI-only requirement is reported as `LIMITATION (GUI required)` with exact manual steps and macOS Settings URLs, and skipped cleanly with exit code `0`:

| Category | Examples | Headless CLI Behavior |
|---|---|---|
| Mac App Store | PDFgear (`macappstore://apps.apple.com/app/id6469021132`) | Reported as `LIMITATION`, skipped cleanly during `install` |
| macOS TCC Privacy | Accessibility, Input Monitoring, Screen Recording, Camera, Microphone, Notifications | Reported as `LIMITATION` with `x-apple.systempreferences:...` URL; tool stays `needs_manual_gui_setup` |
| Input Sources UI | Built-in Vietnamese keyboard check for GoTiengViet | Detected over SSH via `HIToolbox` plist; if present, reported as `LIMITATION` with Keyboard Settings URL |
| Interactive Sign-in | Desktop app login (Orca, Lark, CapCut, Muse, ego-lite) & OAuth CLI (`agy`, `claude` if unsigned) | Reported as `LIMITATION`; `claude` detects `~/.claude.json` automatically |
| Menu-bar GUI Launch | GoTiengViet, Scroll Reverser (`running` check) | Detected via `pgrep`; if not running, reported as `LIMITATION` |
| Physical / Hands-on `scan` | Speakers, keyboard, trackpad, display, mic, camera, Touch ID, physical ports, exterior, iCloud UI, Erase & Reactivate, Recovery, Apple Diagnostics | Reported in `scan` `limitations` list and skipped cleanly |

---

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success (including runs where GUI-only steps were reported as `LIMITATION` and skipped cleanly) |
| `1` | Operational failure (install, uninstall, check, configure, or rollback error) |
| `2` | Invalid arguments or security violation (e.g. forbidden `--password` flag) |
| `4` | Administrator authentication required, rejected, or locked |
| `5` | Confirmation required (pass `--yes`, or `--force` for shared dependencies) |
| `130` | Interrupted by `SIGINT` (`Ctrl-C`), after full process-tree, DMG, and askpass cleanup |
| `143` | Terminated by `SIGTERM`, after full cleanup |
