# Checktoli Exception-Handling Audit & Fix Checklist

Comprehensive exception-handling audit and remediation of `braitoli/checktoli` covering mid-install failures, cancellation/termination, idempotent retries, atomic rollback and settings revocation, per-tool uninstallation, concurrency guards, askpass security, and 10-language localization parity.

---

## Summary Table (24 / 24 Fixed & Verified)

| ID | Priority | Category | Title | Status |
|---|---|---|---|---|
| EX-01 | P0 | 1. Mid-Install Failure | Stalled download timeout, CDN HTTP/2 stream-reset HTTPS/1.1 recovery (`curl` 92/16/18/56), empty/HTML/`.pkg` archive detection, nested `.app` discovery, and partial file cleanup | `[x]` |
| EX-02 | P0 | 1. Mid-Install Failure | RAII DMG mount guard (`st_dev` mountpoint check + multi-stage `hdiutil`/`diskutil` detach) preventing leaked volumes on attach error, cancel, or busy unmount | `[x]` |
| EX-03 | P1 | 1. Mid-Install Failure | Actionable localized error classification (`ENOSPC`, Homebrew lock, permission denied, network/DNS/HTTP2 errors) | `[x]` |
| EX-04 | P0 | 1. Mid-Install Failure | Zero-fallback UI/core state: `phase == "failed"` never masked by green `"Ready to use"` even when an older/partial binary exists | `[x]` |
| EX-05 | P1 | 1. Mid-Install Failure | Dead-PID staging/temp/askpass sweep (`/Applications/.checktoli-*`, `checktoli-install-*`, `kt-ask-*`) after hard crashes | `[x]` |
| EX-06 | P0 | 2. Cancel / Stop / Quit | Cancellable, timeout-bounded `codesign` / `spctl` / `shasum` subprocesses and two-stage (`SIGTERM` -> `SIGKILL`) process-group termination | `[x]` |
| EX-07 | P1 | 2. Cancel / Stop / Quit | User-cancelled active and queued tools marked `"cancelled"` (`Stopped`) separately from `"failed"`, preserving already-completed tools | `[x]` |
| EX-08 | P0 | 2. Cancel / Stop / Quit | App quit and async-signal-safe POSIX self-pipe handler (`SIGTERM`/`SIGINT`/`SIGHUP`) cleaning process groups, DMG mounts, staging dirs, and askpass sockets | `[x]` |
| EX-09 | P1 | 2. Cancel / Stop / Quit | Immediate `"Stopping…"` feedback and per-row + toolbar `Stop` controls for single-tool and batch runs | `[x]` |
| EX-10 | P1 | 3. Retry | Dedicated single-tool `Retry` button and batch `Retry ({0})` toolbar action | `[x]` |
| EX-11 | P0 | 3. Retry | Strictly idempotent retry across shell profiles, stale DMG mounts, `.Trash`/stale CLI symlinks, and multi-formula `brew` partial repairs | `[x]` |
| EX-12 | P1 | 3. Retry | Sparkle appcast XML tag boundary & `<sparkle:deltas>` stripping preventing delta enclosure selection | `[x]` |
| EX-13 | P0 | 3. Retry | In-memory verified admin password 15-min TTL reuse on retry with live re-verification and clean re-prompt on expiry/skip/auth failure | `[x]` |
| EX-14 | P0 | 4. Rollback / Revoke | Atomic same-volume backup-before-replace & automatic rollback on `.app` install/upgrade failure (creating `~/.Trash` `0700` when absent) | `[x]` |
| EX-15 | P0 | 4. Rollback / Revoke | User-accessible Dock restore from saved backup plist with `persistent-apps` validation and `Backups/Restored/` archival | `[x]` |
| EX-16 | P1 | 4. Rollback / Revoke | Trackpad tap-to-click prior-state snapshot (`trackpad-prior.json`, including previously unset keys) and true previous-value revert | `[x]` |
| EX-17 | P0 | 4. Rollback / Revoke | Delimited `# >>> checktoli >>>` / `# <<< checktoli <<<` shell profile PATH management and clean revocation preserving 100% of user lines | `[x]` |
| EX-18 | P0 | 5. Uninstall | Per-tool Uninstall across all pack types (`.app`, Cask, Url, Sparkle, AppStore, Script CLI, Homebrew, Brew formulae, Npm) | `[x]` |
| EX-19 | P0 | 5. Uninstall | Running app detection and graceful quit (`osascript` quit + user-cancel `-128` abort + `LSUIElement` `SIGTERM` fallback) before removal | `[x]` |
| EX-20 | P0 | 5. Uninstall | Admin-owned `.app` / Homebrew uninstall via `Askpass`, strict post-uninstall `State::Missing` verification, and external-install detection | `[x]` |
| EX-21 | P1 | 5. Uninstall | Reverse-dependency & shared-runtime confirmation warnings (dependent pack tools + managed Homebrew formula/cask count) | `[x]` |
| EX-22 | P0 | 6. Concurrency & Security | Unified atomic busy guard preventing concurrent Install, Uninstall, Settings Apply/Rollback, `admin_password`, and `fix_path` races | `[x]` |
| EX-23 | P0 | 6. Concurrency & Security | Askpass hardening: >104-byte `$TMPDIR` `/tmp` fallback, single-quote escaping, special-char/Unicode passwords, 3-attempt lockout, and log redaction | `[x]` |
| EX-24 | P0 | 6. Localization & Setup | Per-tool `Set up` checklist (`Broken` diagnostic + System Settings deep links) and 100% parity across all 10 languages (731 keys/catalog) | `[x]` |

---

## Detailed Audit, Root Causes & Verified Fixes

### Category 1: Mid-Install Failure (`đang cài thì lỗi`)

#### `[x]` EX-01 (P0) — Stalled download hang, CDN HTTP/2 stream-reset recovery, corrupt/HTML/`.pkg` detection, nested `.app` discovery, and partial file cleanup
- **Root Cause (`src/tools.rs`)**:
  1. `download()` lacked `--speed-limit` / `--speed-time`, allowing half-open TCP drops to stall for 3600s, and did not retry over `--http1.1` when CDNs reset large HTTP/2 streams (reproduced on real hardware with `LarkSuite.app`: `curl: (92) HTTP/2 stream 1 was not closed cleanly: INTERNAL_ERROR`).
  2. Failed downloads left partial `work/download` files behind until directory teardown.
  3. `install_app()` checked only 2 bytes (`PK`) and passed empty files, HTML error pages, or `.pkg` (`xar!`) archives to `hdiutil attach`.
  4. `place()` looked only at `root.join(app)` (depth 0), missing `<Subfolder>/<App.app>` layouts.
- **Fix & Verification**:
  - Added `--speed-limit 1024 --speed-time 30 --retry-connrefused`, immediate partial-file deletion on error, and automatic HTTPS/1.1 (`--http1.1`) fallback when `curl` reports HTTP/2 stream errors (`16`/`18`/`56`/`92`).
  - Added `inspect_archive_header()` (rejecting 0-byte, HTML, and raw `.pkg` downloads) and `find_bundle_in_archive()` (depth 0 + depth 1 non-symlink directories).
  - Verified by `tools::tests::archive_header_and_nested_bundle_discovery_reject_bad_downloads`, `tests/exceptions.rs`, and real-Mac `E2E-4` + `E2E-6` (`LarkSuite.app` `147.0.7727.149` installed cleanly on `marketing03`).

#### `[x]` EX-02 (P0) — Leftover mounted DMG volume leak on attach error, cancel, or busy unmount
- **Root Cause (`src/tools.rs`)**:
  - Early `?` return from `hdiutil attach` skipped `hdiutil detach`; `detach` had no timeout or fallback; mount check used `read_dir().next().is_some()` instead of POSIX `st_dev` comparison and left `work/download` on disk if `mnt` stayed busy.
- **Fix & Verification**:
  - Implemented `is_mountpoint()` (`st_dev` comparison), multi-stage `detach_dmg()` (`hdiutil detach` -> `-force` -> `diskutil unmount force`), and RAII `DmgGuard` registered in `ACTIVE` *before* `hdiutil attach`.
  - Unconditionally deletes `work/download` and `work/out` during `cleanup_work_dir()`.
  - Verified by `tools::tests::real_dmg_mount_detaches_cleanly_on_failure_and_leaves_no_mount` and real-Mac `E2E-5`.

#### `[x]` EX-03 (P1) — Actionable error classification for package/system failures
- **Root Cause (`src/tools.rs`)**:
  - Raw command tail did not translate disk-full (`ENOSPC`), Homebrew lock contention, permission denied, or network/DNS/HTTP2 exit codes into clear localized explanations.
- **Fix & Verification**:
  - Added `classify_exec_failure()` mapping `No space left on device`, `has already locked`, `Permission denied`, sudo auth rejections, and `curl` network exit codes (`6, 7, 16, 18, 28, 35, 56, 60, 92`) into localized messages while preserving full diagnostics in `install.log`.
  - Verified by `tools::tests::failed_command_redacts_secrets_classifies_errors_and_kills_child_tree_on_cancel` and real-Mac `E2E-4`.

#### `[x]` EX-04 (P0) — Zero-fallback UI/core state: `phase == "failed"` never masked by green `"Ready to use"`
- **Root Cause (`app/Core.swift`, `app/Tools.swift`, `src/tools.rs`)**:
  - `ToolItem.complete` checked `state == "installed" && onPath` without excluding `phase == "failed"`, causing failed upgrades/post-steps or failed uninstalls to display a green checkmark and hide `Retry`.
- **Fix & Verification**:
  - Updated `ToolItem.complete` to `state == "installed" && onPath && phase != "failed"`, prioritized `failed` and `cancelled` badges/buttons in `ToolsView`, and rolled back broken `.app` placements in `place_into()`.

#### `[x]` EX-05 (P1) — Dead-PID staging directory leaks after crashes
- **Root Cause (`src/tools.rs`, `src/admin.rs`)**:
  - Previous crashes or `SIGKILL` left `/Applications/.checktoli-<dead_pid>*`, `checktoli-install-<dead_pid>-*`, and `kt-ask-<dead_pid>-*` behind indefinitely.
- **Fix & Verification**:
  - Added `tools::sweep_stale_artifacts()` and `admin::sweep_stale()` verifying `admin::pid_alive(pid)` (`kill(pid, 0)` / `ESRCH`) and detaching/removing dead-PID directories owned by the current user.
  - Verified by `tests/exceptions.rs::askpass_socket_cleanup_dead_pid_sweep_and_core_concurrency_guards_hold`.

---

### Category 2: Cancel / Stop / App Quit Mid-Install (`đang cài thì dừng`)

#### `[x]` EX-06 (P0) — Cancellable `codesign` / `spctl` / `shasum` and two-stage process-group termination
- **Root Cause (`src/tools.rs`)**:
  - `codesign`, `spctl`, and `shasum` ran uncancellably without process-group tracking, stalling Stop/Quit up to 45s on large apps; `exec()` sent immediate `SIGKILL`, preventing `brew`/`hdiutil` lock cleanup.
- **Fix & Verification**:
  - Routed `shasum`, `codesign`, and `spctl` through `run_cancellable()` (40ms cancel polling in `.process_group(0)`), and implemented `terminate_pgid()` (`SIGTERM` with 800ms grace period followed by `SIGKILL`).
  - Verified by `failed_command_redacts_secrets_classifies_errors_and_kills_child_tree_on_cancel` (grandchild PID termination verified) and real-Mac `E2E-5` (batch stopped in 1.56s).

#### `[x]` EX-07 (P1) — Distinguish user-cancelled tools (`"cancelled"`) from errors (`"failed"`)
- **Root Cause (`src/tools.rs`, `app/Tools.swift`)**:
  - Active interrupted tools were marked `"failed"` and counted under `"Could not install"`.
- **Fix & Verification**:
  - Introduced `ExecErr::Cancelled`; both the active interrupted tool and queued unstarted tools transition to `phase = "cancelled"` (`Stopped`) while completed tools stay `phase = "done"`. Summary displays `Stopped: {0}` separately.
  - Verified on `marketing03` in `E2E-5` (`shear` stayed `done`/`installed`; active `libreoffice` and queued `uv` became `cancelled`/`missing`).

#### `[x]` EX-08 (P0) — App quit and POSIX signal (`SIGTERM`/`SIGINT`/`SIGHUP`) cleanup
- **Root Cause (`src/core.rs`)**:
  - `quit` did not wipe held in-memory `SessionAdmin` credentials, and POSIX termination signals bypassed `applicationWillTerminate`.
- **Fix & Verification**:
  - Added async-signal-safe POSIX self-pipe signal handler (`SIGINT`, `SIGTERM`, `SIGHUP`) waking a cleanup thread that calls `tools::emergency_cleanup()` (terminating active `pgids`, detaching active DMGs, removing staging dirs and `kt-ask-*` sockets), and wiped `SessionAdmin` on `quit`.
  - Verified on `marketing03` in `E2E-8` (`SIGTERM` on live `Checktoli.app` exited cleanly with zero temp/askpass residue).

#### `[x]` EX-09 (P1) — Single-tool and batch cancellation UX clarity
- **Root Cause (`app/Tools.swift`, `src/core.rs`)**:
  - No `"Stopping…"` transition state and no per-row `Stop` button on the active running tool.
- **Fix & Verification**:
  - Exposed `cancelling` boolean in `ToolState` JSON and added `Stop` / `Stopping…` controls in both the top toolbar and the active tool row.

---

### Category 3: Retry (`thử lại`)

#### `[x]` EX-10 (P1) — Dedicated single-tool `Retry` button and batch `Retry ({0})` toolbar flow
- **Root Cause (`app/Tools.swift`)**:
  - Failed, stopped, and broken tools lacked a dedicated `Retry` action and toolbar batch retry button.
- **Fix & Verification**:
  - Added `ToolItem.retryable`, row-level `Retry` button, `ToolSetupSheet` `Retry` action for broken installs, and toolbar `Retry ({0})` button.

#### `[x]` EX-11 (P0) — Strictly idempotent retry across shell profiles, DMG mounts, CLI symlinks, and multi-formula `brew`
- **Root Cause (`src/shellpath.rs`, `src/tools.rs`)**:
  - Duplicate profile writers, ineffective PATH additions left behind on failure, `work/mnt` deleted before detaching, `.Trash`-pointing CLI symlinks not refreshed, and broken sibling formulae skipped when one formula was missing.
- **Fix & Verification**:
  - Unified all profile updates under `shellpath` markers with rollback on failed `ensure()`, detached `mnt` before work-dir cleanup with monotonic sequence IDs, refreshed stale/Trash bundle symlinks in `link_cli()`, and probed each formula in `install_brew()` to `reinstall` broken binaries alongside `install`ing missing ones.
  - Verified by unit/integration tests and real-Mac `E2E-6` idempotent retry run.

#### `[x]` EX-12 (P1) — Sparkle appcast XML tag boundary & delta exclusion
- **Root Cause (`src/tools.rs`)**:
  - Unbounded `split_once("url=\"")` could cross `>` into `<sparkle:deltas>`.
- **Fix & Verification**:
  - Stripped `<sparkle:deltas>...</sparkle:deltas>` blocks first and bounded attribute parsing strictly within each `<enclosure ...>` tag.
  - Verified by `tools::tests::appcast_gives_the_full_download_and_never_falls_into_deltas`.

#### `[x]` EX-13 (P0) — In-memory verified admin password TTL reuse on retry
- **Root Cause (`src/core.rs`, `src/admin.rs`)**:
  - `start_install` immediately consumed (`take()`) the verified password, forcing re-entry on every retry.
- **Fix & Verification**:
  - Added `SessionAdmin` holding `(Arc<Secret>, Instant)` with a 15-minute TTL, live `sudo` re-verification after 5s, and automatic invalidation on auth error, explicit skip (`adminMode == "skip"`), `admin_forget`, or `quit`.
  - Verified by `admin::tests::session_admin_caps_wrong_attempts_and_reuses_until_expired_or_invalidated` and real-Mac `E2E-6`.

---

### Category 4: Rollback / Undo / Revoke (`thu hồi`)

#### `[x]` EX-14 (P0) — Atomic same-volume backup-before-replace & rollback on `.app` install/upgrade failure
- **Root Cause (`src/tools.rs`)**:
  - Moving old `.app` copies directly to `~/.Trash` failed with `ENOENT` when `~/.Trash` did not exist on fresh accounts (or `EXDEV` across volumes) and had no rollback if replacement or `app_cli` verification failed.
- **Fix & Verification**:
  - Stages and verifies new `.app` in `<dest_dir>/.checktoli-<pid>-<seq>/staged/`, moves existing `.app` to same-volume `backup/`, atomically renames `staged` -> `dest`, runs full `check_bundle_for_tool()` (including `app_cli --version`), and atomically restores `backup` -> `dest` on any failure (or removes broken new `.app` on fresh install failure). Creates `~/.Trash` (`0700`) automatically when retiring replaced backups.
  - Verified by `tools::tests::atomic_place_creates_missing_trash_and_rolls_back_working_app_on_bad_upgrade`.

#### `[x]` EX-15 (P0) — User-accessible Dock restore from Checktoli's saved backup plist
- **Root Cause (`src/setup.rs`, `app/Setup.swift`)**:
  - `dock-*.plist` backups were saved in `~/Library/Application Support/Checktoli/Backups` with no UI or core action to validate and restore them.
- **Fix & Verification**:
  - Added `has_dock_backup()`, `validate_dock_plist()` (requiring `persistent-apps` array), and `restore_dock()` (importing the original pre-Checktoli backup plist, restarting `Dock`, and archiving consumed backups into `Backups/Restored/`), wired to `"Restore previous Dock"` in `DefaultsSheet`.
  - Verified by `setup::tests` and real-Mac `E2E-7` on `marketing03`.

#### `[x]` EX-16 (P1) — Trackpad tap-to-click prior-state snapshot and true previous-value revert
- **Root Cause (`src/setup.rs`)**:
  - `enable_tap_to_click()` overwrote 4 `defaults` keys without recording prior values or prior key absence.
- **Fix & Verification**:
  - Added `TrackpadEntry` snapshot (`Backups/trackpad-prior.json`) saved before Checktoli's first write, and `revert_tap_to_click()` restoring exact prior values or `defaults delete` for previously unset keys + `activateSettings -u`, wired to `"Revert trackpad setting"` in `DefaultsSheet`.
  - Verified by `setup::tests::trackpad_snapshot_roundtrips_and_restores_both_set_and_unset_keys` and `tests/exceptions.rs`.

#### `[x]` EX-17 (P0) — Delimited `# >>> checktoli >>>` / `# <<< checktoli <<<` shell profile PATH management and clean revocation
- **Root Cause (`src/shellpath.rs`, `src/tools.rs`)**:
  - Bare lines appended to shell profiles could not be distinguished from user lines for safe removal.
- **Fix & Verification**:
  - Enclosed all Checktoli-managed PATH and `brew shellenv` additions in `# >>> checktoli >>>` ... `# <<< checktoli <<<` blocks via atomic temp-file renames preserving permissions, and implemented `shellpath::revoke_all()` wired to `"Remove Checktoli PATH entries"` in `DefaultsSheet`.
  - Verified by `shellpath::tests` (including malformed unclosed marker safety) and real-Mac `E2E-7` on `marketing03` (custom sentinel line in `~/.zprofile` preserved byte-for-byte).

---

### Category 5: Uninstall (`gỡ cài đặt`)

#### `[x]` EX-18 (P0) — Per-tool Uninstall across all pack install types
- **Root Cause (`src/tools.rs`, `src/core.rs`, `app/Tools.swift`, `app/Setup.swift`)**:
  - No per-tool uninstall capability existed.
- **Fix & Verification**:
  - Implemented `uninstall_info` preflight, `UninstallSheet` confirmation dialog, and `Installer::run_uninstall` supporting `.app` bundles (`Cask`, `Url`, `Sparkle`, `AppStore`, hybrid `Script`), CLI symlinks (including chained symlinks), `Script` CLIs (`agy`, `claude`, `uv`+`uvx`), `Brew` formulae (`node`, `ffmpeg`, `docker` + `colima stop` + `.docker/config.json` plugin cleanup), `Npm` global packages (`hyperframes`), `Homebrew` (`uninstall.sh --non-interactive` + managed `brew shellenv` removal), unused managed PATH cleanup, and `confirmed.json` reset.
  - Verified on `marketing03` in `E2E-3` across `shear`, `orca`, `uv`, `hyperframes`, and `libreoffice`.

#### `[x]` EX-19 (P0) — Running app detection and graceful quit before removal
- **Root Cause**:
  - Removing a running `.app` risks losing unsaved user work or leaving orphan processes.
- **Fix & Verification**:
  - `quit_app_before_uninstall()` detects active processes under `<App.app>/Contents/MacOS/`, asks the app to quit via `osascript` (`tell application id "..." to quit`), aborts immediately if the user cancels (`-128`), sends `SIGTERM` for headless `LSUIElement` agents/helpers, and refuses to delete if a foreground app still stays open.
  - Verified on `marketing03` in `E2E-3` (`Shear.app` launched live, detected `running: true`, cleanly quit, and uninstalled in 2.1s).

#### `[x]` EX-20 (P0) — Admin-owned `.app` / Homebrew uninstall via `Askpass`, post-uninstall verification, and external-install detection
- **Root Cause**:
  - Root-owned `/Applications/*.app` bundles and Homebrew require `sudo`, and externally installed binaries (e.g. non-Homebrew `/usr/local/bin/docker`) cannot be removed via `brew uninstall`.
- **Fix & Verification**:
  - Added `uninstall_needs_admin()` to prompt `PasswordSheet` automatically when needed, validated bundle paths strictly under `/Applications` or `~/Applications` before privileged removal, surfaced explicit external-management guidance for non-Homebrew binaries, and enforced `check(tool).state == State::Missing` post-check before reporting `Uninstalled`.

#### `[x]` EX-21 (P1) — Reverse-dependency & shared-runtime confirmation warnings
- **Root Cause**:
  - Uninstalling `brew` or `node` impacts dependent installed tools without warning.
- **Fix & Verification**:
  - `uninstall_info` computes installed reverse dependents in the pack plus total managed Homebrew formula/cask counts (`Cellar` + `Caskroom`) and displays orange warnings in `UninstallSheet`.
  - Verified on `marketing03` in `E2E-2` (`node` -> `["HyperFrames CLI"]`; `brew` -> `["Node.js + npm", "FFmpeg + ffprobe", "Docker + Colima"]` + `"Homebrew currently manages 40 packages on this Mac..."`).

---

### Category 6: Concurrency, State Machine, Security & Localization Edge Cases

#### `[x]` EX-22 (P0) — Unified operation guard preventing concurrent conflicting operations
- **Root Cause (`src/core.rs`)**:
  - Settings mutations (`setup`), `admin_password`, and `fix_path` could race against an active background install/uninstall.
- **Fix & Verification**:
  - Gated all mutating routes (`install`, `uninstall`, `setup` actions, `admin_password`, `ready_act` `fix_path`, and `fresh` tool re-scans) behind `installer.busy` with RAII `BusyGuard`, disabling conflicting UI buttons while `busy`.
  - Verified by `core::tests::concurrency_guard_blocks_conflicting_operations_while_installer_is_busy` and real-Mac `E2E-5`.

#### `[x]` EX-23 (P0) — Askpass security hardening: socket path fallback/escaping, special characters, 3-attempt cap, and log redaction
- **Root Cause (`src/admin.rs`, `src/tools.rs`, `app/Setup.swift`)**:
  - Deep or single-quote `$TMPDIR` broke 104-byte Unix domain socket limits or shell quoting; unlimited wrong password attempts risked macOS PAM account lockout; child logs lacked secret redaction.
- **Fix & Verification**:
  - Added `/tmp` fallback when `$TMPDIR` exceeds `sun_path` budget, single-quote escaping (`'\''`), trailing paste CR/LF stripping (preserving leading/trailing spaces, quotes, `\`, `$`, backticks, and Unicode), 3-attempt cap (`MAX_WRONG_ATTEMPTS = 3`), and automatic `Secret::redact()` scrubbing across all `Installer` logs and errors.
  - Verified by `admin::tests`, `tools::tests`, and real-Mac `E2E-6` (3 wrong attempts -> `locked: true`, 4th attempt blocked, real admin password verified after reset, zero password occurrence in `~/Library/Logs/Checktoli/install.log`).

#### `[x]` EX-24 (P0) — Preserve "usable after install" checklist & 10-language localization parity
- **Root Cause (`src/ready.rs`, `locales/*.json`, `tests/i18n.rs`)**:
  - `State::Broken` tools needed clear failure details inside `ToolSetupSheet`, and all 58 new UI/error strings required complete translations across all 10 languages.
- **Fix & Verification**:
  - Updated `ready.rs` to show `Broken install: {0}` with a 1-click `Retry` action while preserving every System Settings deep link and numbered permission guide.
  - Updated all 9 non-English `locales/*.json` catalogs (`vi`, `zh-Hans`, `ja`, `ko`, `es`, `fr`, `de`, `pt-BR`, `th`) to 731 keys each; verified by all 6 tests in `tests/i18n.rs` and live 10-language switching in `E2E-1` on `marketing03`.

---

## Real-Machine E2E Verification Summary (`marketing03`)

- **Machine**: `marketing03-macmini.local` (`Mac mini`, `arm64`, macOS `26.7.5` Build `25G450`)
- **Scenarios Executed & Passed**:
  - `E2E-1`: 23-tool inspection and live rendering parity across all 10 languages (`en`, `vi`, `zh-Hans`, `ja`, `ko`, `es`, `fr`, `de`, `pt-BR`, `th`) with zero raw token leaks.
  - `E2E-2`: Reverse-dependency warnings verified for `node` (`HyperFrames CLI`) and `brew` (`Node.js + npm`, `FFmpeg + ffprobe`, `Docker + Colima`, plus 40 managed Homebrew packages warning).
  - `E2E-3`: Live running `Shear.app` detected (`running: true`), gracefully quit, and uninstalled; `orca` (`.app` + `~/.local/bin/orca`), `uv` (`uv` + `uvx`), `hyperframes` (`npm -g`), and `libreoffice` (`Cask`) cleanly uninstalled and verified `missing`.
  - `E2E-4`: Simulated mid-install network drop (`127.0.0.1:1`) reported actionable `"Downloading failed: network error (...)"`, kept state `missing` (zero false Ready), and left zero partial temp files.
  - `E2E-5`: Multi-tool batch `[shear, libreoffice, uv]` stopped mid-download in `1.56s`; concurrency guard blocked concurrent `setup` and `admin_password` calls; completed `shear` stayed `installed`/`done`, interrupted `libreoffice` and queued `uv` became `cancelled`/`missing`, with zero leaked DMG mounts or `/Applications/.checktoli-*` folders.
  - `E2E-6`: 3-attempt wrong-password lockout (`locked: true` on attempt 3, blocking attempt 4), real admin password verification after reset with zero password leakage in `install.log`, full retry recovery of `[lark, libreoffice, orca, uv, hyperframes]` (including `LarkSuite.app` `147.0.7727.149` succeeding via HTTPS/1.1 recovery), and idempotent re-run skipping all installed tools.
  - `E2E-7`: Dock `apply` -> `restore_dock` -> `apply` verified with `Backups/Restored/` archival; `# >>> checktoli >>>` shell PATH revocation verified in `~/.zprofile` preserving custom user lines byte-for-byte; all 12 CLI commands verified reachable in a fresh `/bin/zsh -l -i` login shell.
  - `E2E-8`: Universal `/Applications/Checktoli.app` verified with `codesign --verify --strict`, launched live to render the SwiftUI Tools window snapshot, and terminated cleanly via `SIGTERM` with zero leftover `kt-ask-*` or `checktoli-install-*` directories.
- **Hardware Limitation Note**: `marketing03` is a desktop Mac mini without a built-in MacBook trackpad, so physical laptop trackpad hardware tap-to-click actuation was not tested on physical MacBook hardware; trackpad preference snapshot (`trackpad-prior.json`), `defaults write`/`delete` command generation, and corrupt-backup rejection were verified via automated unit and integration tests.
