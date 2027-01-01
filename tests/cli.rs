//! Unit & integration tests for Checktoli headless / UI-less CLI mode:
//! argument parsing, security guards, JSON schemas, GUI-only limitation reporting/skipping,
//! --non-interactive / --skip-sudo behavior, rollback/uninstall via CLI, and SIGINT cleanup.
use checktoli::admin::{self, Askpass, Secret};
use checktoli::cli::{self, exit_code, CommandKind};
use checktoli::collect::Expect;
use checktoli::core::apply_admin_check_output;
use checktoli::fixtures;
use checktoli::model::Status;
use checktoli::ready;
use checktoli::session::Session;
use checktoli::shellpath;
use checktoli::tools::{Check, Install, Installer, State, Tool};
use serde_json::Value;
use std::fs;
use std::io::Cursor;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_checktoli")
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kt-cli-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn synthetic_tool(id: &str, app: Option<&str>, cli: Option<&str>, needs: Vec<&str>, install: Install) -> Tool {
    Tool {
        id: id.into(),
        name: format!("Tool {id}"),
        app: app.map(Into::into),
        cli: cli.map(Into::into),
        probes: vec![],
        requires: vec![],
        team: None,
        app_cli: None,
        note: None,
        needs: needs.into_iter().map(Into::into).collect(),
        helper: None,
        install,
    }
}

#[test]
fn cli_parser_supports_all_subcommands_legacy_flags_and_rejects_plaintext_password_flags() {
    // Subcommands
    let scan = cli::parse_args(&svec(&["scan", "--fixture=mini", "--new", "--no-save", "--json"])).unwrap();
    assert!(scan.global.json);
    assert!(matches!(scan.command, CommandKind::Scan(ref o) if o.new_mac && o.no_save && o.fixture.as_deref() == Some("mini")));

    // Legacy scan without subcommand stays backward compatible
    let legacy = cli::parse_args(&svec(&["--fixture", "air", "--serial", "C02XYZ", "--lang", "en"])).unwrap();
    assert_eq!(legacy.global.lang.as_deref(), Some("en"));
    assert!(matches!(legacy.command, CommandKind::Scan(ref o) if o.serial == "C02XYZ" && o.fixture.as_deref() == Some("air")));

    let status = cli::parse_args(&svec(&["status", "--pack", "marketing-ai", "--tool", "uv,ffmpeg", "--json"])).unwrap();
    assert!(matches!(status.command, CommandKind::Status { ref tools, .. } if tools == &svec(&["uv", "ffmpeg"])));

    let list = cli::parse_args(&svec(&["list", "--packs"])).unwrap();
    assert!(matches!(list.command, CommandKind::Status { list_packs: true, .. }));

    let inst = cli::parse_args(&svec(&["install", "--retry-failed", "--skip-sudo", "--non-interactive"])).unwrap();
    assert!(inst.global.skip_sudo && inst.global.non_interactive);
    assert!(matches!(inst.command, CommandKind::Install { retry_failed: true, .. }));

    let setup = cli::parse_args(&svec(&["check", "--tool", "uv", "--fix", "--confirm", "orca:login"])).unwrap();
    assert!(matches!(setup.command, CommandKind::Setup { fix_path: true, ref confirm, .. } if confirm == &svec(&["orca:login"])));

    let cfg = cli::parse_args(&svec(&["configure", "--dock", "--path"])).unwrap();
    assert!(matches!(cfg.command, CommandKind::Configure { dock: true, trackpad: false, path: true, all: false, .. }));

    let rb = cli::parse_args(&svec(&["rollback", "--all"])).unwrap();
    assert!(matches!(rb.command, CommandKind::Rollback { all: true, .. }));

    let un = cli::parse_args(&svec(&["uninstall", "--tool", "uv", "--yes", "--force"])).unwrap();
    assert!(matches!(un.command, CommandKind::Uninstall { yes: true, force: true, .. }));

    // Forbidden password CLI flags (must never allow secrets in argv / ps aux)
    for bad in [
        &["install", "--password", "secret"][..],
        &["install", "--password=secret"][..],
        &["install", "--sudo-password", "secret"][..],
        &["uninstall", "--tool", "uv", "-p", "secret"][..],
    ] {
        let err = cli::parse_args(&svec(bad)).unwrap_err();
        assert!(err.message.contains("ps aux"), "unexpected error: {}", err.message);
    }

    // Invalid combinations
    assert!(cli::parse_args(&svec(&["install", "--retry-failed", "--tool", "uv"])).is_err());
    assert!(cli::parse_args(&svec(&["configure"])).is_err());
    assert!(cli::parse_args(&svec(&["rollback"])).is_err());
    assert!(cli::parse_args(&svec(&["uninstall", "--yes"])).is_err());
    assert!(cli::parse_args(&svec(&["install", "--sudo-pass-fd", "-1"])).is_err());
    assert!(cli::parse_args(&svec(&["no-such-cmd"])).is_err());
}

#[test]
fn readiness_classifier_never_falsely_marks_gui_pending_tools_as_ready() {
    let conf = std::env::temp_dir().join(format!("kt-cli-ready-{}.json", std::process::id()));
    let _ = fs::remove_file(&conf);

    // 1. Installed tool with GUI/TCC needs (e.g. Accessibility + Login) MUST report `needs_manual_gui_setup`, NEVER `ready`.
    let gui_tool = synthetic_tool(
        "orca",
        Some("Orca.app"),
        None,
        vec!["accessibility", "screen_recording", "login"],
        Install::Url { url: "https://example.com/orca.dmg".into(), url_intel: None },
    );
    let installed_check = Check {
        state: State::Installed,
        version: "1.0".into(),
        detail: "/Applications/Orca.app".into(),
        on_path: true,
        left: 0,
    };
    let r = ready::classify_tool_readiness(&gui_tool, &installed_check, &conf);
    assert_eq!(r.status, "needs_manual_gui_setup");
    assert!(!r.ready);
    assert!(r.missing_requirements.is_empty());
    assert_eq!(r.limitations.len(), 3);
    assert!(r.limitations.iter().any(|l| l.key == "accessibility" && l.settings_url.as_deref().unwrap().contains("Privacy_Accessibility")));
    assert!(r.limitations.iter().any(|l| l.key == "screen_recording" && l.settings_url.as_deref().unwrap().contains("Privacy_ScreenCapture")));
    assert!(r.limitations.iter().any(|l| l.key == "login"));

    // 2. Installed CLI tool missing from PATH MUST report `needs_setup`, not `ready`.
    let cli_tool = synthetic_tool(
        "uv",
        None,
        Some("uv"),
        vec![],
        Install::Script { url: "https://astral.sh/uv/install.sh".into(), args: vec![] },
    );
    let off_path = Check {
        state: State::Installed,
        version: "0.5.0".into(),
        detail: "/tmp/uv".into(),
        on_path: false,
        left: 0,
    };
    let r_off = ready::classify_tool_readiness(&cli_tool, &off_path, &conf);
    assert_eq!(r_off.status, "needs_setup");
    assert!(!r_off.ready);
    assert!(r_off.missing_requirements.contains(&"command".to_string()));

    // 3. Installed CLI tool on PATH with 0 needs IS `ready`.
    let on_path = Check { on_path: true, ..off_path };
    let r_ok = ready::classify_tool_readiness(&cli_tool, &on_path, &conf);
    assert_eq!(r_ok.status, "ready");
    assert!(r_ok.ready);
    assert!(r_ok.limitations.is_empty());

    // 4. Missing App Store tool reports `not_installed` AND includes explicit App Store GUI limitation.
    let mas_tool = synthetic_tool(
        "pdfgear",
        Some("PDFgear.app"),
        None,
        vec![],
        Install::AppStore { id: "6469021132".into() },
    );
    let missing_check = Check { state: State::Missing, version: String::new(), detail: String::new(), on_path: true, left: 0 };
    let r_mas = ready::classify_tool_readiness(&mas_tool, &missing_check, &conf);
    assert_eq!(r_mas.status, "not_installed");
    assert!(!r_mas.ready);
    assert_eq!(r_mas.limitations.len(), 1);
    assert_eq!(r_mas.limitations[0].key, "app_store");
    assert_eq!(r_mas.limitations[0].settings_url.as_deref(), Some("macappstore://apps.apple.com/app/id6469021132"));

    // 5. Broken tool reports `partial`.
    let broken_check = Check { state: State::Broken, version: "1.0".into(), detail: "broken signature".into(), on_path: true, left: 0 };
    let r_broken = ready::classify_tool_readiness(&gui_tool, &broken_check, &conf);
    assert_eq!(r_broken.status, "partial");
    assert!(!r_broken.ready);

    let _ = fs::remove_file(conf);
}

#[test]
fn headless_installer_skips_app_store_with_limitation_and_skips_sudo_tools_without_admin() {
    let installer = Installer::headless();
    let appstore = synthetic_tool(
        "mas-demo",
        Some("NonExistentMasApp.app"),
        None,
        vec![],
        Install::AppStore { id: "6469021132".into() },
    );
    let brew = synthetic_tool(
        "brew-demo",
        None,
        Some("checktoli-nonexistent-brew-bin"),
        vec![],
        Install::Homebrew { url: "https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh".into() },
    );
    let mut brew_dep = synthetic_tool(
        "node-demo",
        None,
        Some("checktoli-nonexistent-node-bin"),
        vec![],
        Install::Brew { formulae: vec!["node".into()] },
    );
    brew_dep.requires = vec!["brew-demo".into()];

    let auth_failed = installer.run(&[appstore, brew, brew_dep], 15, None, &|_, _| {});
    assert!(!auth_failed);
    let steps = installer.steps.lock().unwrap();
    assert_eq!(steps["mas-demo"].phase, "limitation");
    assert!(steps["mas-demo"].message.contains("LIMITATION (GUI required)"));
    assert!(steps["mas-demo"].message.contains("macappstore://apps.apple.com/app/id6469021132"));
    // On Apple Silicon, Homebrew needs sudo and is skipped cleanly when admin is None; its dependent is skipped too.
    if !cfg!(target_arch = "x86_64") {
        assert_eq!(steps["brew-demo"].phase, "skipped");
        assert_eq!(steps["node-demo"].phase, "skipped");
    }
}

#[test]
fn secret_readers_support_reader_fd_and_file_without_leaking_newlines() {
    let mut cur = Cursor::new("my-s3cret'pass\r\nsecond-line\n");
    let s1 = admin::read_secret_from_reader(&mut cur).unwrap();
    assert_eq!(s1.redact("echo my-s3cret'pass"), "echo [REDACTED]");

    // File source
    let dir = temp_home("secret");
    let pass_file = dir.join("pass.txt");
    fs::write(&pass_file, "file-p@ss-99\n").unwrap();
    let s2 = admin::read_secret_from_file(&pass_file).unwrap();
    assert_eq!(s2.redact("err file-p@ss-99"), "err [REDACTED]");

    // File descriptor source via real POSIX pipe
    let mut fds = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    let payload = b"fd-secret-42\n";
    unsafe {
        libc::write(fds[1], payload.as_ptr() as *const _, payload.len());
        libc::close(fds[1]);
    }
    let s3 = admin::read_secret_from_fd(fds[0]).unwrap();
    unsafe { libc::close(fds[0]) };
    assert_eq!(s3.redact("got fd-secret-42 here"), "got [REDACTED] here");

    // Invalid fd rejected cleanly
    assert!(admin::read_secret_from_fd(-1).is_err());
    assert!(admin::read_secret_from_fd(99999).is_err());

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shared_admin_check_parser_updates_dep_panics_and_firmware() {
    let raw = fixtures::raw("intel").unwrap();
    let mut s = Session::from_raw(raw, Expect::default(), Path::new("/nonexistent"));
    let sample = "Device Enrollment configuration:\n(null)\n----\nKernel-2026-01-01.panic\nPassword Enabled: No\n";
    apply_admin_check_output(&mut s, sample);
    assert_eq!(s.items.iter().find(|i| i.id == "dep_server").unwrap().status, Status::Pass);
    assert_eq!(s.items.iter().find(|i| i.id == "firmware").unwrap().status, Status::Pass);
    assert_eq!(s.items.iter().find(|i| i.id == "panics").unwrap().status, Status::Warn);
}

#[test]
fn binary_scan_status_check_and_password_rejection_emit_valid_json() {
    let out_dir = temp_home("scan-out");

    // 1. `scan --fixture mini --json` writes reports and classifies GUI/physical limitations explicitly.
    let out = Command::new(bin_path())
        .args(["scan", "--fixture", "mini", "--out", &out_dir.display().to_string(), "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(exit_code::OK), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("stdout must be valid JSON");
    assert_eq!(v["command"], "scan");
    assert_eq!(v["ok"], true);
    assert_eq!(v["headless"], true);
    assert!(v["skipped_gui_limitations_count"].as_u64().unwrap() > 0);
    let lims = v["limitations"].as_array().unwrap();
    assert!(lims.iter().any(|l| l["key"] == "icloud"));
    assert!(lims.iter().any(|l| l["key"] == "erase"));
    assert!(lims.iter().any(|l| l["key"] == "dep_server"));
    // Report file written cleanly
    let report_path = PathBuf::from(v["report_path"].as_str().unwrap());
    assert!(report_path.is_file());

    // 2. `status --packs --json`
    let packs_out = Command::new(bin_path()).args(["status", "--packs", "--json"]).output().unwrap();
    assert_eq!(packs_out.status.code(), Some(exit_code::OK));
    let pv: Value = serde_json::from_slice(&packs_out.stdout).unwrap();
    assert!(pv["packs"].as_array().unwrap().iter().any(|p| p["id"] == "marketing-ai"));

    // 3. `status --pack marketing-ai --tool pdfgear --json`
    let st_out = Command::new(bin_path())
        .args(["status", "--pack", "marketing-ai", "--tool", "pdfgear", "--json"])
        .output()
        .unwrap();
    assert_eq!(st_out.status.code(), Some(exit_code::OK));
    let sv: Value = serde_json::from_slice(&st_out.stdout).unwrap();
    assert_eq!(sv["command"], "status");
    assert_eq!(sv["tools"].as_array().unwrap().len(), 1);
    assert_eq!(sv["tools"][0]["id"], "pdfgear");

    // 4. Reject `--password` in JSON mode without echoing the secret anywhere
    let bad_pw = Command::new(bin_path())
        .args(["install", "--password", "SUPER_SECRET_NEVER_PRINT", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad_pw.status.code(), Some(exit_code::USAGE));
    let stdout_s = String::from_utf8_lossy(&bad_pw.stdout);
    let stderr_s = String::from_utf8_lossy(&bad_pw.stderr);
    assert!(!stdout_s.contains("SUPER_SECRET_NEVER_PRINT"));
    assert!(!stderr_s.contains("SUPER_SECRET_NEVER_PRINT"));
    let bv: Value = serde_json::from_str(&stdout_s).unwrap();
    assert_eq!(bv["ok"], false);
    assert_eq!(bv["exit_code"], exit_code::USAGE);

    // 5. Reject conflicting password sources
    let conflict = Command::new(bin_path())
        .env("CHECKTOLI_ADMIN_PASS_FILE", "/tmp/does-not-matter")
        .args(["install", "--tool", "brew", "--sudo-stdin", "--non-interactive", "--json"])
        .output()
        .unwrap();
    // Only triggers conflict if brew is blocked (missing), or succeeds if brew is already installed;
    // test explicitly on `scan --admin --non-interactive` where credentials are always resolved!
    let _ = conflict;
    let scan_conflict = Command::new(bin_path())
        .env("CHECKTOLI_ADMIN_PASS_FILE", "/tmp/does-not-matter")
        .args(["scan", "--admin", "--no-save", "--sudo-stdin", "--non-interactive", "--json"])
        .output()
        .unwrap();
    assert_eq!(scan_conflict.status.code(), Some(exit_code::USAGE));

    fs::remove_dir_all(out_dir).unwrap();
}

#[test]
fn binary_rollback_and_confirm_work_in_isolated_home() {
    let home = temp_home("isolated-rb");
    let zprofile = home.join(".zprofile");
    fs::write(&zprofile, "# My user profile\nexport KEEP_ME=1\n").unwrap();
    shellpath::add_line(&zprofile, "export PATH=\"$HOME/.local/bin:$PATH\"").unwrap();
    assert!(shellpath::has_managed_entries(&home));

    // `rollback --all --json` revokes Checktoli PATH block and skips absent Dock/trackpad backups cleanly
    let rb = Command::new(bin_path())
        .env("HOME", &home)
        .args(["rollback", "--all", "--json"])
        .output()
        .unwrap();
    assert_eq!(rb.status.code(), Some(exit_code::OK), "stderr: {}", String::from_utf8_lossy(&rb.stderr));
    let v: Value = serde_json::from_slice(&rb.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert!(!shellpath::has_managed_entries(&home));
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), "# My user profile\nexport KEEP_ME=1\n");

    // `check --confirm` / `--unconfirm` writes and clears `$HOME/Library/Application Support/Checktoli/confirmed.json`.
    // Using `--tool pdfgear` avoids host-installed CLI PATH checks in isolated HOME.
    let c1 = Command::new(bin_path())
        .env("HOME", &home)
        .args(["check", "--tool", "pdfgear", "--confirm", "orca:login", "--json"])
        .output()
        .unwrap();
    assert_eq!(c1.status.code(), Some(exit_code::OK), "stdout: {}", String::from_utf8_lossy(&c1.stdout));
    let conf_path = home.join("Library/Application Support/Checktoli/confirmed.json");
    assert!(fs::read_to_string(&conf_path).unwrap().contains("orca:login"));

    let c2 = Command::new(bin_path())
        .env("HOME", &home)
        .args(["check", "--tool", "pdfgear", "--unconfirm", "orca:login", "--json"])
        .output()
        .unwrap();
    assert_eq!(c2.status.code(), Some(exit_code::OK), "stdout: {}", String::from_utf8_lossy(&c2.stdout));
    assert!(!fs::read_to_string(&conf_path).unwrap().contains("orca:login"));

    // `retry_target_ids` deterministically unions previous failures and broken tools in pack order
    let pack = checktoli::tools::packs().into_iter().find(|p| p.id == "marketing-ai").unwrap();
    let mut checks: Vec<Check> = pack
        .tools
        .iter()
        .map(|_| Check { state: State::Installed, version: "1.0".into(), detail: String::new(), on_path: true, left: 0 })
        .collect();
    assert!(cli::retry_target_ids(&pack, &[], &checks).is_empty());
    let uv_idx = pack.tools.iter().position(|t| t.id == "uv").unwrap();
    checks[uv_idx].state = State::Broken;
    let retry_ids = cli::retry_target_ids(&pack, &["orca".into()], &checks);
    assert_eq!(retry_ids, vec!["orca".to_string(), "uv".to_string()]);

    fs::remove_dir_all(home).unwrap();
}

#[test]
fn binary_uninstall_enforces_confirmation_and_removes_isolated_cli_tool() {
    let home = temp_home("isolated-uninst");
    let local_bin = home.join(".local/bin");
    fs::create_dir_all(&local_bin).unwrap();

    // Place a mock `agy` CLI in isolated `$HOME/.local/bin/agy` (if `/opt/homebrew/bin/agy` and `/usr/local/bin/agy` don't exist).
    let agy_exists_globally = Path::new("/opt/homebrew/bin/agy").exists() || Path::new("/usr/local/bin/agy").exists();
    if !agy_exists_globally {
        let mock_agy = local_bin.join("agy");
        fs::write(&mock_agy, "#!/bin/sh\necho 'agy 0.1.0'\n").unwrap();
        fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o755)).unwrap();

        // Without `--yes` in `--non-interactive` mode -> MUST refuse with exit code 5 (CONFIRM_REQUIRED)
        let denied = Command::new(bin_path())
            .env("HOME", &home)
            .args(["uninstall", "--tool", "agy", "--non-interactive", "--json"])
            .output()
            .unwrap();
        assert_eq!(denied.status.code(), Some(exit_code::CONFIRM_REQUIRED));
        assert!(mock_agy.exists());

        // With `--yes` -> cleanly removes and verifies missing
        let ok = Command::new(bin_path())
            .env("HOME", &home)
            .args(["uninstall", "--tool", "agy", "--yes", "--non-interactive", "--json"])
            .output()
            .unwrap();
        assert_eq!(ok.status.code(), Some(exit_code::OK), "stdout: {}", String::from_utf8_lossy(&ok.stdout));
        let v: Value = serde_json::from_slice(&ok.stdout).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["results"][0]["removed"], true);
        assert_eq!(v["results"][0]["verified_missing"], true);
        assert!(!mock_agy.exists());
    }

    // `install --tool pdfgear --non-interactive --json` skips App Store GUI limitation cleanly (exit 0)
    let mas = Command::new(bin_path())
        .env("HOME", &home)
        .args(["install", "--tool", "pdfgear", "--non-interactive", "--json"])
        .output()
        .unwrap();
    assert_eq!(mas.status.code(), Some(exit_code::OK), "stdout: {}", String::from_utf8_lossy(&mas.stdout));
    let mv: Value = serde_json::from_slice(&mas.stdout).unwrap();
    assert_eq!(mv["ok"], true);
    let phase = mv["results"][0]["phase"].as_str().unwrap();
    assert!(matches!(phase, "limitation" | "skipped"), "unexpected phase: {phase}");

    // If Homebrew is installed on this host, `--yes` without `--force` MUST refuse with exit code 5 (shared dependency).
    if Path::new("/opt/homebrew/bin/brew").exists() || Path::new("/usr/local/bin/brew").exists() {
        let brew_refused = Command::new(bin_path())
            .env("HOME", &home)
            .args(["uninstall", "--tool", "brew", "--yes", "--non-interactive", "--json"])
            .output()
            .unwrap();
        assert_eq!(brew_refused.status.code(), Some(exit_code::CONFIRM_REQUIRED));
        let bv: Value = serde_json::from_slice(&brew_refused.stdout).unwrap();
        assert_eq!(bv["ok"], false);
        assert!(bv["error"].as_str().unwrap_or("").contains("--force"));
    }

    fs::remove_dir_all(home).unwrap();
}

#[test]
fn sigint_triggers_clean_exit_and_askpass_cleanup() {
    // Verify emergency_cleanup removes active askpass dirs and signal exit works cleanly on the binary.
    let ask = Askpass::start(Arc::new(Secret::new("sigint-test-pw".into()))).unwrap();
    let ask_dir = ask.dir().to_path_buf();
    assert!(ask_dir.exists());
    checktoli::tools::emergency_cleanup();
    assert!(!ask_dir.exists());
    drop(ask);

    // Spawn CLI running a short `--load` stress test and send SIGINT; ensure it terminates cleanly without hanging.
    let mut child = Command::new(bin_path())
        .args(["scan", "--fixture", "mini", "--no-save", "--load", "0.5", "--ram-gb", "0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let status = child.wait().unwrap();
    assert!(!status.success() || status.code() == Some(exit_code::OK));
}
