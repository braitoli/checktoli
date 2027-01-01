//! Headless / UI-less CLI frontend sharing 100% of Checktoli's Rust core.
//! Designed for SSH provisioning, remote inspection, and automated setups without any macOS GUI.
use crate::admin::{self, Secret, SessionAdmin, MAX_WRONG_ATTEMPTS};
use crate::collect::Expect;
use crate::core::{apply_admin_check_output, ADMIN_CHECK_SHELL_CMD};
use crate::i18n;
use crate::model::{self, Status};
use crate::ready::{self, GuiLimitation, ToolReadiness};
use crate::session::Session;
use crate::setup::{self, DockChange};
use crate::shellpath;
use crate::stress;
use crate::sys;
use crate::tools::{self, Check, Installer, Pack, State, Tool};
use crate::{fixtures, report_dir, tr};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

pub mod exit_code {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const AUTH: i32 = 4;
    pub const CONFIRM_REQUIRED: i32 = 5;
    pub const SIGINT: i32 = 130;
    pub const SIGTERM: i32 = 143;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretSource {
    Stdin,
    Fd(i32),
    EnvFile(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlobalOpts {
    pub json: bool,
    pub lang: Option<String>,
    pub non_interactive: bool,
    pub skip_sudo: bool,
    pub sudo_stdin: bool,
    pub sudo_pass_fd: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScanOpts {
    pub serial: String,
    pub made: String,
    pub chip: String,
    pub ram: String,
    pub ssd: String,
    pub new_mac: bool,
    pub out: Option<PathBuf>,
    pub no_save: bool,
    pub load_minutes: Option<f64>,
    pub ram_gb: f64,
    pub admin: bool,
    pub fixture: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CommandKind {
    Help(Option<String>),
    Version,
    Scan(Box<ScanOpts>),
    Status {
        pack: Option<String>,
        list_packs: bool,
        tools: Vec<String>,
    },
    Install {
        pack: Option<String>,
        tools: Vec<String>,
        retry_failed: bool,
    },
    Setup {
        pack: Option<String>,
        tools: Vec<String>,
        all: bool,
        fix_path: bool,
        confirm: Vec<String>,
        unconfirm: Vec<String>,
    },
    Configure {
        pack: Option<String>,
        dock: bool,
        trackpad: bool,
        path: bool,
        all: bool,
    },
    Rollback {
        dock: bool,
        trackpad: bool,
        path: bool,
        all: bool,
    },
    Uninstall {
        pack: Option<String>,
        tools: Vec<String>,
        yes: bool,
        force: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CliArgs {
    pub global: GlobalOpts,
    pub command: CommandKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
}

impl ParseError {
    fn new(msg: impl Into<String>) -> Self {
        Self { message: msg.into() }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct LastRunState {
    packs: BTreeMap<String, PackLastRun>,
}

#[derive(Default, Serialize, Deserialize)]
struct PackLastRun {
    failed: Vec<String>,
    updated_at: String,
}

static CLI_SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);
static CLI_ACTIVE_CANCEL: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();

extern "C" fn on_cli_signal(sig: libc::c_int) {
    let fd = CLI_SIGNAL_FD.load(Relaxed);
    if fd >= 0 {
        let byte = [sig as u8];
        let _ = unsafe { libc::write(fd, byte.as_ptr() as *const _, 1) };
    }
}

fn install_cli_signal_handler() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return;
        }
        unsafe {
            libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
        }
        CLI_SIGNAL_FD.store(fds[1], Relaxed);
        let read_fd = fds[0];
        std::thread::spawn(move || {
            let mut buf = [0u8; 1];
            if unsafe { libc::read(read_fd, buf.as_mut_ptr() as *mut _, 1) } == 1 {
                let sig = buf[0] as libc::c_int;
                if let Some(cell) = CLI_ACTIVE_CANCEL.get() {
                    if let Ok(guard) = cell.lock() {
                        if let Some(flag) = guard.as_ref() {
                            flag.store(true, Relaxed);
                        }
                    }
                }
                tools::emergency_cleanup();
                let _ = io::stderr().write_all(b"\nInterrupted: cleaned up child processes, mounts, and temporary credentials.\n");
                let _ = io::stderr().flush();
                let code = match sig {
                    libc::SIGINT => exit_code::SIGINT,
                    libc::SIGTERM => exit_code::SIGTERM,
                    other => 128 + other,
                };
                std::process::exit(code);
            }
        });
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            unsafe {
                libc::signal(sig, on_cli_signal as *const () as libc::sighandler_t);
            }
        }
    });
}

struct CancelRegistration;
impl CancelRegistration {
    fn register(flag: Arc<AtomicBool>) -> Self {
        install_cli_signal_handler();
        let cell = CLI_ACTIVE_CANCEL.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = cell.lock() {
            *g = Some(flag);
        }
        Self
    }
}
impl Drop for CancelRegistration {
    fn drop(&mut self) {
        if let Some(cell) = CLI_ACTIVE_CANCEL.get() {
            if let Ok(mut g) = cell.lock() {
                *g = None;
            }
        }
    }
}

fn split_flag(arg: &str) -> (&str, Option<&str>) {
    if arg.starts_with("--") {
        if let Some((k, v)) = arg.split_once('=') {
            return (k, Some(v));
        }
    }
    (arg, None)
}

fn next_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    args: &'a [String],
    idx: &mut usize,
) -> Result<String, ParseError> {
    if let Some(v) = inline {
        return Ok(v.to_string());
    }
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| ParseError::new(format!("missing value for {flag}")))
}

fn push_tool_list(dst: &mut Vec<String>, raw: &str) {
    for part in raw.split(',') {
        let id = part.trim();
        if !id.is_empty() && !dst.iter().any(|x| x == id) {
            dst.push(id.to_string());
        }
    }
}

fn check_forbidden_password_flag(flag: &str) -> Result<(), ParseError> {
    if matches!(flag, "--password" | "--sudo-password" | "-p") {
        return Err(ParseError::new(
            "Passing passwords on the command line is forbidden (exposes secrets in `ps aux`). Use --sudo-stdin, --sudo-pass-fd <fd>, CHECKTOLI_ADMIN_PASS_FILE, or an interactive hidden TTY prompt.",
        ));
    }
    Ok(())
}

/// Parses CLI arguments into a typed `CliArgs` structure.
/// Preserves legacy `checktoli [--fixture ...] [--serial ...]` scan invocation when no subcommand is given.
pub fn parse_args(args: &[String]) -> Result<CliArgs, ParseError> {
    if args.is_empty() {
        return Ok(CliArgs {
            global: GlobalOpts::default(),
            command: CommandKind::Scan(Box::new(ScanOpts {
                serial: String::new(),
                made: String::new(),
                chip: String::new(),
                ram: String::new(),
                ssd: String::new(),
                new_mac: false,
                out: None,
                no_save: false,
                load_minutes: None,
                ram_gb: 64.0,
                admin: false,
                fixture: None,
            })),
        });
    }

    // Extract global options and find the subcommand (if any).
    let mut global = GlobalOpts::default();
    let mut subcommand: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut want_help = false;
    let mut want_version = false;

    let mut i = 0;
    while i < args.len() {
        let raw = &args[i];
        let (flag, inline) = split_flag(raw);
        check_forbidden_password_flag(flag)?;

        match flag {
            "--json" => global.json = true,
            "--non-interactive" => global.non_interactive = true,
            "--skip-sudo" => global.skip_sudo = true,
            "--sudo-stdin" => global.sudo_stdin = true,
            "--sudo-pass-fd" => {
                let v = next_value(flag, inline, args, &mut i)?;
                let fd: i32 = v
                    .parse()
                    .map_err(|_| ParseError::new(format!("invalid file descriptor for --sudo-pass-fd: {v}")))?;
                if fd < 0 {
                    return Err(ParseError::new("--sudo-pass-fd must be a non-negative file descriptor"));
                }
                global.sudo_pass_fd = Some(fd);
            }
            "--lang" => {
                global.lang = Some(next_value(flag, inline, args, &mut i)?);
            }
            "--help" | "-h" => want_help = true,
            "--version" | "-V" if subcommand.is_none() && rest.is_empty() => want_version = true,
            _ if subcommand.is_none() && rest.is_empty() && !raw.starts_with('-') => {
                subcommand = Some(raw.clone());
            }
            _ => rest.push(raw.clone()),
        }
        i += 1;
    }

    if want_version {
        return Ok(CliArgs { global, command: CommandKind::Version });
    }
    if want_help {
        return Ok(CliArgs { global, command: CommandKind::Help(subcommand) });
    }

    let cmd = match subcommand.as_deref() {
        None | Some("scan") => parse_scan(&rest)?,
        Some("list") | Some("status") => parse_status(&rest)?,
        Some("install") => parse_install(&rest)?,
        Some("setup") | Some("check") => parse_setup(&rest)?,
        Some("configure") => parse_configure(&rest)?,
        Some("rollback") => parse_rollback(&rest)?,
        Some("uninstall") => parse_uninstall(&rest)?,
        Some("help") => CommandKind::Help(rest.first().cloned()),
        Some(other) => {
            return Err(ParseError::new(format!(
                "unknown subcommand `{other}`. Run `checktoli-cli --help` to see available commands."
            )));
        }
    };

    Ok(CliArgs { global, command: cmd })
}

fn parse_scan(args: &[String]) -> Result<CommandKind, ParseError> {
    let (mut serial, mut made, mut chip, mut ram, mut ssd) =
        (String::new(), String::new(), String::new(), String::new(), String::new());
    let (mut new_mac, mut no_save, mut admin) = (false, false, false);
    let (mut out, mut load_minutes, mut fixture) = (None, None, None);
    let mut ram_gb = 64.0f64;

    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--serial" => serial = next_value(flag, inline, args, &mut i)?,
            "--made" => made = next_value(flag, inline, args, &mut i)?,
            "--chip" => chip = next_value(flag, inline, args, &mut i)?,
            "--ram" => ram = next_value(flag, inline, args, &mut i)?,
            "--ssd" => ssd = next_value(flag, inline, args, &mut i)?,
            "--new" => new_mac = true,
            "--no-save" => no_save = true,
            "--admin" => admin = true,
            "--out" => out = Some(PathBuf::from(next_value(flag, inline, args, &mut i)?)),
            "--fixture" => fixture = Some(next_value(flag, inline, args, &mut i)?),
            "--load" => {
                let raw = next_value(flag, inline, args, &mut i)?;
                let mins: f64 = raw
                    .parse()
                    .map_err(|_| ParseError::new(format!("invalid minutes for --load: {raw}")))?;
                if mins <= 0.0 || !mins.is_finite() {
                    return Err(ParseError::new("--load minutes must be a positive number"));
                }
                load_minutes = Some(mins);
            }
            "--ram-gb" => {
                let raw = next_value(flag, inline, args, &mut i)?;
                let gb: f64 = raw
                    .parse()
                    .map_err(|_| ParseError::new(format!("invalid GB value for --ram-gb: {raw}")))?;
                if gb <= 0.0 || !gb.is_finite() {
                    return Err(ParseError::new("--ram-gb must be a positive number"));
                }
                ram_gb = gb;
            }
            other => return Err(ParseError::new(format!("unknown option for `scan`: {other}"))),
        }
        i += 1;
    }
    Ok(CommandKind::Scan(Box::new(ScanOpts {
        serial,
        made,
        chip,
        ram,
        ssd,
        new_mac,
        out,
        no_save,
        load_minutes,
        ram_gb,
        admin,
        fixture,
    })))
}

fn parse_status(args: &[String]) -> Result<CommandKind, ParseError> {
    let mut pack = None;
    let mut list_packs = false;
    let mut tools = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--pack" => pack = Some(next_value(flag, inline, args, &mut i)?),
            "--packs" => list_packs = true,
            "--tool" => {
                let v = next_value(flag, inline, args, &mut i)?;
                push_tool_list(&mut tools, &v);
            }
            other => return Err(ParseError::new(format!("unknown option for `status`/`list`: {other}"))),
        }
        i += 1;
    }
    Ok(CommandKind::Status { pack, list_packs, tools })
}

fn parse_install(args: &[String]) -> Result<CommandKind, ParseError> {
    let mut pack = None;
    let mut tools = Vec::new();
    let mut retry_failed = false;
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--pack" => pack = Some(next_value(flag, inline, args, &mut i)?),
            "--tool" => {
                let v = next_value(flag, inline, args, &mut i)?;
                push_tool_list(&mut tools, &v);
            }
            "--retry-failed" => retry_failed = true,
            other => return Err(ParseError::new(format!("unknown option for `install`: {other}"))),
        }
        i += 1;
    }
    if retry_failed && !tools.is_empty() {
        return Err(ParseError::new("cannot combine --retry-failed with --tool"));
    }
    Ok(CommandKind::Install { pack, tools, retry_failed })
}

fn parse_setup(args: &[String]) -> Result<CommandKind, ParseError> {
    let mut pack = None;
    let mut tools = Vec::new();
    let mut all = false;
    let mut fix_path = false;
    let mut confirm = Vec::new();
    let mut unconfirm = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--pack" => pack = Some(next_value(flag, inline, args, &mut i)?),
            "--tool" => {
                let v = next_value(flag, inline, args, &mut i)?;
                push_tool_list(&mut tools, &v);
            }
            "--all" => all = true,
            "--fix" | "--fix-path" => fix_path = true,
            "--confirm" => confirm.push(next_value(flag, inline, args, &mut i)?),
            "--unconfirm" => unconfirm.push(next_value(flag, inline, args, &mut i)?),
            other => return Err(ParseError::new(format!("unknown option for `setup`/`check`: {other}"))),
        }
        i += 1;
    }
    if tools.is_empty() && !all {
        all = true;
    }
    Ok(CommandKind::Setup { pack, tools, all, fix_path, confirm, unconfirm })
}

fn parse_configure(args: &[String]) -> Result<CommandKind, ParseError> {
    let mut pack = None;
    let (mut dock, mut trackpad, mut path, mut all) = (false, false, false, false);
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--pack" => pack = Some(next_value(flag, inline, args, &mut i)?),
            "--dock" => dock = true,
            "--trackpad" => trackpad = true,
            "--path" => path = true,
            "--all" => all = true,
            other => return Err(ParseError::new(format!("unknown option for `configure`: {other}"))),
        }
        i += 1;
    }
    if !(dock || trackpad || path || all) {
        return Err(ParseError::new("specify at least one of --dock, --trackpad, --path, or --all"));
    }
    Ok(CommandKind::Configure { pack, dock, trackpad, path, all })
}

fn parse_rollback(args: &[String]) -> Result<CommandKind, ParseError> {
    let (mut dock, mut trackpad, mut path, mut all) = (false, false, false, false);
    let mut i = 0;
    while i < args.len() {
        let (flag, _inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--dock" => dock = true,
            "--trackpad" => trackpad = true,
            "--path" => path = true,
            "--all" => all = true,
            other => return Err(ParseError::new(format!("unknown option for `rollback`: {other}"))),
        }
        i += 1;
    }
    if !(dock || trackpad || path || all) {
        return Err(ParseError::new("specify at least one of --dock, --trackpad, --path, or --all"));
    }
    Ok(CommandKind::Rollback { dock, trackpad, path, all })
}

fn parse_uninstall(args: &[String]) -> Result<CommandKind, ParseError> {
    let mut pack = None;
    let mut tools = Vec::new();
    let (mut yes, mut force) = (false, false);
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = split_flag(&args[i]);
        check_forbidden_password_flag(flag)?;
        match flag {
            "--pack" => pack = Some(next_value(flag, inline, args, &mut i)?),
            "--tool" => {
                let v = next_value(flag, inline, args, &mut i)?;
                push_tool_list(&mut tools, &v);
            }
            "--yes" | "-y" => yes = true,
            "--force" => force = true,
            other => return Err(ParseError::new(format!("unknown option for `uninstall`: {other}"))),
        }
        i += 1;
    }
    if tools.is_empty() {
        return Err(ParseError::new("`uninstall` requires at least one --tool <id>"));
    }
    Ok(CommandKind::Uninstall { pack, tools, yes, force })
}

pub fn help_text(subcommand: Option<&str>) -> String {
    match subcommand {
        Some("scan") => concat!(
            "Usage: checktoli-cli scan [OPTIONS]\n\n",
            "Run read-only hardware, MDM, security, battery, and SSD inspection.\n",
            "GUI-only / physical checks are reported explicitly as LIMITATION and skipped cleanly.\n\n",
            "Options:\n",
            "  --serial SERIAL      Expected serial number to verify\n",
            "  --made MM/YYYY       Expected manufacture month to verify\n",
            "  --chip CHIP          Expected chip name to verify\n",
            "  --ram GB             Expected RAM size (GB)\n",
            "  --ssd GB             Expected SSD capacity (GB)\n",
            "  --new                Acceptance check for a newly bought Mac\n",
            "  --out DIR            Directory for HTML/MD/JSON reports\n",
            "  --no-save            Do not write report files to disk\n",
            "  --load MINUTES       Also run CPU/GPU/RAM/SSD stress test\n",
            "  --ram-gb GB          Memory cap for stress test (default: 64)\n",
            "  --admin              Run read-only DEP/panic/firmware check via sudo -A\n",
            "  --fixture NAME       Use simulated Mac data (air|mini|studio|imac|t2|intel|hdd|unknown)\n",
        ).to_string(),
        Some("list") | Some("status") => concat!(
            "Usage: checktoli-cli status [--pack ID] [--tool ID ...] [--packs] [--json]\n",
            "       checktoli-cli list   [--pack ID] [--tool ID ...] [--packs] [--json]\n\n",
            "Show pack tools with real readiness status (`ready`, `needs_setup`,\n",
            "`needs_manual_gui_setup`, `not_installed`, `partial`) and GUI limitations.\n",
        ).to_string(),
        Some("install") => concat!(
            "Usage: checktoli-cli install [--pack ID] [--tool ID ... | --retry-failed] [GLOBAL OPTIONS]\n\n",
            "Install selected tools or the entire pack over SSH using Checktoli's shared Rust core.\n",
            "App Store apps and GUI/TCC setup steps are reported as LIMITATION and skipped cleanly.\n\n",
            "Options:\n",
            "  --pack ID            Pack ID (default: marketing-ai)\n",
            "  --tool ID            Tool ID to install (repeatable or comma-separated; omit for whole pack)\n",
            "  --retry-failed       Retry tools that failed/cancelled in the previous run or are broken\n",
            "  --skip-sudo          Skip tools requiring administrator privileges\n",
            "  --non-interactive    Never prompt on TTY (skips admin-only tools if no credential source)\n",
            "  --sudo-stdin         Read admin password (one line) from stdin\n",
            "  --sudo-pass-fd FD    Read admin password from open file descriptor FD\n",
        ).to_string(),
        Some("setup") | Some("check") => concat!(
            "Usage: checktoli-cli check [--pack ID] [--tool ID ... | --all] [--fix] [--json]\n",
            "       checktoli-cli setup [--pack ID] [--tool ID ... | --all] [--fix] [--json]\n\n",
            "Verify installed tools are truly usable (PATH in fresh login+interactive shell,\n",
            "binary runnable, permissions/sign-in status). GUI-only requirements report LIMITATION.\n\n",
            "Options:\n",
            "  --pack ID            Pack ID (default: marketing-ai)\n",
            "  --tool ID            Check specific tool(s) (repeatable or comma-separated)\n",
            "  --all                Check all tools in the pack (default when no --tool is given)\n",
            "  --fix, --fix-path    Register missing CLI commands in shell profile (~/.zprofile)\n",
            "  --confirm TOOL:KEY   Mark a manual GUI requirement as confirmed\n",
            "  --unconfirm TOOL:KEY Undo a manual confirmation\n",
        ).to_string(),
        Some("configure") => concat!(
            "Usage: checktoli-cli configure [--dock] [--trackpad] [--path] [--all] [--pack ID] [--json]\n\n",
            "Apply default Mac settings over SSH with automatic backups for rollback:\n",
            "  --dock               Apply Dock preset (backs up prior Dock plist first)\n",
            "  --trackpad           Enable tap-to-click on laptops (captures prior state first)\n",
            "  --path               Ensure PATH registration for installed pack tools\n",
            "  --all                Apply all of the above\n",
        ).to_string(),
        Some("rollback") => concat!(
            "Usage: checktoli-cli rollback [--dock] [--trackpad] [--path] [--all] [--json]\n\n",
            "Restore Checktoli backups and remove Checktoli-managed shell profile entries:\n",
            "  --dock               Restore pre-Checktoli Dock backup plist\n",
            "  --trackpad           Revert trackpad tap-to-click to captured prior state\n",
            "  --path               Remove Checktoli-managed PATH markers from shell profiles\n",
            "  --all                Roll back all available backups and managed PATH entries\n",
        ).to_string(),
        Some("uninstall") => concat!(
            "Usage: checktoli-cli uninstall --tool ID [--tool ID ...] [--pack ID] [--yes] [--force] [GLOBAL OPTIONS]\n\n",
            "Cleanly uninstall one or more tools with running-app quit, shared dependency checks,\n",
            "and post-uninstall verification.\n\n",
            "Options:\n",
            "  --pack ID            Pack ID (default: marketing-ai)\n",
            "  --tool ID            Tool ID to uninstall (required; repeatable or comma-separated)\n",
            "  --yes, -y            Confirm uninstall for non-shared tools without prompting\n",
            "  --force              Allow uninstalling shared dependencies or Homebrew with active packages\n",
        ).to_string(),
        _ => {
            let codes: Vec<&str> = i18n::LANGUAGES.iter().map(|l| l.0).collect();
            format!(
                concat!(
                    "Checktoli {ver} — UI-less / headless CLI (shared Rust core)\n\n",
                    "Usage: checktoli-cli <COMMAND> [OPTIONS]\n\n",
                    "Commands:\n",
                    "  scan                 Hardware, MDM, security, battery, and SSD inspection\n",
                    "  status, list         List pack tools with readiness status and GUI limitations\n",
                    "  install              Install tools or pack over SSH (atomic, resumable, cancellable)\n",
                    "  check, setup         Verify post-install usability (PATH, runnable, permissions)\n",
                    "  configure            Apply default settings (Dock, trackpad, PATH) with backups\n",
                    "  rollback             Restore Dock/trackpad backups and remove managed PATH entries\n",
                    "  uninstall            Uninstall tool(s) with dependency safety and verification\n\n",
                    "Global options:\n",
                    "  --json               Emit machine-readable JSON to stdout\n",
                    "  --lang CODE          Language for core messages ({langs})\n",
                    "  --non-interactive    Never prompt on TTY\n",
                    "  --skip-sudo          Skip steps requiring administrator privileges\n",
                    "  --sudo-stdin         Read admin password (one line) from stdin\n",
                    "  --sudo-pass-fd FD    Read admin password from open file descriptor FD\n",
                    "  -h, --help           Show help (use `<command> --help` for details)\n",
                    "  -V, --version        Show version\n\n",
                    "Environment:\n",
                    "  CHECKTOLI_ADMIN_PASS_FILE  Path to file containing admin password (read once, never logged)\n",
                    "  CHECKTOLI_LANG             Default language code\n\n",
                    "Exit codes:\n",
                    "  0   Success (GUI-only items reported as LIMITATION and skipped cleanly)\n",
                    "  1   Operational failure\n",
                    "  2   Invalid arguments / security violation (e.g., forbidden --password flag)\n",
                    "  4   Administrator authentication error\n",
                    "  5   Confirmation required (pass --yes, or --force for shared dependencies)\n",
                    "  130 Interrupted (SIGINT) after full cleanup\n",
                ),
                ver = env!("CARGO_PKG_VERSION"),
                langs = codes.join(", "),
            )
        }
    }
}

fn render_en_or_lang(s: &str) -> String {
    i18n::render(s, i18n::lang())
}

fn resolve_pack(pack_id: Option<&str>) -> Result<Pack, String> {
    let packs = tools::packs();
    if packs.is_empty() {
        return Err("No tool packs were found. Run `checktoli-cli` from inside Checktoli.app/Contents/MacOS/ or the repository.".into());
    }
    match pack_id {
        Some(id) => packs
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("Unknown pack `{id}`. Run `checktoli-cli list --packs` to see available packs.")),
        None => Ok(packs.into_iter().next().unwrap()),
    }
}

fn select_tools(pack: &Pack, ids: &[String]) -> Result<Vec<Tool>, String> {
    if ids.is_empty() {
        return Ok(pack.tools.clone());
    }
    let mut unknown = Vec::new();
    for id in ids {
        if !pack.tools.iter().any(|t| &t.id == id) {
            unknown.push(id.as_str());
        }
    }
    if !unknown.is_empty() {
        return Err(format!("Unknown tool ID(s) in pack `{}`: {}", pack.id, unknown.join(", ")));
    }
    Ok(pack.tools.iter().filter(|t| ids.contains(&t.id)).cloned().collect())
}

fn confirmations_file() -> PathBuf {
    ready::support_dir().join("confirmed.json")
}

fn backups_dir() -> PathBuf {
    ready::support_dir().join("Backups")
}

fn last_run_file() -> PathBuf {
    ready::support_dir().join("cli-last-run.json")
}

fn load_last_failed(pack_id: &str) -> Vec<String> {
    fs::read(last_run_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<LastRunState>(&b).ok())
        .and_then(|s| s.packs.get(pack_id).map(|p| p.failed.clone()))
        .unwrap_or_default()
}

fn save_last_failed(pack_id: &str, failed: Vec<String>) {
    let path = last_run_file();
    let mut state: LastRunState = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    state.packs.insert(
        pack_id.to_string(),
        PackLastRun {
            failed,
            updated_at: sys::now(),
        },
    );
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
        let _ = fs::write(&path, bytes);
    }
}

fn resolve_secret_source(global: &GlobalOpts) -> Result<Option<SecretSource>, String> {
    let env_file = std::env::var("CHECKTOLI_ADMIN_PASS_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let count = usize::from(global.sudo_stdin)
        + usize::from(global.sudo_pass_fd.is_some())
        + usize::from(env_file.is_some());
    if count > 1 {
        return Err("Specify only one password source among --sudo-stdin, --sudo-pass-fd, and CHECKTOLI_ADMIN_PASS_FILE.".into());
    }
    if global.sudo_stdin {
        Ok(Some(SecretSource::Stdin))
    } else if let Some(fd) = global.sudo_pass_fd {
        Ok(Some(SecretSource::Fd(fd)))
    } else {
        Ok(env_file.map(SecretSource::EnvFile))
    }
}

/// Acquires and verifies an administrator password without ever logging or exposing it.
/// When `allow_skip_fallback` is true (e.g. `install`), non-interactive runs with no credential
/// source or 3 failed TTY attempts cleanly return `Ok(None)` so admin-only tools are skipped.
fn acquire_admin_secret(
    global: &GlobalOpts,
    reason: &str,
    allow_skip_fallback: bool,
) -> Result<Option<Arc<Secret>>, (i32, String)> {
    if global.skip_sudo {
        return Ok(None);
    }
    let source = resolve_secret_source(global).map_err(|e| (exit_code::USAGE, e))?;
    let mut session = SessionAdmin::default();
    session.begin_prompt();

    if let Some(src) = source {
        let secret = match src {
            SecretSource::Stdin => admin::read_secret_from_reader(&mut io::stdin().lock())
                .map_err(|e| (exit_code::AUTH, format!("Failed to read admin password from stdin: {e}")))?,
            SecretSource::Fd(fd) => admin::read_secret_from_fd(fd)
                .map_err(|e| (exit_code::AUTH, format!("Failed to read admin password from fd {fd}: {e}")))?,
            SecretSource::EnvFile(path) => admin::read_secret_from_file(&path)
                .map_err(|e| (exit_code::AUTH, format!("Failed to read CHECKTOLI_ADMIN_PASS_FILE ({}): {e}", path.display())))?,
        };
        let (ok, _, _) = session.submit_with(secret, admin::verify);
        if ok {
            return Ok(session.usable_with(admin::ADMIN_TTL, admin::verify));
        }
        return Err((
            exit_code::AUTH,
            "Administrator password verification failed (`sudo -v` rejected credentials).".into(),
        ));
    }

    if global.non_interactive {
        if allow_skip_fallback {
            return Ok(None);
        }
        return Err((
            exit_code::AUTH,
            format!("Administrator password is required ({reason}). Provide --sudo-stdin, --sudo-pass-fd <fd>, or CHECKTOLI_ADMIN_PASS_FILE."),
        ));
    }

    if !admin::is_admin() {
        let msg = format!("Current user is not in the macOS `admin` group ({reason}).");
        if allow_skip_fallback {
            eprintln!("Warning: {msg} Skipping administrator-only tools.");
            return Ok(None);
        }
        return Err((exit_code::AUTH, msg));
    }

    for attempt in 1..=MAX_WRONG_ATTEMPTS {
        let prompt = format!("Administrator password required for {reason} (attempt {attempt}/{MAX_WRONG_ATTEMPTS}, blank to skip): ");
        let secret = match admin::prompt_secret_tty(&prompt) {
            Ok(s) => s,
            Err(_) => {
                if allow_skip_fallback {
                    eprintln!("No interactive TTY available for password prompt; skipping administrator-only tools.");
                    return Ok(None);
                }
                return Err((
                    exit_code::AUTH,
                    format!("No interactive TTY available ({reason}). Provide --sudo-stdin, --sudo-pass-fd <fd>, or CHECKTOLI_ADMIN_PASS_FILE."),
                ));
            }
        };
        if secret.is_empty() {
            if allow_skip_fallback {
                eprintln!("Skipping administrator-only tools.");
                return Ok(None);
            }
            return Err((exit_code::AUTH, "Administrator authentication cancelled.".into()));
        }
        let (ok, wrong, locked) = session.submit_with(secret, admin::verify);
        if ok {
            return Ok(session.usable_with(admin::ADMIN_TTL, admin::verify));
        }
        eprintln!("Incorrect administrator password ({wrong}/{MAX_WRONG_ATTEMPTS}).");
        if locked {
            if allow_skip_fallback {
                eprintln!("Reached maximum wrong password attempts ({MAX_WRONG_ATTEMPTS}); skipping administrator-only tools.");
                return Ok(None);
            }
            return Err((
                exit_code::AUTH,
                format!("Administrator password failed {MAX_WRONG_ATTEMPTS} times."),
            ));
        }
    }
    Ok(None)
}

fn confirm_tty(prompt: &str) -> io::Result<bool> {
    let mut tty = fs::OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    tty.write_all(prompt.as_bytes())?;
    tty.flush()?;
    let mut line = String::new();
    let mut reader = io::BufReader::new(tty);
    reader.read_line(&mut line)?;
    let ans = line.trim().to_ascii_lowercase();
    Ok(matches!(ans.as_str(), "y" | "yes"))
}

fn print_json(val: &Value) {
    println!("{}", serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string()));
}

fn emit_error(global: &GlobalOpts, cmd: &str, code: i32, msg: &str) -> i32 {
    if global.json {
        print_json(&json!({
            "command": cmd,
            "ok": false,
            "exit_code": code,
            "headless": true,
            "error": msg,
        }));
    } else {
        eprintln!("Error: {msg}");
    }
    code
}

fn print_limitations_human(limitations: &[GuiLimitation], indent: &str) {
    for lim in limitations {
        println!("{indent}[LIMITATION - GUI required] {} ({})", lim.title, lim.key);
        println!("{indent}  Reason: {}", lim.reason);
        if let Some(url) = &lim.settings_url {
            println!("{indent}  Settings / URL: {url}");
        }
        for (idx, step) in lim.manual_steps.iter().enumerate() {
            println!("{indent}  {}. {step}", idx + 1);
        }
    }
}

fn run_scan(global: &GlobalOpts, opts: ScanOpts) -> i32 {
    let ScanOpts {
        serial,
        made,
        chip,
        ram,
        ssd,
        new_mac,
        out,
        no_save,
        load_minutes,
        ram_gb,
        admin: admin_check,
        fixture,
    } = opts;
    let expect = Expect {
        serial,
        made,
        chip,
        ram,
        ssd,
        new_mac: if new_mac { "1".into() } else { String::new() },
    };
    let dir = out.unwrap_or_else(report_dir::report_dir);
    let mut session = match fixture.as_deref() {
        Some(name) => match fixtures::raw(name) {
            Some(raw) => Session::from_raw(raw, expect, &dir),
            None => {
                return emit_error(
                    global,
                    "scan",
                    exit_code::USAGE,
                    &format!("Unknown fixture `{name}`. Valid fixtures: {}", fixtures::NAMES.join(", ")),
                );
            }
        },
        None => Session::new(expect, &dir, false, &|step| {
            if !global.json && !step.is_empty() {
                eprintln!("  ... {}", render_en_or_lang(step));
            }
        }),
    };

    if admin_check && fixture.is_none() {
        match acquire_admin_secret(global, "read-only DEP / panic log / firmware check", false) {
            Ok(Some(secret)) => {
                if let Some(res) = admin::run_sudo_capture(&secret, "/bin/sh", &["-c", ADMIN_CHECK_SHELL_CMD], 240) {
                    if res.ok {
                        apply_admin_check_output(&mut session, &res.stdout);
                    }
                }
            }
            Ok(None) => {}
            Err((code, msg)) => return emit_error(global, "scan", code, &msg),
        }
    }

    if let Some(min) = load_minutes {
        let job = Arc::new(stress::Job::default());
        let nvme = session.items.iter().any(|i| i.id == "critical_warning");
        let spinning = session.items.iter().any(|i| i.id == "hdd");
        for i in stress::disk_speed(&job, 1024, &session.caps, nvme, spinning)
            .into_iter()
            .chain(stress::memory(&job, ram_gb))
            .chain(stress::cpu_gpu(&job, min, &session.caps))
        {
            session.put(i);
        }
    }

    let (verdict_key, reasons) = model::verdict(&session.items);
    let advisory = crate::session::advisory(&session.items, new_mac);
    let limitations: Vec<GuiLimitation> = session.items.iter().filter_map(ready::scan_item_limitation).collect();

    let saved_path = if no_save {
        Ok(None)
    } else {
        session.save(&dir).map(Some)
    };
    let save_err = saved_path.as_ref().err().map(|e| e.to_string());
    let report_path = saved_path.ok().flatten();

    if global.json {
        let mut payload = json!({
            "command": "scan",
            "ok": save_err.is_none(),
            "exit_code": if save_err.is_none() { exit_code::OK } else { exit_code::FAILED },
            "headless": true,
            "machine": render_en_or_lang(&session.machine),
            "serial": session.serial_read,
            "checked_at": session.checked_at,
            "new_mac": new_mac,
            "verdict_key": verdict_key,
            "verdict": render_en_or_lang(&verdict_key.label_for(new_mac)),
            "reasons": reasons.iter().map(|r| render_en_or_lang(r)).collect::<Vec<_>>(),
            "advisory": advisory.as_deref().map(render_en_or_lang),
            "report_path": report_path.as_ref().map(|p| p.display().to_string()),
            "save_error": save_err,
            "items": session.items.iter().map(|i| {
                let lim = ready::scan_item_limitation(i);
                json!({
                    "id": i.id,
                    "group": render_en_or_lang(&i.group),
                    "title": render_en_or_lang(&i.title),
                    "status": i.status,
                    "label": render_en_or_lang(&i.status.label()),
                    "value": render_en_or_lang(&i.value),
                    "note": render_en_or_lang(&Session::note_of(i)),
                    "critical": i.critical,
                    "gui_limitation": lim.is_some(),
                })
            }).collect::<Vec<_>>(),
            "limitations": limitations,
            "skipped_gui_limitations_count": limitations.len(),
        });
        i18n::render_json(&mut payload, i18n::lang());
        print_json(&payload);
    } else {
        println!("{}", render_en_or_lang(&session.machine));
        for i in &session.items {
            if ready::scan_item_limitation(i).is_some() {
                continue;
            }
            println!(
                "[{}] {}: {}",
                render_en_or_lang(&i.status.label()),
                render_en_or_lang(&i.title),
                render_en_or_lang(&i.value)
            );
        }
        if !limitations.is_empty() {
            println!("\nSkipped GUI / physical checks ({} limitations):", limitations.len());
            print_limitations_human(&limitations, "  ");
        }
        println!("\n{}", render_en_or_lang(&tr!("Result: {0}", verdict_key.label_for(new_mac))));
        if let Some(adv) = &advisory {
            println!("{}", render_en_or_lang(adv));
        }
        if let Some(p) = &report_path {
            println!("{}", render_en_or_lang(&tr!("Report: {0}", p.display())));
        } else if let Some(e) = &save_err {
            eprintln!("{}", render_en_or_lang(&tr!("Could not write the report: {0}", e)));
        }
    }

    if save_err.is_none() { exit_code::OK } else { exit_code::FAILED }
}

fn tool_status_json(tool: &Tool, check: &Check, readiness: &ToolReadiness) -> Value {
    json!({
        "id": tool.id,
        "name": tool.name,
        "state": check.state,
        "status": readiness.status,
        "ready": readiness.ready,
        "version": check.version,
        "detail": render_en_or_lang(&check.detail),
        "on_path": check.on_path,
        "requires": tool.requires,
        "app_store": matches!(tool.install, tools::Install::AppStore { .. }),
        "needs_admin": tools::needs_admin(tool),
        "missing_requirements": readiness.missing_requirements,
        "limitations": readiness.limitations,
        "items": readiness.items,
    })
}

fn run_status(global: &GlobalOpts, pack_id: Option<String>, list_packs: bool, tool_ids: Vec<String>) -> i32 {
    if list_packs {
        let packs = tools::packs();
        if global.json {
            print_json(&json!({
                "command": "status",
                "ok": true,
                "exit_code": exit_code::OK,
                "headless": true,
                "packs": packs.iter().map(|p| json!({
                    "id": p.id,
                    "name": p.name,
                    "tool_count": p.tools.len(),
                })).collect::<Vec<_>>(),
            }));
        } else {
            for p in &packs {
                println!("{:<20} {} ({} tools)", p.id, p.name, p.tools.len());
            }
        }
        return exit_code::OK;
    }

    let pack = match resolve_pack(pack_id.as_deref()) {
        Ok(p) => p,
        Err(e) => return emit_error(global, "status", exit_code::FAILED, &e),
    };
    let selected = match select_tools(&pack, &tool_ids) {
        Ok(t) => t,
        Err(e) => return emit_error(global, "status", exit_code::USAGE, &e),
    };
    let checks = tools::check_all(&selected);
    let conf = confirmations_file();
    let app_store = tools::app_store_signed_in();

    let mut rows = Vec::with_capacity(selected.len());
    let mut all_limitations = Vec::new();
    for (tool, check) in selected.iter().zip(checks.iter()) {
        let readiness = ready::classify_tool_readiness(tool, check, &conf);
        for lim in &readiness.limitations {
            all_limitations.push(json!({
                "tool_id": tool.id,
                "tool_name": tool.name,
                "key": lim.key,
                "title": lim.title,
                "reason": lim.reason,
                "settings_url": lim.settings_url,
                "manual_steps": lim.manual_steps,
            }));
        }
        rows.push((tool, check, readiness));
    }

    if global.json {
        let tools_json: Vec<Value> = rows.iter().map(|(t, c, r)| tool_status_json(t, c, r)).collect();
        print_json(&json!({
            "command": "status",
            "ok": true,
            "exit_code": exit_code::OK,
            "headless": true,
            "pack": pack.id,
            "pack_name": pack.name,
            "app_store_signed_in": app_store,
            "tools": tools_json,
            "limitations": all_limitations,
            "skipped_gui_limitations_count": all_limitations.len(),
        }));
    } else {
        println!("Pack: {} ({})", pack.name, pack.id);
        println!("App Store signed in: {app_store}\n");
        println!("{:<18} {:<24} {:<16} DETAIL / MISSING", "ID", "STATUS", "VERSION");
        println!("{}", "-".repeat(84));
        for (t, c, r) in &rows {
            let extra = if !r.missing_requirements.is_empty() {
                format!("missing: {}", r.missing_requirements.join(", "))
            } else if !r.limitations.is_empty() {
                let keys: Vec<&str> = r.limitations.iter().map(|l| l.key.as_str()).collect();
                format!("LIMITATION (GUI): {}", keys.join(", "))
            } else {
                render_en_or_lang(&c.detail)
            };
            let ver = if c.version.is_empty() { "-" } else { c.version.as_str() };
            println!("{:<18} {:<24} {:<16} {}", t.id, r.status, ver.chars().take(15).collect::<String>(), extra);
        }
        if !all_limitations.is_empty() {
            println!("\nGUI-only limitations ({} items):", all_limitations.len());
            for (t, _, r) in &rows {
                if !r.limitations.is_empty() {
                    println!("  {} ({}):", t.name, t.id);
                    print_limitations_human(&r.limitations, "    ");
                }
            }
        }
    }
    exit_code::OK
}

/// Computes tool IDs to retry for `--retry-failed`: union of previously failed/cancelled IDs
/// and currently `State::Broken` tools in `pack`, preserving pack order.
pub fn retry_target_ids(pack: &Pack, saved_failed: &[String], checks: &[Check]) -> Vec<String> {
    let mut set: BTreeSet<&str> = saved_failed.iter().map(String::as_str).collect();
    for (t, c) in pack.tools.iter().zip(checks.iter()) {
        if c.state == State::Broken {
            set.insert(t.id.as_str());
        }
    }
    pack.tools.iter().filter(|t| set.contains(t.id.as_str())).map(|t| t.id.clone()).collect()
}

fn run_install(global: &GlobalOpts, pack_id: Option<String>, tool_ids: Vec<String>, retry_failed: bool) -> i32 {
    let pack = match resolve_pack(pack_id.as_deref()) {
        Ok(p) => p,
        Err(e) => return emit_error(global, "install", exit_code::FAILED, &e),
    };

    let requested_ids = if retry_failed {
        let saved = load_last_failed(&pack.id);
        let current = tools::check_all(&pack.tools);
        let targets = retry_target_ids(&pack, &saved, &current);
        if targets.is_empty() {
            if global.json {
                print_json(&json!({
                    "command": "install",
                    "ok": true,
                    "exit_code": exit_code::OK,
                    "headless": true,
                    "pack": pack.id,
                    "retry_failed": true,
                    "message": "No failed or broken tools to retry.",
                    "results": [],
                    "limitations": [],
                }));
            } else {
                println!("No failed or broken tools to retry in pack `{}`.", pack.id);
            }
            return exit_code::OK;
        }
        targets
    } else {
        if !tool_ids.is_empty() {
            if let Err(e) = select_tools(&pack, &tool_ids) {
                return emit_error(global, "install", exit_code::USAGE, &e);
            }
        }
        tool_ids
    };

    let chosen = tools::with_requirements(&pack.tools, &requested_ids);
    let blocked = tools::blocked_without_admin(&chosen);
    let secret = if blocked.is_empty() {
        None
    } else {
        let names = blocked.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ");
        match acquire_admin_secret(global, &format!("installing {names}"), true) {
            Ok(s) => s,
            Err((code, msg)) => return emit_error(global, "install", code, &msg),
        }
    };

    let installer = Arc::new(Installer::with_log_headless(tools::log_path()));
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let _sig_guard = CancelRegistration::register(cancel_flag.clone());

    // Mirror CLI signal cancellation into `installer.cancel`.
    let bridge_stop = Arc::new(AtomicBool::new(false));
    let bridge_stop_w = bridge_stop.clone();
    let installer_w = installer.clone();
    let cancel_w = cancel_flag.clone();
    let bridge = std::thread::spawn(move || {
        while !bridge_stop_w.load(Relaxed) {
            if cancel_w.load(Relaxed) {
                installer_w.cancel.store(true, Relaxed);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    });

    let os_major: u32 = sys::stdout("/usr/bin/sw_vers", &["-productVersion"], 10)
        .and_then(|v| v.split('.').next()?.trim().parse().ok())
        .unwrap_or(0);
    let awake = std::process::Command::new("/usr/bin/caffeinate")
        .args(["-ims", "-w", &std::process::id().to_string()])
        .spawn();

    let checked_map: Mutex<BTreeMap<String, Check>> = Mutex::new(BTreeMap::new());
    let auth_failed = installer.run(&chosen, os_major, secret, &|t, c| {
        if !global.json {
            eprintln!("  checked {}: {:?} {}", t.id, c.state, c.version);
        }
        checked_map.lock().unwrap().insert(t.id.clone(), c);
    });

    bridge_stop.store(true, Relaxed);
    let _ = bridge.join();
    if let Ok(mut c) = awake {
        let _ = c.kill();
        let _ = c.wait();
    }

    let steps = installer.steps.lock().unwrap().clone();
    let fresh_checks = tools::check_all(&chosen);
    let conf = confirmations_file();

    let mut failed_ids = Vec::new();
    let mut cancelled_any = false;
    let mut results = Vec::new();
    let mut limitations = Vec::new();

    for (t, c) in chosen.iter().zip(fresh_checks.iter()) {
        let step = steps.get(&t.id);
        let phase = step.map(|s| s.phase).unwrap_or("skipped");
        let message = step.map(|s| render_en_or_lang(&s.message)).unwrap_or_default();
        if phase == "failed" {
            failed_ids.push(t.id.clone());
        } else if phase == "cancelled" {
            failed_ids.push(t.id.clone());
            cancelled_any = true;
        }
        let readiness = ready::classify_tool_readiness(t, c, &conf);
        for lim in &readiness.limitations {
            limitations.push(json!({
                "tool_id": t.id,
                "tool_name": t.name,
                "key": lim.key,
                "title": lim.title,
                "reason": lim.reason,
                "settings_url": lim.settings_url,
                "manual_steps": lim.manual_steps,
            }));
        }
        results.push(json!({
            "id": t.id,
            "name": t.name,
            "phase": phase,
            "message": message,
            "state": c.state,
            "status": readiness.status,
            "ready": readiness.ready,
            "version": c.version,
            "on_path": c.on_path,
            "missing_requirements": readiness.missing_requirements,
            "limitations": readiness.limitations,
        }));
    }

    save_last_failed(&pack.id, failed_ids.clone());

    let code = if cancelled_any {
        exit_code::SIGINT
    } else if auth_failed {
        exit_code::AUTH
    } else if !failed_ids.is_empty() {
        exit_code::FAILED
    } else {
        exit_code::OK
    };

    if global.json {
        print_json(&json!({
            "command": "install",
            "ok": code == exit_code::OK,
            "exit_code": code,
            "headless": true,
            "pack": pack.id,
            "retry_failed": retry_failed,
            "auth_failed": auth_failed,
            "failed_tools": failed_ids,
            "results": results,
            "limitations": limitations,
            "skipped_gui_limitations_count": limitations.len(),
            "log_path": tools::log_path().display().to_string(),
        }));
    } else {
        println!("Install summary for pack `{}`:", pack.id);
        for r in &results {
            println!(
                "  {:<18} [{:<10}] ({:<22}) {}",
                r["id"].as_str().unwrap_or(""),
                r["phase"].as_str().unwrap_or(""),
                r["status"].as_str().unwrap_or(""),
                r["message"].as_str().unwrap_or("")
            );
        }
        if !limitations.is_empty() {
            println!("\nGUI-only limitations (skipped cleanly, {} items):", limitations.len());
            for (t, c) in chosen.iter().zip(fresh_checks.iter()) {
                let r = ready::classify_tool_readiness(t, c, &conf);
                if !r.limitations.is_empty() {
                    println!("  {} ({}):", t.name, t.id);
                    print_limitations_human(&r.limitations, "    ");
                }
            }
        }
        println!("\nLog: {}", tools::log_path().display());
    }

    code
}

fn run_setup(
    global: &GlobalOpts,
    pack_id: Option<String>,
    tool_ids: Vec<String>,
    _all: bool,
    fix_path: bool,
    confirm: Vec<String>,
    unconfirm: Vec<String>,
) -> i32 {
    let pack = match resolve_pack(pack_id.as_deref()) {
        Ok(p) => p,
        Err(e) => return emit_error(global, "setup", exit_code::FAILED, &e),
    };
    let selected = match select_tools(&pack, &tool_ids) {
        Ok(t) => t,
        Err(e) => return emit_error(global, "setup", exit_code::USAGE, &e),
    };

    let conf = confirmations_file();
    for pair in &confirm {
        let Some((id, key)) = pair.split_once(':') else {
            return emit_error(global, "setup", exit_code::USAGE, &format!("Invalid --confirm `{pair}` (expected TOOL_ID:KEY)"));
        };
        ready::set_confirmed(&conf, id, key, true);
    }
    for pair in &unconfirm {
        let Some((id, key)) = pair.split_once(':') else {
            return emit_error(global, "setup", exit_code::USAGE, &format!("Invalid --unconfirm `{pair}` (expected TOOL_ID:KEY)"));
        };
        ready::set_confirmed(&conf, id, key, false);
    }

    let mut path_fixed = Vec::new();
    if fix_path {
        let initial = tools::check_all(&selected);
        for (t, c) in selected.iter().zip(initial.iter()) {
            if c.state == State::Installed && !c.on_path && tools::register_tool_path(t) == Some(true) {
                path_fixed.push(t.id.clone());
            }
        }
    }

    let checks = tools::check_all(&selected);
    let mut rows = Vec::new();
    let mut limitations = Vec::new();
    let mut has_actionable_issue = false;

    for (t, c) in selected.iter().zip(checks.iter()) {
        let r = ready::classify_tool_readiness(t, c, &conf);
        // Only broken or CLI-fixable missing requirements (on explicitly checked tools) mark non-ready failure;
        // GUI-only limitations are explicitly reported and skipped cleanly.
        if matches!(r.status, "partial" | "needs_setup") {
            has_actionable_issue = true;
        }
        for lim in &r.limitations {
            limitations.push(json!({
                "tool_id": t.id,
                "tool_name": t.name,
                "key": lim.key,
                "title": lim.title,
                "reason": lim.reason,
                "settings_url": lim.settings_url,
                "manual_steps": lim.manual_steps,
            }));
        }
        rows.push((t, c, r));
    }

    // `check --tool <id>` returns non-zero only if an explicitly requested tool is broken or missing CLI requirements,
    // NEVER because of GUI-only limitations (which exit 0 with explicit LIMITATION reporting).
    let code = if !tool_ids.is_empty() && has_actionable_issue {
        exit_code::FAILED
    } else {
        exit_code::OK
    };

    if global.json {
        let tools_json: Vec<Value> = rows.iter().map(|(t, c, r)| tool_status_json(t, c, r)).collect();
        print_json(&json!({
            "command": "check",
            "ok": code == exit_code::OK,
            "exit_code": code,
            "headless": true,
            "pack": pack.id,
            "path_fixed": path_fixed,
            "tools": tools_json,
            "limitations": limitations,
            "skipped_gui_limitations_count": limitations.len(),
        }));
    } else {
        if !path_fixed.is_empty() {
            println!("Fixed PATH for: {}", path_fixed.join(", "));
        }
        for (t, c, r) in &rows {
            let ver = if c.version.is_empty() { "" } else { c.version.as_str() };
            println!("{:<18} {:<24} {}", t.id, r.status, ver);
            for item in &r.items {
                if item.status != "ok" && item.status != "confirmed" {
                    let tag = if item.gui_only { "LIMITATION (GUI required)" } else { "MISSING" };
                    println!("  - [{tag}] {}: {}", item.key, item.title);
                    if let Some(url) = &item.settings_url {
                        println!("      URL: {url}");
                    }
                    for (idx, step) in item.steps.iter().enumerate() {
                        println!("      {}. {step}", idx + 1);
                    }
                }
            }
        }
    }

    code
}

fn run_configure(global: &GlobalOpts, pack_id: Option<String>, dock: bool, trackpad: bool, path: bool, all: bool) -> i32 {
    let want_dock = all || dock;
    let want_trackpad = all || trackpad;
    let want_path = all || path;

    let backups = backups_dir();
    let mut actions = Vec::new();
    let mut failed = false;

    if want_trackpad {
        if !setup::is_laptop() {
            actions.push(json!({
                "target": "trackpad",
                "status": "skipped",
                "message": "Not a laptop Mac; tap-to-click setting is not applicable.",
            }));
        } else if setup::enable_tap_to_click(&backups) {
            actions.push(json!({
                "target": "trackpad",
                "status": "applied",
                "message": "Tap to click enabled (prior trackpad state backed up).",
                "backup_available": setup::has_trackpad_backup(&backups),
            }));
        } else {
            failed = true;
            actions.push(json!({
                "target": "trackpad",
                "status": "failed",
                "message": "Could not enable tap to click.",
            }));
        }
    }

    if want_dock {
        let apps = setup::dock_apps(&tools::app_dirs());
        match setup::apply_dock(&backups, &apps) {
            Ok(DockChange { removed, added, backup }) => {
                let changed = backup.is_some();
                actions.push(json!({
                    "target": "dock",
                    "status": if changed { "applied" } else { "unchanged" },
                    "removed": removed,
                    "added": added,
                    "backup_path": backup.as_ref().map(|p| p.display().to_string()),
                    "message": if changed {
                        format!("Dock updated (backup saved to {})", backup.as_ref().unwrap().display())
                    } else {
                        "The Dock is already configured as requested.".into()
                    },
                }));
            }
            Err(e) => {
                failed = true;
                actions.push(json!({
                    "target": "dock",
                    "status": "failed",
                    "message": render_en_or_lang(&e),
                }));
            }
        }
    }

    if want_path {
        match resolve_pack(pack_id.as_deref()) {
            Ok(pack) => {
                let checks = tools::check_all(&pack.tools);
                let mut registered = Vec::new();
                let mut still_missing = Vec::new();
                for (t, c) in pack.tools.iter().zip(checks.iter()) {
                    if c.state == State::Installed && tools::command_of(t).is_some() {
                        match tools::register_tool_path(t) {
                            Some(true) => registered.push(t.id.clone()),
                            Some(false) => still_missing.push(t.id.clone()),
                            None => {}
                        }
                    }
                }
                if !still_missing.is_empty() {
                    failed = true;
                }
                let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
                actions.push(json!({
                    "target": "path",
                    "status": if still_missing.is_empty() { "applied" } else { "failed" },
                    "registered": registered,
                    "unreachable": still_missing,
                    "managed_entries": shellpath::has_managed_entries(&home),
                    "message": if still_missing.is_empty() {
                        format!("Verified/registered PATH for {} installed CLI tool(s).", registered.len())
                    } else {
                        format!("Commands still unreachable in login shell: {}", still_missing.join(", "))
                    },
                }));
            }
            Err(e) => {
                failed = true;
                actions.push(json!({
                    "target": "path",
                    "status": "failed",
                    "message": e,
                }));
            }
        }
    }

    let code = if failed { exit_code::FAILED } else { exit_code::OK };
    if global.json {
        print_json(&json!({
            "command": "configure",
            "ok": !failed,
            "exit_code": code,
            "headless": true,
            "backups_dir": backups.display().to_string(),
            "actions": actions,
        }));
    } else {
        for a in &actions {
            println!(
                "[{}] {}: {}",
                a["status"].as_str().unwrap_or(""),
                a["target"].as_str().unwrap_or(""),
                a["message"].as_str().unwrap_or("")
            );
        }
    }
    code
}

fn run_rollback(global: &GlobalOpts, dock: bool, trackpad: bool, path: bool, all: bool) -> i32 {
    let want_dock = all || dock;
    let want_trackpad = all || trackpad;
    let want_path = all || path;

    let backups = backups_dir();
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut actions = Vec::new();
    let mut failed = false;

    if want_dock {
        if !setup::has_dock_backup(&backups) {
            actions.push(json!({
                "target": "dock",
                "status": "skipped",
                "message": "No saved Dock backup was found.",
            }));
        } else {
            match setup::restore_dock(&backups) {
                Ok(file) => actions.push(json!({
                    "target": "dock",
                    "status": "restored",
                    "backup_path": file.display().to_string(),
                    "message": format!("Restored Dock from {}", file.display()),
                })),
                Err(e) => {
                    failed = true;
                    actions.push(json!({
                        "target": "dock",
                        "status": "failed",
                        "message": render_en_or_lang(&e),
                    }));
                }
            }
        }
    }

    if want_trackpad {
        if !setup::has_trackpad_backup(&backups) {
            actions.push(json!({
                "target": "trackpad",
                "status": "skipped",
                "message": "No saved trackpad backup was found.",
            }));
        } else {
            match setup::revert_tap_to_click(&backups) {
                Ok(()) => actions.push(json!({
                    "target": "trackpad",
                    "status": "restored",
                    "message": "Reverted trackpad tap-to-click to prior state.",
                })),
                Err(e) => {
                    failed = true;
                    actions.push(json!({
                        "target": "trackpad",
                        "status": "failed",
                        "message": render_en_or_lang(&e),
                    }));
                }
            }
        }
    }

    if want_path {
        match shellpath::revoke_all(&home) {
            Ok(files) if files.is_empty() => actions.push(json!({
                "target": "path",
                "status": "skipped",
                "files": [],
                "message": "No Checktoli-managed PATH entries were found.",
            })),
            Ok(files) => {
                let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
                actions.push(json!({
                    "target": "path",
                    "status": "restored",
                    "files": names,
                    "message": format!("Removed Checktoli PATH entries from {}", names.join(", ")),
                }));
            }
            Err(e) => {
                failed = true;
                actions.push(json!({
                    "target": "path",
                    "status": "failed",
                    "message": format!("Could not update shell profile: {e}"),
                }));
            }
        }
    }

    let code = if failed { exit_code::FAILED } else { exit_code::OK };
    if global.json {
        print_json(&json!({
            "command": "rollback",
            "ok": !failed,
            "exit_code": code,
            "headless": true,
            "actions": actions,
        }));
    } else {
        for a in &actions {
            println!(
                "[{}] {}: {}",
                a["status"].as_str().unwrap_or(""),
                a["target"].as_str().unwrap_or(""),
                a["message"].as_str().unwrap_or("")
            );
        }
    }
    code
}

fn run_uninstall(global: &GlobalOpts, pack_id: Option<String>, tool_ids: Vec<String>, yes: bool, force: bool) -> i32 {
    let pack = match resolve_pack(pack_id.as_deref()) {
        Ok(p) => p,
        Err(e) => return emit_error(global, "uninstall", exit_code::FAILED, &e),
    };
    let selected = match select_tools(&pack, &tool_ids) {
        Ok(t) => t,
        Err(e) => return emit_error(global, "uninstall", exit_code::USAGE, &e),
    };

    // Preflight all requested tools: external errors, shared dependency / high-impact warnings, and sudo needs.
    let infos: Vec<tools::UninstallInfo> = selected.iter().map(|t| tools::uninstall_info(&pack.tools, t)).collect();
    let mut needs_admin_names = Vec::new();

    for info in &infos {
        if info.already_missing {
            continue;
        }
        if let Some(ext) = &info.external_error {
            return emit_error(global, "uninstall", exit_code::FAILED, &render_en_or_lang(ext));
        }
        let shared = !info.dependents.is_empty() || info.extra_warning.is_some();
        if shared && !force {
            let mut warn = format!("{} is a shared dependency", info.name);
            if !info.dependents.is_empty() {
                warn.push_str(&format!(" required by: {}", info.dependents.join(", ")));
            }
            if let Some(extra) = &info.extra_warning {
                warn.push_str(&format!(". {}", render_en_or_lang(extra)));
            }
            if global.non_interactive || global.json {
                return emit_error(
                    global,
                    "uninstall",
                    exit_code::CONFIRM_REQUIRED,
                    &format!("{warn}. Re-run with --force to uninstall anyway."),
                );
            }
            eprintln!("Warning: {warn}");
            match confirm_tty(&format!("Uninstall {} anyway? [y/N]: ", info.name)) {
                Ok(true) => {}
                _ => {
                    return emit_error(
                        global,
                        "uninstall",
                        exit_code::CONFIRM_REQUIRED,
                        "Uninstall aborted (re-run with --force to confirm shared dependency removal).",
                    );
                }
            }
        } else if !shared && !yes && !force {
            if global.non_interactive || global.json {
                return emit_error(
                    global,
                    "uninstall",
                    exit_code::CONFIRM_REQUIRED,
                    &format!("Confirmation required to uninstall {}. Pass --yes (or --force).", info.name),
                );
            }
            let running_note = if info.running { " (currently running; will be quit first)" } else { "" };
            match confirm_tty(&format!("Uninstall {}{running_note}? [y/N]: ", info.name)) {
                Ok(true) => {}
                _ => return emit_error(global, "uninstall", exit_code::CONFIRM_REQUIRED, "Uninstall cancelled by user."),
            }
        }
        if info.needs_admin {
            needs_admin_names.push(info.name.clone());
        }
    }

    let secret = if needs_admin_names.is_empty() {
        None
    } else {
        match acquire_admin_secret(global, &format!("uninstalling {}", needs_admin_names.join(", ")), false) {
            Ok(s) => s,
            Err((code, msg)) => return emit_error(global, "uninstall", code, &msg),
        }
    };

    let installer = Arc::new(Installer::with_log_headless(tools::log_path()));
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let _sig_guard = CancelRegistration::register(cancel_flag.clone());

    let bridge_stop = Arc::new(AtomicBool::new(false));
    let bridge_stop_w = bridge_stop.clone();
    let installer_w = installer.clone();
    let cancel_w = cancel_flag.clone();
    let bridge = std::thread::spawn(move || {
        while !bridge_stop_w.load(Relaxed) {
            if cancel_w.load(Relaxed) {
                installer_w.cancel.store(true, Relaxed);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    });

    let conf = confirmations_file();
    let mut results = Vec::new();
    let mut any_failed = false;
    let mut any_auth_failed = false;
    let mut any_cancelled = false;

    for tool in &selected {
        let (removed, auth_failed) = installer.run_uninstall(&pack.tools, tool, secret.clone(), &|_, _| {});
        if removed {
            ready::clear_confirmed_for_tool(&conf, &tool.id);
        }
        let step = installer.steps.lock().unwrap().get(&tool.id).cloned();
        let phase = step.as_ref().map(|s| s.phase).unwrap_or("failed");
        let message = step.as_ref().map(|s| render_en_or_lang(&s.message)).unwrap_or_default();
        let after = tools::check(tool);
        if auth_failed {
            any_auth_failed = true;
        }
        if phase == "cancelled" {
            any_cancelled = true;
        }
        if !removed {
            any_failed = true;
        }
        results.push(json!({
            "id": tool.id,
            "name": tool.name,
            "phase": phase,
            "removed": removed,
            "verified_missing": after.state == State::Missing,
            "message": message,
        }));
    }

    bridge_stop.store(true, Relaxed);
    let _ = bridge.join();

    let code = if any_cancelled {
        exit_code::SIGINT
    } else if any_auth_failed {
        exit_code::AUTH
    } else if any_failed {
        exit_code::FAILED
    } else {
        exit_code::OK
    };

    if global.json {
        print_json(&json!({
            "command": "uninstall",
            "ok": code == exit_code::OK,
            "exit_code": code,
            "headless": true,
            "pack": pack.id,
            "results": results,
        }));
    } else {
        for r in &results {
            println!(
                "  {:<18} [{:<10}] {}",
                r["id"].as_str().unwrap_or(""),
                r["phase"].as_str().unwrap_or(""),
                r["message"].as_str().unwrap_or("")
            );
        }
    }
    code
}

/// Main CLI entrypoint returning the process exit code.
pub fn run(args: &[String]) -> i32 {
    let parsed = match parse_args(args) {
        Ok(p) => p,
        Err(e) => {
            let wants_json = args.iter().any(|a| a == "--json");
            let g = GlobalOpts { json: wants_json, ..Default::default() };
            return emit_error(&g, "cli", exit_code::USAGE, &e.message);
        }
    };

    if let Some(code) = parsed.global.lang.clone().or_else(|| std::env::var("CHECKTOLI_LANG").ok()) {
        if !i18n::set_lang(&code) {
            eprintln!("{}", i18n::render(&tr!("Unknown language: {0}", code), "en"));
        }
    }

    match parsed.command {
        CommandKind::Version => {
            if parsed.global.json {
                print_json(&json!({
                    "name": "checktoli",
                    "version": env!("CARGO_PKG_VERSION"),
                    "headless": true,
                }));
            } else {
                println!("checktoli {}", env!("CARGO_PKG_VERSION"));
            }
            exit_code::OK
        }
        CommandKind::Help(sub) => {
            print!("{}", help_text(sub.as_deref()));
            exit_code::OK
        }
        CommandKind::Scan(opts) => run_scan(&parsed.global, *opts),
        CommandKind::Status { pack, list_packs, tools } => run_status(&parsed.global, pack, list_packs, tools),
        CommandKind::Install { pack, tools, retry_failed } => run_install(&parsed.global, pack, tools, retry_failed),
        CommandKind::Setup { pack, tools, all, fix_path, confirm, unconfirm } => {
            run_setup(&parsed.global, pack, tools, all, fix_path, confirm, unconfirm)
        }
        CommandKind::Configure { pack, dock, trackpad, path, all } => run_configure(&parsed.global, pack, dock, trackpad, path, all),
        CommandKind::Rollback { dock, trackpad, path, all } => run_rollback(&parsed.global, dock, trackpad, path, all),
        CommandKind::Uninstall { pack, tools, yes, force } => run_uninstall(&parsed.global, pack, tools, yes, force),
    }
}

/// Helper kept for legacy scan formatting tests and unused-warning avoidance.
pub fn scan_status_is_limitation(status: Status, id: &str) -> bool {
    let dummy = model::item("", id, "", status, "", "");
    ready::scan_item_limitation(&dummy).is_some()
}
