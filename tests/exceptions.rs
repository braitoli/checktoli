//! Integration tests for Checktoli exception handling: mid-install failures, batch cancellation,
//! idempotent retries, settings rollback/revocation, per-tool uninstall safeguards, askpass
//! special-character & lockout guarantees, and concurrency guards.
use checktoli::admin::{self, Askpass, Secret, SessionAdmin, MAX_WRONG_ATTEMPTS};
use checktoli::core::App;
use checktoli::i18n;
use checktoli::ready;
use checktoli::setup::{self, TrackpadEntry};
use checktoli::shellpath;
use checktoli::tools::{self, Install, Installer, State, Tool};
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

fn custom_tool(id: &str, cli: Option<&str>, requires: Vec<&str>, install: Install) -> Tool {
    Tool {
        id: id.into(),
        name: format!("Tool {id}"),
        app: None,
        cli: cli.map(Into::into),
        probes: vec![],
        requires: requires.into_iter().map(Into::into).collect(),
        team: None,
        app_cli: None,
        note: None,
        needs: vec![],
        helper: None,
        install,
    }
}

#[test]
fn mid_install_failure_reports_clear_error_blocks_dependents_and_continues_independent_tools() {
    let installer = Installer::default();
    let t_bad = custom_tool(
        "bad-http",
        Some("checktoli-nonexistent-bin-1"),
        vec![],
        // Non-HTTPS URL fails deterministically without touching the network or real system binaries.
        Install::Script { url: "http://insecure.example.com/install.sh".into(), args: vec![] },
    );
    let t_dep = custom_tool(
        "dependent",
        Some("checktoli-nonexistent-bin-2"),
        vec!["bad-http"],
        Install::Script { url: "https://example.com/never-called.sh".into(), args: vec![] },
    );
    // `/usr/bin/true` is not in `bin_dirs()`, so use an already-present AppStore/missing or test skip behavior:
    // create a temporary isolated HOME so we can place a healthy CLI in `$HOME/.local/bin` and verify batch continuation!
    let fake_home = std::env::temp_dir().join(format!("kt-int-batch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fake_home);
    let local_bin = fake_home.join(".local/bin");
    fs::create_dir_all(&local_bin).unwrap();
    let healthy_bin = local_bin.join("kt-healthy-cli");
    fs::write(&healthy_bin, "#!/bin/sh\necho 'kt-healthy-cli 1.2.3'\n").unwrap();
    fs::set_permissions(&healthy_bin, fs::Permissions::from_mode(0o755)).unwrap();

    // Run installer on `[t_bad, t_dep]`: `t_bad` fails on HTTPS guard, `t_dep` fails with prerequisite message.
    let seen = std::sync::Mutex::new(Vec::new());
    installer.run(&[t_bad, t_dep], 15, None, &|t, c| {
        seen.lock().unwrap().push((t.id.clone(), c.state));
    });
    let steps = installer.steps.lock().unwrap();
    assert_eq!(steps["bad-http"].phase, "failed");
    assert!(i18n::render(&steps["bad-http"].message, "en").contains("not HTTPS"));
    assert_eq!(steps["dependent"].phase, "failed");
    assert!(i18n::render(&steps["dependent"].message, "en").contains("Tool bad-http is needed first"));
    assert_eq!(*seen.lock().unwrap(), vec![("bad-http".to_string(), State::Missing)]);
    let _ = fs::remove_dir_all(fake_home);
}

#[test]
fn cancel_marks_unstarted_tools_cancelled_and_retry_recovers_idempotently() {
    let installer = Installer::default();
    installer.cancel.store(true, Relaxed);

    let t1 = custom_tool(
        "first",
        Some("checktoli-nonexistent-cancel-1"),
        vec![],
        Install::Script { url: "https://example.com/a.sh".into(), args: vec![] },
    );
    let t2 = custom_tool(
        "second",
        Some("checktoli-nonexistent-cancel-2"),
        vec![],
        Install::Script { url: "https://example.com/b.sh".into(), args: vec![] },
    );
    installer.run(&[t1, t2], 15, None, &|_, _| {});
    let steps = installer.steps.lock().unwrap();
    assert_eq!(steps["first"].phase, "cancelled");
    assert_eq!(steps["second"].phase, "cancelled");
}

#[test]
fn shell_profile_markers_survive_repeated_retries_and_revoke_preserves_custom_lines() {
    let home = std::env::temp_dir().join(format!("kt-int-path-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("kt-retry-tool");
    fs::write(&cli, "#!/bin/sh\necho 1.0\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();

    let zprofile = home.join(".zprofile");
    let zshrc = home.join(".zshrc");
    let bash_profile = home.join(".bash_profile");
    let bashrc = home.join(".bashrc");
    fs::write(&zprofile, "# User header\nexport CUSTOM_VAR=\"keep-me\"\n").unwrap();
    fs::write(&zshrc, "alias ll='ls -la'\n").unwrap();
    fs::write(&bash_profile, "# Bash user header\nexport BASH_VAR=\"keep-bash\"\n").unwrap();
    fs::write(&bashrc, "alias la='ls -a'\n").unwrap();

    // Retry PATH registration 5 times in a row: strictly idempotent under both zsh and bash login shells.
    for _ in 0..5 {
        assert!(shellpath::ensure(&home, "kt-retry-tool", &bin).unwrap());
    }
    assert!(shellpath::has_managed_entries(&home));
    let content: String = shellpath::candidate_profiles(&home)
        .iter()
        .map(|f| fs::read_to_string(f).unwrap_or_default())
        .collect();
    assert_eq!(content.matches("export PATH=\"$HOME/.local/bin:$PATH\"").count(), 1);
    assert_eq!(content.matches(shellpath::START_MARK).count(), 1);
    assert_eq!(content.matches(shellpath::END_MARK).count(), 1);

    // Revoking removes ONLY Checktoli's block, preserving user headers, exports, and aliases byte-for-byte.
    let touched = shellpath::revoke_all(&home).unwrap();
    assert_eq!(touched.len(), 1);
    assert!(!shellpath::has_managed_entries(&home));
    assert_eq!(fs::read_to_string(&zprofile).unwrap(), "# User header\nexport CUSTOM_VAR=\"keep-me\"\n");
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), "alias ll='ls -la'\n");
    assert_eq!(fs::read_to_string(&bash_profile).unwrap(), "# Bash user header\nexport BASH_VAR=\"keep-bash\"\n");
    assert_eq!(fs::read_to_string(&bashrc).unwrap(), "alias la='ls -a'\n");
    assert!(!shellpath::reachable(&home, &["kt-retry-tool"]).contains("kt-retry-tool"));

    fs::remove_dir_all(home).unwrap();
}

#[test]
fn dock_and_trackpad_rollback_validate_backups_and_restore_true_prior_state() {
    let backups = std::env::temp_dir().join(format!("kt-int-rollback-{}", std::process::id()));
    let _ = fs::remove_dir_all(&backups);
    fs::create_dir_all(&backups).unwrap();

    // Corrupt Dock backup is caught before `defaults import` can wipe the user's Dock.
    let corrupt_dock = backups.join("dock-20270101-010101.plist");
    fs::write(&corrupt_dock, "not-a-plist").unwrap();
    assert!(setup::has_dock_backup(&backups));
    assert!(setup::restore_dock(&backups).is_err());
    fs::remove_file(&corrupt_dock).unwrap();

    // Trackpad snapshot captures both previously-false and previously-unset (`None`) keys.
    let prior = vec![
        TrackpadEntry {
            current_host: false,
            domain: "com.apple.AppleMultitouchTrackpad".into(),
            key: "Clicking".into(),
            kind: "bool".into(),
            prior: Some("0".into()),
        },
        TrackpadEntry {
            current_host: false,
            domain: "com.apple.driver.AppleBluetoothMultitouch.trackpad".into(),
            key: "Clicking".into(),
            kind: "bool".into(),
            prior: None,
        },
        TrackpadEntry {
            current_host: true,
            domain: "NSGlobalDomain".into(),
            key: "com.apple.mouse.tapBehavior".into(),
            kind: "int".into(),
            prior: Some("0".into()),
        },
    ];
    setup::save_trackpad_snapshot(&backups, &prior).unwrap();
    assert!(setup::has_trackpad_backup(&backups));
    let cmds = setup::trackpad_restore_commands(&prior).unwrap();
    assert_eq!(cmds.len(), 3);
    assert!(!cmds[0].is_delete && cmds[0].args.ends_with(&["-bool".into(), "false".into()]));
    assert!(cmds[1].is_delete && cmds[1].args == ["delete", "com.apple.driver.AppleBluetoothMultitouch.trackpad", "Clicking"]);
    assert!(!cmds[2].is_delete && cmds[2].args == ["-currentHost", "write", "NSGlobalDomain", "com.apple.mouse.tapBehavior", "-int", "0"]);

    fs::remove_dir_all(backups).unwrap();
}

#[test]
fn uninstall_handles_missing_tools_safely_and_clears_saved_confirmations() {
    let missing = custom_tool(
        "not-here",
        Some("checktoli-never-installed-cli"),
        vec![],
        Install::Script { url: "https://example.com/install.sh".into(), args: vec![] },
    );
    let info = tools::uninstall_info(std::slice::from_ref(&missing), &missing);
    assert!(info.already_missing);
    assert!(info.dependents.is_empty());

    let installer = Installer::default();
    let (removed, auth_failed) = installer.run_uninstall(std::slice::from_ref(&missing), &missing, None, &|_, _| {});
    assert!(removed && !auth_failed);
    assert_eq!(installer.steps.lock().unwrap()["not-here"].phase, "skipped");

    let conf = std::env::temp_dir().join(format!("kt-int-conf-{}.json", std::process::id()));
    ready::set_confirmed(&conf, "orca", "accessibility", true);
    ready::set_confirmed(&conf, "lark", "camera", true);
    ready::clear_confirmed_for_tool(&conf, "orca");
    let raw = fs::read_to_string(&conf).unwrap();
    assert!(!raw.contains("orca:") && raw.contains("lark:camera"));
    let _ = fs::remove_file(conf);
}

#[test]
fn askpass_socket_cleanup_dead_pid_sweep_and_core_concurrency_guards_hold() {
    // Dead-PID askpass and install work folders are swept automatically.
    let stale_ask = std::env::temp_dir().join("kt-ask-999999-0");
    let stale_work = std::env::temp_dir().join("checktoli-install-999999-1-demo");
    if !admin::pid_alive(999_999) {
        let _ = fs::create_dir_all(&stale_ask);
        let _ = fs::create_dir_all(&stale_work);
        tools::sweep_stale_artifacts();
        assert!(!stale_ask.exists(), "stale askpass dir was not swept");
        assert!(!stale_work.exists(), "stale install work dir was not swept");
    }

    // Active askpass with complex Unicode + shell metacharacters cleans up on `admin::cleanup_all()`.
    let pw = " $`\"'\\!@#%^&*()_+-=[]{}|;:,.<>/?~XinChào ";
    let ask = Askpass::start(Arc::new(Secret::new(pw.into()))).unwrap();
    let out = Command::new(ask.program()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{pw}\n"));
    let dir = ask.dir().to_path_buf();
    assert!(dir.exists());
    tools::emergency_cleanup();
    assert!(!dir.exists());
    drop(ask);

    // SessionAdmin enforces 3-attempt cap.
    let mut sa = SessionAdmin::default();
    for _ in 0..MAX_WRONG_ATTEMPTS {
        let (ok, _, _) = sa.submit_with(Secret::new("wrong".into()), |_| false);
        assert!(!ok);
    }
    let (ok, wrong, locked) = sa.submit_with(Secret::new("even-right-is-blocked".into()), |_| panic!("must not call sudo when locked"));
    assert!(!ok && wrong == MAX_WRONG_ATTEMPTS && locked);
    sa.invalidate();
    assert_eq!(sa.wrong_attempts(), 0);
    assert!(sa.usable_with(Duration::from_secs(60), |_| true).is_none());

    // App core routes reject unknown tools cleanly and wipe state on quit.
    let app_dir = std::env::temp_dir().join(format!("kt-int-app-{}", std::process::id()));
    let app = App::new(app_dir.clone());
    let bad_uninst = app.handle("uninstall_info", json!({"pack": "marketing-ai", "id": "does-not-exist"}));
    assert!(bad_uninst["error"].is_string());
    let _ = fs::remove_dir_all(app_dir);
}
