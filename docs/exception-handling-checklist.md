# Checktoli Exception-Handling Audit & Fix Checklist

Comprehensive exception-handling audit of `braitoli/checktoli` covering mid-install failures, cancellation/termination, idempotent retries, atomic rollback and settings revocation, per-tool uninstallation, concurrency guards, askpass security, and 10-language localization parity.

---

## Summary Table

| ID | Priority | Category | Title | Status |
|---|---|---|---|---|
| EX-01 | P0 | 1. Mid-Install Failure | Stalled download hang, empty/corrupt archive detection, nested `.app` / `.pkg` archive handling, and partial file cleanup | `[ ]` |
| EX-02 | P0 | 1. Mid-Install Failure | Leftover mounted DMG volume leak on attach error, cancel, or busy unmount | `[ ]` |
| EX-03 | P1 | 1. Mid-Install Failure | Actionable error classification for package/system failures (`ENOSPC`, Homebrew lock, permission denied, network/DNS) | `[ ]` |
| EX-04 | P0 | 1. Mid-Install Failure | Zero-fallback UI/core state: `phase == "failed"` masked by green `"Ready to use"` when previous/partial binary exists | `[ ]` |
| EX-05 | P1 | 1. Mid-Install Failure | Dead-PID staging directory leaks (`/Applications/.checktoli-*`, `checktoli-install-*`, `kt-ask-*`) after crashes | `[ ]` |
| EX-06 | P0 | 2. Cancel / Stop / Quit | Uncancellable & unbounded `codesign` / `spctl` / `shasum` calls and immediate `SIGKILL` leaving Homebrew locks | `[ ]` |
| EX-07 | P1 | 2. Cancel / Stop / Quit | Active cancelled tool misclassified as `"failed"` instead of `"cancelled"` (`Stopped`) while preserving completed tools | `[ ]` |
| EX-08 | P0 | 2. Cancel / Stop / Quit | App quit and POSIX signal (`SIGTERM`/`SIGINT`/`SIGHUP`) cleanup of child process groups, DMG mounts, staging dirs, and askpass sockets | `[ ]` |
| EX-09 | P1 | 2. Cancel / Stop / Quit | Single-tool and batch cancellation UX clarity (running row indicator + immediate Stop response) | `[ ]` |
| EX-10 | P1 | 3. Retry | Dedicated single-tool `Retry` button and batch `Retry failed` toolbar flow | `[ ]` |
| EX-11 | P0 | 3. Retry | Strictly idempotent retry across shell profiles, stale DMG mounts, broken `.Trash`/old CLI symlinks, and multi-formula `brew` repairs | `[ ]` |
| EX-12 | P1 | 3. Retry | Sparkle appcast XML tag boundary bug risking delta enclosure selection on malformed feeds | `[ ]` |
| EX-13 | P0 | 3. Retry | In-memory verified admin password TTL reuse on retry with live re-verification and clean re-prompt on expiry/skip/invalidation | `[ ]` |
| EX-14 | P0 | 4. Rollback / Revoke | Atomic same-volume backup-before-replace & rollback on `.app` install/upgrade failure (fixing missing `~/.Trash` `ENOENT` and `EXDEV`) | `[ ]` |
| EX-15 | P0 | 4. Rollback / Revoke | User-accessible Dock restore from Checktoli's saved backup plist with plist validation and backup availability state | `[ ]` |
| EX-16 | P1 | 4. Rollback / Revoke | Trackpad tap-to-click prior-state snapshot (`trackpad-prior.json`) and true previous-value revert | `[ ]` |
| EX-17 | P0 | 4. Rollback / Revoke | Delimited `# >>> checktoli >>>` / `# <<< checktoli <<<` shell profile PATH management and clean revocation without touching user lines | `[ ]` |
| EX-18 | P0 | 5. Uninstall | Per-tool Uninstall across all pack install types (`.app`, Cask, Url, Sparkle, AppStore, Script CLI, Homebrew, Brew formulae, Npm) | `[ ]` |
| EX-19 | P0 | 5. Uninstall | Running app detection and graceful quit (`osascript` quit + user-cancel detection + background helper termination) before removal | `[ ]` |
| EX-20 | P0 | 5. Uninstall | Admin-owned `.app` / Homebrew uninstall via `Askpass`, post-uninstall verification, and external-install detection | `[ ]` |
| EX-21 | P1 | 5. Uninstall | Reverse-dependency & shared-runtime confirmation warnings (e.g., Homebrew / Node.js with dependent pack tools or casks/formulae) | `[ ]` |
| EX-22 | P0 | 6. Concurrency & Security | Unified operation guard preventing concurrent Install, Uninstall, Settings Apply/Rollback, and `fix_path` races | `[ ]` |
| EX-23 | P0 | 6. Concurrency & Security | Askpass security hardening: `$TMPDIR` >104-byte socket fallback & shell escaping, special-char password support, 3-attempt limit, and log redaction | `[ ]` |
| EX-24 | P0 | 6. Localization & Setup | Preserve per-tool `Set up` checklist (`Broken` diagnostic + System Settings deep links) and 100% key parity across all 10 languages | `[ ]` |

---

## Detailed Audit & Remediation Plan

### Category 1: Mid-Install Failure (`đang cài thì lỗi`)

#### `[ ]` EX-01 (P0) — Stalled download hang, empty/corrupt archive detection, nested `.app` / `.pkg` handling, and partial file cleanup
- **Root Cause (`src/tools.rs:483-525`)**:
  1. `download()` runs `curl` with `--connect-timeout 20` and a 3600s total timeout, but lacks `--speed-limit` / `--speed-time`; a dropped TCP connection hangs for 1 full hour.
  2. Failed `curl` leaves partial `work/download` on disk until `work` teardown.
  3. `install_app()` reads 2 magic bytes (`PK`) and feeds everything else (including empty HTTP 200 responses, HTML error pages, or standalone `.pkg` files) into `hdiutil attach`, producing cryptic errors.
  4. `place()` only checks `root.join(app)` at depth 0; ZIPs/DMGs that place `<App.app>` inside a single versioned subfolder fail with `"the download does not contain {0}"`, and archives containing only a `.pkg` installer do not explain or handle it.
- **Planned Fix**:
  - Add `--speed-limit 1024 --speed-time 30 --retry-connrefused` to `curl`, and immediately remove partial `to` file when `download()` fails.
  - Validate downloaded file is non-empty and meets minimum header size; detect `.zip` (`PK\x03\x04`), `.pkg` (`xar!`), or HTML/text error responses explicitly before `hdiutil attach`.
  - Locate `<App.app>` at top level or one non-symlink directory deep inside extracted ZIP / mounted DMG; if a DMG/archive only provides a `.pkg` and no `.app`, surface an explicit error (or install only when pinned/supported) and never silently pass.

#### `[ ]` EX-02 (P0) — Leftover mounted DMG volume leak on attach error, cancel, or busy unmount
- **Root Cause (`src/tools.rs:515-524, 708-710`)**:
  1. If `self.exec(..., "Opening the DMG", ...)` fails or is cancelled right after `hdiutil attach` mounts `work/mnt`, the `?` operator returns early and skips `hdiutil detach`.
  2. `hdiutil detach -quiet -force` runs synchronously with no timeout and no retry if Spotlight/`codesign` briefly holds a file descriptor.
  3. Line 708 checks `work.join("mnt").read_dir().is_ok_and(|mut d| d.next().is_some())` instead of comparing filesystem device IDs (`st_dev`), and leaves the entire `work` directory (including multi-hundred-MB `work/download`) leaked on disk whenever `mnt` fails to detach.
- **Planned Fix**:
  - Introduce an RAII `DmgMount` guard + `detach_dmg(&mount)` helper with bounded timeout and retry (`hdiutil detach` → `hdiutil detach -force` → `/usr/sbin/diskutil unmount force`) using POSIX `st_dev` comparison (`is_mountpoint`) to detect active mounts accurately.
  - Always delete `work/download` and `work/out` unconditionally on exit even if the kernel still holds `mnt`, and register active mounts in `Installer` so cancellation/quit cleans them up.

#### `[ ]` EX-03 (P1) — Actionable error classification for package/system failures
- **Root Cause (`src/tools.rs:461-466, 585-646`)**:
  - `exec()` formats raw 4-line command output tail without translating common system failure modes into actionable user guidance (`No space left on device`, Homebrew lock contention `has already locked`, `Permission denied`, DNS/TLS/offline `curl` exit codes 6/7/28/35/56/60).
- **Planned Fix**:
  - Classify common failure signatures (`ENOSPC` / disk full, active Homebrew lock file/process, permission denied, network unreachable/timeout) into localized, actionable error messages while keeping full raw output in `~/Library/Logs/Checktoli/install.log` and concise detail in the message.

#### `[ ]` EX-04 (P0) — Zero-fallback UI/core state: `phase == "failed"` masked by green `"Ready to use"`
- **Root Cause (`app/Core.swift:49`, `app/Tools.swift:98-120`, `src/tools.rs:711-724`)**:
  - `ToolItem.complete` is `state == "installed" && onPath` without checking `phase`. If an install/upgrade step fails after binaries exist (e.g. `install_brew` fails writing `~/.docker/config.json`, or a reinstall/uninstall fails), `t.complete` evaluates to `true`, rendering a green checkmark, `"Ready to use"`, and hiding the `Install`/`Retry` button despite `t.phase == "failed"`.
- **Planned Fix**:
  - Require `phase != "failed"` in `ToolItem.complete`, give `failed` precedence in row icon/badge/actions, and in `Installer::run` roll back newly placed broken `.app` artifacts when post-install `check(t)` fails.

#### `[ ]` EX-05 (P1) — Dead-PID staging directory leaks after crashes
- **Root Cause (`src/tools.rs:533, 704`, `src/admin.rs:67`)**:
  - Crash or `SIGKILL` leaves `/Applications/.checktoli-<old_pid>*`, `$TMPDIR/checktoli-install-<old_pid>-*`, and `$TMPDIR/kt-ask-<old_pid>-*` behind indefinitely because future runs only delete directories matching `std::process::id()`.
- **Planned Fix**:
  - Add `sweep_stale_temp()` checking PID liveness (`libc::kill(pid, 0) == -1 && errno == libc::ESRCH`), detaching any stale DMG mounts and removing dead-PID staging/temp/askpass folders safely on installer startup.

---

### Category 2: Cancel / Stop / App Quit Mid-Install (`đang cài thì dừng`)

#### `[ ]` EX-06 (P0) — Uncancellable & unbounded `codesign` / `spctl` / `shasum` calls and immediate `SIGKILL`
- **Root Cause (`src/tools.rs:149-151, 469, 498, 543-547`)**:
  1. `ran_ok()` runs `codesign --verify --deep` and `spctl --assess` with no timeout and without checking `self.cancel`; `shasum -a 256` uses `sys::stdout` which also ignores `self.cancel`. On large bundles (LibreOffice, Lark), Stop/Quit freezes for 15–45s.
  2. `exec()` immediately sends `SIGKILL` to the process group, preventing `brew` and `hdiutil` from releasing lock files cleanly.
- **Planned Fix**:
  - Route `shasum`, `codesign`, and `spctl` through a cancellable, timeout-bounded process-group helper that polls `self.cancel` every 50ms.
  - Implement two-stage process-group termination (`SIGTERM` to `-pgid`, poll up to 800ms for graceful exit, then `SIGKILL` to `-pgid`).

#### `[ ]` EX-07 (P1) — Active cancelled tool misclassified as `"failed"` instead of `"cancelled"`
- **Root Cause (`src/tools.rs:471, 666-669, 723`, `app/Tools.swift:89-95`)**:
  - When Stop is clicked, queued tools become `"skipped"` (`Stopped`), but the currently executing tool hits `(Err(e), _) => self.set(&t.id, "failed", e)` and is counted under `"Could not install: {0}"`.
- **Planned Fix**:
  - Distinguish user cancellation (`self.cancel.load(Relaxed)`) from errors: mark interrupted active and queued unstarted tools with `phase = "cancelled"` (`Stopped`), preserve all already-completed tools (`phase = "done"`), and report stopped count separately from failed count in summary while keeping both eligible for Retry.

#### `[ ]` EX-08 (P0) — App quit and POSIX signal (`SIGTERM`/`SIGINT`/`SIGHUP`) cleanup
- **Root Cause (`src/core.rs:355-368`, `src/admin.rs:58-107`)**:
  - `quit` did not wipe held in-memory `self.admin` credentials, could time out before `codesign` finished, and POSIX termination signals (`SIGTERM`/`SIGINT`/`SIGHUP`) bypassed `applicationWillTerminate`, leaving askpass sockets, child process groups, DMG mounts, and `/Applications/.checktoli-*` behind.
- **Planned Fix**:
  - Track active child `pgid`, active `Askpass` directories, active DMG mountpoints, and active `/Applications/.checktoli-*` staging directories in a global signal-safe/mutex registry; register a dedicated signal-watcher thread (`sigwait` / handler for `SIGINT`, `SIGTERM`, `SIGHUP`) and invoke `cleanup_active()` on both `"quit"` and signal termination, plus unconditionally zero/drop `self.admin`.

#### `[ ]` EX-09 (P1) — Single-tool and batch cancellation UX clarity
- **Root Cause (`app/Tools.swift:43-48, 124-131`)**:
  - Single-tool installs only showed `Stop` in the top toolbar, not on the active row, and `Stop` gave no immediate `"Stopping…"` feedback while waiting for child cleanup.
- **Planned Fix**:
  - Show immediate `"Stopping…"` state and allow cancelling directly from either the top toolbar `Stop` button or the currently running tool row.

---

### Category 3: Retry (`thử lại`)

#### `[ ]` EX-10 (P1) — Dedicated single-tool `Retry` button and batch `Retry failed` toolbar flow
- **Root Cause (`app/Tools.swift:37-49, 124-131`)**:
  - Failed, stopped, or broken rows only showed `"Install"`, and the toolbar lacked a `"Retry failed ({0})"` action to re-run only failed/cancelled/broken tools without re-selecting manually.
- **Planned Fix**:
  - Show `"Retry"` on rows with `phase == "failed" || phase == "cancelled" || state == "broken"`, and add `"Retry ({0})"` in the toolbar whenever retryable tools exist and `!busy`.

#### `[ ]` EX-11 (P0) — Strictly idempotent retry across shell profiles, DMG mounts, CLI symlinks, and multi-formula `brew`
- **Root Cause (`src/shellpath.rs:100-116`, `src/tools.rs:259-272, 391-400, 636-637, 704-706`)**:
  1. `ensure_shellenv` (`tools.rs`) and `shellpath::ensure` both wrote `brew shellenv` independently; failed `shellpath::ensure` runs left dead PATH lines in both login and rc files.
  2. Retrying in the same process called `fs::remove_dir_all(&work)` BEFORE detaching `work/mnt`, failing with `Resource busy` if an earlier mount survived.
  3. `link_cli()` kept symlinks pointing to `.Trash` or stale app paths because `.exists()` remained true while in Trash.
  4. `install_brew()` only checked `find_in(&dirs, f).is_none()`, skipping broken existing binaries when at least one sibling formula was missing.
- **Planned Fix**:
  - Unify all profile edits through marker-delimited `shellpath` helpers; roll back ineffective profile additions when `ensure` returns `false`.
  - Detach any existing `work/mnt` before removing `work` and use a monotonic run sequence ID so retries always get a clean work directory.
  - Refresh `link_cli` symlinks when they point into `.Trash` or a stale copy of the same `.app` bundle.
  - Probe each formula binary in `install_brew` so broken formulae are reinstalled alongside missing ones.

#### `[ ]` EX-12 (P1) — Sparkle appcast XML tag boundary bug
- **Root Cause (`src/tools.rs:403-406`)**:
  - `xml.split_once("<enclosure")?.1.split_once("url=\"")` did not bound the search to the closing `>` of the first `<enclosure>` tag, allowing fallback into `<sparkle:deltas>`.
- **Planned Fix**:
  - Strip `<sparkle:deltas>...</sparkle:deltas>` blocks first and parse `url="..."` / `url='...'` strictly within the `<enclosure ...>` tag attributes; decode XML entities (`&amp;`).

#### `[ ]` EX-13 (P0) — In-memory verified admin password TTL reuse on retry
- **Root Cause (`src/core.rs:162, 187-199`)**:
  - `start_install` called `app.admin.lock().unwrap().0.take()`, immediately destroying the verified password before the run even completed, forcing re-entry on every retry.
- **Planned Fix**:
  - Hold `HeldAdmin { secret: Arc<Secret>, verified_at: Instant }` in memory with a 15-minute TTL.
  - Reuse on retry/install/uninstall if within TTL and `admin::verify(&secret)` still passes; wipe and re-prompt cleanly if expired, invalidated by sudo failure, explicitly skipped (`adminMode == "skip"`), forgotten, or on app quit.

---

### Category 4: Rollback / Undo / Revoke (`thu hồi`)

#### `[ ]` EX-14 (P0) — Atomic same-volume backup-before-replace & rollback on `.app` install/upgrade failure
- **Root Cause (`src/tools.rs:553-560`)**:
  1. Moving existing `/Applications/<App.app>` directly to `~/.Trash` failed with `ENOENT` on fresh macOS accounts where `~/.Trash` did not exist yet, and fails with `EXDEV` when `$HOME` is on a separate volume.
  2. If `fs::rename(&staged, &dest)` or post-install `check(t)` failed, the existing app was never restored to `/Applications/<App.app>`.
- **Planned Fix**:
  - Stage and verify signature/Gatekeeper/arch/OS in `/Applications/.checktoli-<pid>-<seq>/staged/<App.app>`.
  - Move any existing `/Applications/<App.app>` to `/Applications/.checktoli-<pid>-<seq>/backup/<App.app>` (guaranteed same-filesystem atomic `rename`).
  - Rename staged app into `/Applications/<App.app>` and verify `check(t)` (including `app_cli` execution); on any failure, remove the bad destination and atomically rename `backup/<App.app>` back to `/Applications/<App.app>` (or remove the broken newly-installed `.app` if no prior copy existed).
  - Once verified healthy, create `~/.Trash` (`0o700`) if missing and move the old backup to Trash (falling back to `remove_dir_all` if cross-device move fails).

#### `[ ]` EX-15 (P0) — User-accessible Dock restore from Checktoli's saved backup plist
- **Root Cause (`src/setup.rs:125-148`, `src/core.rs:202-230`, `app/Setup.swift:90-130`)**:
  - Checktoli saved `~/Library/Application Support/Checktoli/Backups/dock-*.plist` before editing the Dock, but provided no UI button or core action to restore the backup or inspect whether a backup is available.
- **Planned Fix**:
  - Add `latest_dock_backup()` / `original_dock_backup()` discovery (backward-compatible with existing `dock-*.plist` files), validate the backup plist contains a valid `persistent-apps` array, import via `defaults import com.apple.dock`, restart `Dock`, archive consumed backups under `Backups/Restored/`, and expose backup availability + `"Restore previous Dock"` button in `DefaultsSheet`.

#### `[ ]` EX-16 (P1) — Trackpad tap-to-click prior-state snapshot and true previous-value revert
- **Root Cause (`src/setup.rs:150-168`)**:
  - `enable_tap_to_click()` overwrote 4 `defaults` keys without saving their prior values (or prior unset state), making true rollback impossible.
- **Planned Fix**:
  - Before writing trackpad defaults, snapshot all 4 keys (recording exact prior value or `None` if unset) into `Backups/trackpad-prior.json` (without overwriting an existing un-reverted snapshot).
  - Add `revert_tap_to_click()` to restore each key's exact prior value (or `defaults delete` if previously unset) + run `activateSettings -u`, archive the consumed snapshot to `Backups/Restored/`, and expose `"Revert trackpad setting"` in `DefaultsSheet`.

#### `[ ]` EX-17 (P0) — Delimited `# >>> checktoli >>>` / `# <<< checktoli <<<` shell profile PATH management and clean revocation
- **Root Cause (`src/shellpath.rs:63-75`, `src/tools.rs:259-272`)**:
  - Lines were appended bare to `~/.zprofile` / `~/.zshrc` / `~/.bash_profile` / `~/.bashrc` without markers, so Checktoli could not distinguish its own PATH additions from user-authored profile lines for safe revocation.
- **Planned Fix**:
  - Manage all Checktoli-added profile lines inside `# >>> checktoli >>>` ... `# <<< checktoli <<<` markers via atomic temp-file writes preserving permissions.
  - Respect pre-existing active user/legacy lines outside markers without duplicating them.
  - Implement `shellpath::has_managed_entries(home)` and `shellpath::revoke_all(home)` to strip only Checktoli's marker blocks while leaving 100% of user custom lines untouched, and expose `"Remove Checktoli PATH entries"` in `DefaultsSheet`.

---

### Category 5: Uninstall (`gỡ cài đặt`)

#### `[ ]` EX-18 (P0) — Per-tool Uninstall across all pack install types
- **Root Cause (`src/tools.rs`, `src/core.rs`, `app/Tools.swift`)**:
  - Checktoli had zero uninstall capability for any tool in the pack.
- **Planned Fix**:
  - Implement per-tool Uninstall (`uninstall_info` preflight + confirmation sheet + `uninstall` execution) covering:
    - `.app` bundles (`Cask`, `Url`, `Sparkle`, `AppStore`, and `Script` with `app` like `cua-driver`): remove across `/Applications` and `~/Applications` (moving to `~/.Trash` when user-writable or removing via `Askpass` when root-owned), plus Caskroom cleanup if managed by `brew`, plus CLI symlinks in `~/.local/bin` pointing into the bundle.
    - `Script` CLI tools (`agy`, `claude`, `uv`): remove binary/symlinks in managed `bin_dirs()` (plus `uvx` for `uv` and `~/.local/share/claude` binary versions for `claude` while preserving user config/data).
    - `Brew` formulae (`node`, `ffmpeg`, `docker`): stop `colima` if uninstalling `docker`, run `brew uninstall`, and clean Checktoli's `cliPluginsExtraDirs` entry in `~/.docker/config.json`.
    - `Npm` packages (`hyperframes`): run `npm uninstall -g <package>` (and clean broken leftover symlink if `npm` was already removed).
    - `Homebrew` (`brew`): run official non-interactive Homebrew `uninstall.sh` with `SUDO_ASKPASS` and remove `brew shellenv` from Checktoli's managed PATH block.
    - Clean Checktoli-managed PATH lines when no remaining tools use that directory, and clear `confirmed.json` entries for the uninstalled tool.

#### `[ ]` EX-19 (P0) — Running app detection and graceful quit before removal
- **Root Cause**:
  - Uninstalling a running `.app` while its process is open leaves zombie processes, corrupts state, or loses unsaved user documents.
- **Planned Fix**:
  - Detect running processes inside `<App.app>/Contents/MacOS/`.
  - Request graceful quit via `osascript -e 'tell application id "<bundle_id>" to quit'`; if AppleScript reports user cancellation (`-128`), abort immediately with a clear `"quitting was cancelled"` message.
  - Poll for clean exit; terminate headless helper daemons (`SIGTERM`), and if a foreground GUI app still refuses to quit (e.g., open unsaved-changes dialog), abort removal safely and instruct the user to quit the app first.

#### `[ ]` EX-20 (P0) — Admin-owned `.app` / Homebrew uninstall via `Askpass`, post-uninstall verification, and external-install detection
- **Root Cause**:
  - App Store apps (`PDFgear.app`) and pkg/Homebrew directories are `root`-owned and fail standard `fs::rename`/`remove_dir_all`; externally managed CLI binaries (e.g. Docker Desktop `/usr/local/bin/docker`) cannot be removed by `brew uninstall`.
- **Planned Fix**:
  - Pre-check `uninstall_needs_admin(tool)` (root-owned `.app` / unwritable parent / `Install::Homebrew`) so `PasswordSheet` prompts automatically when needed, and execute privileged removal strictly on validated bundle paths via `Askpass`.
  - Always run `check(t)` after uninstall: never report uninstalled unless `check(t).state == State::Missing`; surface clear external-management guidance when a binary is owned outside Homebrew/Checktoli paths.

#### `[ ]` EX-21 (P1) — Reverse-dependency & shared-runtime confirmation warnings
- **Root Cause**:
  - Uninstalling `brew` breaks `node`, `ffmpeg`, `docker` (and any other user Homebrew casks/formulae); uninstalling `node` breaks `hyperframes`.
- **Planned Fix**:
  - Compute installed reverse dependencies (pack tools requiring `tool.id`, plus installed Homebrew formula/cask counts for `brew`) in `uninstall_info` and display an explicit warning list in the Uninstall Confirmation dialog before the user confirms removal.

---

### Category 6: Concurrency, State Machine, Security & Localization Edge Cases

#### `[ ]` EX-22 (P0) — Unified operation guard preventing concurrent conflicting operations
- **Root Cause (`src/core.rs:150, 208, 329`)**:
  - `setup` (Apply / Restore Dock / Revert Trackpad / Revoke PATH) could run concurrently with `start_install` or `ready_act` (`fix_path`), racing on `~/.zprofile`, `~/.zshrc`, and `/Applications`.
- **Planned Fix**:
  - Gate Install, Uninstall, Settings Apply/Rollback, and `fix_path` behind a unified atomic/mutex operation state (`installer.busy` / `settings_busy`) in `core.rs`, returning a clear busy state and disabling conflicting UI actions while any mutating operation is active.

#### `[ ]` EX-23 (P0) — Askpass security hardening: socket path length/escaping, special characters, retry limit, and log redaction
- **Root Cause (`src/admin.rs:37-88`, `src/core.rs:309-319`, `app/Setup.swift:133-181`)**:
  1. Long or single-quote-containing `$TMPDIR` broke the 104-byte Unix domain socket path limit or `/bin/sh` single-quote quoting in the `askpass` script.
  2. `admin_password` allowed unlimited wrong-password attempts, risking macOS PAM account lockout, and `"Install without these"` appeared even when 100% of requested tools required admin.
  3. `Installer` did not scrub accidental secret occurrences from captured child logs.
- **Planned Fix**:
  - Use a short safe socket base directory (falling back to `/tmp` with atomic `0o700` creation if `temp_dir()` > 80 bytes), shell-escape single quotes (`'\''`), flush socket writes cleanly, and verify passwords with quotes, backslashes, `$`, spaces, leading `-`, and Unicode.
  - Cap wrong password attempts at 3 per prompt (disabling further `sudo -S` calls on that sheet to prevent PAM lockout) and show `"Install without these"` immediately whenever non-admin tools can still be installed (hiding it when only admin tools were requested or during admin uninstall).
  - Redact any active secret bytes from `exec` log/error strings before writing to disk or UI.

#### `[ ]` EX-24 (P0) — Preserve "usable after install" checklist & 10-language localization parity
- **Root Cause (`src/ready.rs:180-215`, `locales/*.json`, `tests/i18n.rs`)**:
  - `ready.rs` labeled `State::Broken` tools generically as `"Missing"` without showing `check.detail`, and every new UI button, sheet, warning, and error message must exist with exact placeholder parity and natural translations across all 10 supported languages (`en`, `vi`, `zh-Hans`, `ja`, `ko`, `es`, `fr`, `de`, `pt-BR`, `th`).
- **Planned Fix**:
  - Enhance `ready.rs` to display `Broken` diagnosis while keeping all permission/login/PATH setup steps and System Settings deep links intact.
  - Translate every new string across all 9 non-English `locales/*.json` catalogs and verify with `tests/i18n.rs` (zero missing keys, zero unused keys, zero untranslated English prose, zero unwrapped SwiftUI labels).
