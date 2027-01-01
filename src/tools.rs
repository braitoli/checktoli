//! Tool packs: reads `packs/*.json`, checks every tool, installs missing or broken tools,
//! and uninstalls per tool with running-app quit, atomic rollback, and verification.
//! Never reinstalls a healthy tool, and only reports Installed or Uninstalled after re-checking.
use crate::admin::{self, Askpass, Secret};
use crate::i18n;
use crate::shellpath;
use crate::sys;
use crate::{k, tr};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static NEXT_SEQ: AtomicUsize = AtomicUsize::new(1);
static ACTIVE: Mutex<ActiveResources> = Mutex::new(ActiveResources {
    pgids: Vec::new(),
    mounts: Vec::new(),
    temp_dirs: Vec::new(),
});

struct ActiveResources {
    pgids: Vec<i32>,
    mounts: Vec<PathBuf>,
    temp_dirs: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecErr {
    Cancelled,
    AuthFailed(String),
    Failed(String),
}

impl ExecErr {
    pub fn message(&self) -> String {
        match self {
            ExecErr::Cancelled => i18n::t("Stopped"),
            ExecErr::AuthFailed(s) | ExecErr::Failed(s) => s.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Install {
    /// Latest URL and sha256 from Homebrew's public cask API (does not require brew installed).
    Cask { token: String },
    /// Direct publisher DMG or ZIP download.
    Url { url: String, url_intel: Option<String> },
    /// Publisher Sparkle appcast feed: picks the latest full release download.
    Sparkle { feed: String },
    /// Official publisher CLI installer script.
    Script { url: String, #[serde(default)] args: Vec<String> },
    AppStore { id: String },
    /// Official Homebrew installer (`NONINTERACTIVE=1`, admin password via private askpass socket).
    Homebrew { url: String },
    /// `brew install`; formula names match command names so only missing/broken ones are touched.
    Brew { formulae: Vec<String> },
    /// `npm install -g`.
    Npm { package: String },
}

#[derive(Clone, Debug, Deserialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub app: Option<String>,
    pub cli: Option<String>,
    /// Commands that must succeed to count as installed, e.g. "ffprobe -version". Empty = `cli --version`.
    #[serde(default)]
    pub probes: Vec<String>,
    /// Tool IDs that must be installed first (and appear earlier in the pack).
    #[serde(default)]
    pub requires: Vec<String>,
    /// Expected Apple code-signing TeamIdentifier.
    pub team: Option<String>,
    /// CLI inside the `.app` bundle (relative to `.app`), which must also run to count as installed.
    pub app_cli: Option<String>,
    /// Remaining post-install note shown to the user.
    pub note: Option<String>,
    /// Permissions, sign-ins and settings the tool needs before it is usable (see ready.rs).
    #[serde(default)]
    pub needs: Vec<String>,
    /// The name macOS lists for Accessibility and Screen Recording when a helper app holds them.
    pub helper: Option<String>,
    pub install: Install,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub tools: Vec<Tool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Missing,
    Installed,
    Broken,
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub state: State,
    pub version: String,
    pub detail: String,
    /// False when the tool has a command that a new Terminal window cannot run.
    pub on_path: bool,
    /// Checklist items still open (see ready.rs); filled in by the app for installed tools.
    #[serde(skip)]
    pub left: usize,
}

/// Progress of one tool during an install or uninstall run.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    /// "queued" | "running" | "done" | "skipped" | "cancelled" | "manual" | "failed"
    pub phase: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallInfo {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub already_missing: bool,
    pub running: bool,
    pub needs_admin: bool,
    pub dependents: Vec<String>,
    pub extra_warning: Option<String>,
    pub external_error: Option<String>,
}

#[derive(Default)]
pub struct Installer {
    pub busy: AtomicBool,
    pub cancel: AtomicBool,
    /// When true (SSH / UI-less CLI), never launch GUI apps (App Store, AppleEvents dialogs) and emit structured LIMITATION phases.
    pub headless: bool,
    pub steps: Mutex<HashMap<String, Step>>,
    /// Persistent install log path; `None` disables disk logging (in tests).
    pub log: Option<PathBuf>,
    /// Active secret for the current run, used only to redact accidental echoes from logs.
    secret: Mutex<Option<Arc<Secret>>>,
}

struct SecretScope<'a>(&'a Installer);
impl Drop for SecretScope<'_> {
    fn drop(&mut self) {
        *self.0.secret.lock().unwrap() = None;
    }
}

struct PgidGuard(i32);
impl PgidGuard {
    fn new(pgid: i32) -> Self {
        if let Ok(mut a) = ACTIVE.lock() {
            a.pgids.push(pgid);
        }
        Self(pgid)
    }
}
impl Drop for PgidGuard {
    fn drop(&mut self) {
        if let Ok(mut a) = ACTIVE.lock() {
            a.pgids.retain(|&p| p != self.0);
        }
    }
}

struct DmgGuard(PathBuf);
impl DmgGuard {
    fn new(mount: PathBuf) -> Self {
        if let Ok(mut a) = ACTIVE.lock() {
            a.mounts.push(mount.clone());
        }
        Self(mount)
    }
}
impl Drop for DmgGuard {
    fn drop(&mut self) {
        let _ = detach_dmg(&self.0);
        if let Ok(mut a) = ACTIVE.lock() {
            a.mounts.retain(|m| m != &self.0);
        }
    }
}

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new(dir: PathBuf) -> Self {
        if let Ok(mut a) = ACTIVE.lock() {
            a.temp_dirs.push(dir.clone());
        }
        Self(dir)
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        cleanup_work_dir(&self.0);
        if let Ok(mut a) = ACTIVE.lock() {
            a.temp_dirs.retain(|d| d != &self.0);
        }
    }
}

pub fn log_path() -> PathBuf {
    home().join("Library/Logs/Checktoli/install.log")
}

/// Sends SIGTERM to the entire process group first so `brew`/`hdiutil` release locks, then SIGKILL.
pub fn terminate_pgid(pgid: i32) {
    if pgid <= 1 {
        return;
    }
    unsafe { libc::killpg(pgid, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline {
        if unsafe { libc::killpg(pgid, 0) } != 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    unsafe { libc::killpg(pgid, libc::SIGKILL) };
}

/// POSIX mountpoint check: compares device ID (`st_dev`) of `path` with its parent directory.
pub fn is_mountpoint(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else { return false };
    let Some(parent) = path.parent().and_then(|p| fs::symlink_metadata(p).ok()) else { return false };
    meta.dev() != parent.dev()
}

fn has_live_mount_inside(dir: &Path) -> bool {
    is_mountpoint(dir) || is_mountpoint(&dir.join("mnt"))
}

pub fn detach_dmg(mount: &Path) -> bool {
    if !is_mountpoint(mount) {
        return true;
    }
    let m = mount.display().to_string();
    let _ = sys::run("/usr/bin/hdiutil", &["detach", "-quiet", &m], 15);
    if !is_mountpoint(mount) {
        return true;
    }
    std::thread::sleep(Duration::from_millis(200));
    let _ = sys::run("/usr/bin/hdiutil", &["detach", "-quiet", "-force", &m], 15);
    if !is_mountpoint(mount) {
        return true;
    }
    let _ = sys::run("/usr/sbin/diskutil", &["unmount", "force", &m], 15);
    !is_mountpoint(mount)
}

fn cleanup_work_dir(dir: &Path) {
    let _ = detach_dmg(&dir.join("mnt"));
    // Always delete multi-hundred-MB downloads and extracted trees even if a kernel mount is still busy.
    let _ = fs::remove_file(dir.join("download"));
    let _ = fs::remove_dir_all(dir.join("out"));
    if !has_live_mount_inside(dir) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Terminates all active child process groups, detaches active DMGs, and deletes active staging/askpass folders.
pub fn emergency_cleanup() {
    let (pgids, mounts, dirs) = match ACTIVE.lock() {
        Ok(mut a) => (
            std::mem::take(&mut a.pgids),
            std::mem::take(&mut a.mounts),
            std::mem::take(&mut a.temp_dirs),
        ),
        Err(_) => return,
    };
    for pgid in pgids {
        terminate_pgid(pgid);
    }
    for mount in mounts {
        let _ = detach_dmg(&mount);
    }
    for dir in dirs {
        cleanup_work_dir(&dir);
    }
    admin::cleanup_all();
}

/// Removes dead-PID staging, work, and askpass folders left behind by an earlier crash or `SIGKILL`.
pub fn sweep_stale_artifacts() {
    admin::sweep_stale();
    let uid = unsafe { libc::geteuid() };
    let me = std::process::id();
    for (base, prefix) in [
        (std::env::temp_dir(), "checktoli-install-"),
        (PathBuf::from("/tmp"), "checktoli-install-"),
        (PathBuf::from("/Applications"), ".checktoli-"),
    ] {
        for entry in fs::read_dir(&base).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(rest) = name.to_str().and_then(|s| s.strip_prefix(prefix)) else { continue };
            let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<u32>().ok()) else { continue };
            if pid == me || admin::pid_alive(pid) {
                continue;
            }
            let path = entry.path();
            if path.symlink_metadata().is_ok_and(|m| m.uid() == uid && m.is_dir()) {
                cleanup_work_dir(&path);
            }
        }
    }
}

/// Reads pack definitions bundled inside the app (they control which commands can run).
fn pack_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let real = fs::canonicalize(&exe).unwrap_or(exe);
    let beside = real.parent()?.parent()?.join("Resources/packs");
    if beside.is_dir() {
        return Some(beside);
    }
    let manifest_packs = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs");
    if (cfg!(debug_assertions) || real.starts_with(env!("CARGO_MANIFEST_DIR"))) && manifest_packs.is_dir() {
        return Some(manifest_packs);
    }
    None
}

pub fn packs() -> Vec<Pack> {
    let mut files: Vec<PathBuf> = pack_dir().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files.iter().filter_map(|p| serde_json::from_slice(&fs::read(p).ok()?).ok()).collect()
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// Apps launched from Finder lack the user's shell PATH, so list standard CLI binary locations explicitly.
pub fn bin_dirs() -> Vec<PathBuf> {
    let h = home();
    let mut dirs = vec![h.join(".local/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    let npm_global = h.join(".npm-global/bin");
    if npm_global.is_dir() {
        dirs.push(npm_global);
    }
    dirs
}

pub fn path_env() -> String {
    let mut p: Vec<String> = bin_dirs().iter().map(|d| d.display().to_string()).collect();
    p.push("/usr/bin:/bin:/usr/sbin:/sbin".into());
    p.join(":")
}

pub fn app_dirs() -> Vec<PathBuf> {
    vec!["/Applications".into(), home().join("Applications")]
}

fn team_of(path: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/codesign").args(["-dv"]).arg(path).output().ok()?;
    String::from_utf8_lossy(&out.stderr).lines().find_map(|l| l.strip_prefix("TeamIdentifier=")).map(String::from)
}

/// When `CFBundleExecutable` is omitted (e.g. Muse), macOS uses the bundle stem as the executable name.
fn executable(app: &Path, declared: &str) -> PathBuf {
    let name = if declared.is_empty() { app.file_stem().unwrap_or_default() } else { declared.as_ref() };
    app.join("Contents/MacOS").join(name)
}

/// Signature integrity check: extra runtime files added inside the bundle (models, bytecode caches)
/// do not count as damage, whereas modified or missing sealed files do.
fn seal_intact(app: &Path) -> bool {
    Command::new("/usr/bin/codesign").args(["--verify", "--verbose=2"]).arg(app).output()
        .is_ok_and(|o| o.status.success() || only_added(&[o.stderr, o.stdout].map(|b| String::from_utf8_lossy(&b).into_owned()).join("\n")))
}

fn only_added(report: &str) -> bool {
    let changes: Vec<&str> = report.lines().filter(|l| l.starts_with("file ")).collect();
    report.contains("a sealed resource is missing or invalid") && !changes.is_empty() && changes.iter().all(|l| l.starts_with("file added:"))
}

fn check_app(app: &Path, team: Option<&str>) -> Check {
    let info = plist::Value::from_file(app.join("Contents/Info.plist")).ok().and_then(|v| v.into_dictionary());
    let get = |k: &str| info.as_ref().and_then(|d| d.get(k)).and_then(|v| v.as_string()).unwrap_or_default().to_string();
    let version = get("CFBundleShortVersionString");
    let broken = |why: String| Check { state: State::Broken, version: version.clone(), detail: why, on_path: true, left: 0 };
    if info.is_none() || !executable(app, &get("CFBundleExecutable")).is_file() {
        return broken(i18n::t("the app is missing its executable"));
    }
    if !seal_intact(app) {
        return broken(i18n::t("broken signature: files in the app are missing or changed"));
    }
    if let Some(want) = team {
        let got = team_of(app).unwrap_or_default();
        if got != want {
            return broken(tr!("signature is not from the expected publisher ({0})", got));
        }
    }
    Check { state: State::Installed, version, detail: app.display().to_string(), on_path: true, left: 0 }
}

pub fn installed_app(t: &Tool) -> Option<PathBuf> {
    t.app.as_ref().and_then(|a| app_dirs().iter().map(|d| d.join(a)).find(|p| p.exists()))
}

pub fn installed_apps(t: &Tool) -> Vec<PathBuf> {
    let Some(a) = &t.app else { return Vec::new() };
    app_dirs().into_iter().map(|d| d.join(a)).filter(|p| p.exists()).collect()
}

fn check_bundle_for_tool(t: &Tool, app: &Path) -> Check {
    let found = check_app(app, t.team.as_deref());
    let Some(inside) = t.app_cli.as_ref().filter(|_| found.state == State::Installed) else { return found };
    let bin = app.join(inside).display().to_string();
    match sys::run_with(&bin, &["--version"], 30, Some(&path_env())) {
        Some(o) if o.ok => found,
        _ => Check { state: State::Broken, detail: tr!("command {0} inside the app does not run", inside), ..found },
    }
}

pub fn check(t: &Tool) -> Check {
    let missing = Check { state: State::Missing, version: String::new(), detail: String::new(), on_path: true, left: 0 };
    if let Some(app) = installed_app(t) {
        return check_bundle_for_tool(t, &app);
    }
    let Some(cli) = &t.cli else { return missing };
    check_cli(cli, &t.probes, &bin_dirs())
}

fn find_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.symlink_metadata().is_ok())
}

/// Missing main command = Missing; main command present while a companion command fails = Broken.
fn check_cli(cli: &str, probes: &[String], dirs: &[PathBuf]) -> Check {
    let Some(main) = find_in(dirs, cli) else { return Check { state: State::Missing, version: String::new(), detail: String::new(), on_path: true, left: 0 } };
    let broken = |detail: String| Check { state: State::Broken, version: String::new(), detail, on_path: true, left: 0 };
    let default = [format!("{cli} --version")];
    let probes = if probes.is_empty() { &default[..] } else { probes };
    let path = path_env();
    let mut versions = Vec::new();
    for probe in probes {
        let mut words = probe.split_whitespace();
        let name = words.next().unwrap_or_default();
        let Some(bin) = find_in(dirs, name) else { return broken(tr!("missing command {0}", name)) };
        let args: Vec<&str> = words.collect();
        match sys::run_with(&bin.display().to_string(), &args, 60, Some(&path)) {
            Some(o) if o.ok => {
                let line = o.stdout.lines().next().unwrap_or_default().split(" Copyright").next().unwrap_or_default().trim();
                versions.push(if probes.len() > 1 && line.starts_with(|c: char| c.is_ascii_digit() || c == 'v') { format!("{name} {line}") } else { line.to_string() });
            }
            _ => return broken(tr!("{0} {1} does not run", bin.display(), args.join(" "))),
        }
    }
    Check { state: State::Installed, version: versions.join(" · "), detail: main.display().to_string(), on_path: true, left: 0 }
}

/// Selected tools (`ids` empty = whole pack) plus transitive prerequisites, keeping pack order.
pub fn with_requirements(all: &[Tool], ids: &[String]) -> Vec<Tool> {
    let mut want: Vec<&str> = all.iter().filter(|t| ids.is_empty() || ids.contains(&t.id)).map(|t| t.id.as_str()).collect();
    let mut next = 0;
    while next < want.len() {
        if let Some(t) = all.iter().find(|t| t.id == want[next]) {
            for r in &t.requires {
                if !want.contains(&r.as_str()) {
                    want.push(r);
                }
            }
        }
        next += 1;
    }
    all.iter().filter(|t| want.contains(&t.id.as_str())).cloned().collect()
}

/// Adds `dir` to `cliPluginsExtraDirs` in `~/.docker/config.json`, preserving all other keys.
fn add_plugin_dir(config: &Path, dir: &str) -> Result<(), String> {
    let mut json: serde_json::Value = match fs::read(config) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| tr!("{0} is not valid JSON: {1}", config.display(), e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(e.to_string()),
    };
    let dirs = json.as_object_mut().ok_or_else(|| i18n::t("the docker config is not a JSON object"))?.entry("cliPluginsExtraDirs").or_insert_with(|| serde_json::json!([]));
    let list = dirs.as_array_mut().ok_or_else(|| tr!("{0} is not a list", "cliPluginsExtraDirs"))?;
    if list.iter().any(|d| d == dir) {
        return Ok(());
    }
    list.push(dir.into());
    let _ = config.parent().map(fs::create_dir_all);
    fs::write(config, serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Removes Checktoli's plugin entry from `~/.docker/config.json` without disturbing user settings.
fn remove_plugin_dir(config: &Path, dir: &str) -> Result<(), String> {
    let bytes = match fs::read(config) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let Ok(mut json) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return Ok(()) };
    let Some(obj) = json.as_object_mut() else { return Ok(()) };
    let remove_key = if let Some(list) = obj.get_mut("cliPluginsExtraDirs").and_then(|v| v.as_array_mut()) {
        let before = list.len();
        list.retain(|d| d.as_str() != Some(dir));
        if list.len() == before {
            return Ok(());
        }
        list.is_empty()
    } else {
        return Ok(());
    };
    if remove_key {
        obj.remove("cliPluginsExtraDirs");
    }
    fs::write(config, serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Active Homebrew prefix (`/opt/homebrew` or `/usr/local`).
fn brew_prefix() -> Option<PathBuf> {
    find_in(&bin_dirs(), "brew")?.parent()?.parent().map(PathBuf::from)
}

fn brew_has_formula(formula: &str) -> bool {
    brew_prefix().is_some_and(|p| p.join("Cellar").join(formula).is_dir() || p.join("opt").join(formula).exists())
}

fn brew_managed_package_count() -> usize {
    let Some(prefix) = brew_prefix() else { return 0 };
    ["Cellar", "Caskroom"].iter().map(|sub| {
        fs::read_dir(prefix.join(sub)).into_iter().flatten().flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .count()
    }).sum()
}

/// Of `tools` (in pack order), those a run without a password has to skip: what needs sudo and
/// is missing, and everything missing that depends on it.
pub fn blocked_without_admin(tools: &[Tool]) -> Vec<&Tool> {
    let mut out: Vec<&Tool> = Vec::new();
    for t in tools {
        if (needs_admin(t) || t.requires.iter().any(|r| out.iter().any(|b| &b.id == r))) && check(t).state != State::Installed {
            out.push(t);
        }
    }
    out
}

fn dir_writable(dir: &Path) -> bool {
    let Ok(cstr) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else { return false };
    unsafe { libc::access(cstr.as_ptr(), libc::W_OK) == 0 }
}

fn can_modify_path_without_sudo(path: &Path) -> bool {
    let uid = unsafe { libc::geteuid() };
    let parent_ok = path.parent().is_some_and(dir_writable);
    let owner_ok = path.symlink_metadata().is_ok_and(|m| m.uid() == uid);
    let mas_receipt = path.join("Contents/_MASReceipt").exists();
    parent_ok && owner_ok && !mas_receipt
}

/// Installing this needs sudo: Homebrew on Apple Silicon, or replacing an existing root-owned `.app`.
pub fn needs_admin(t: &Tool) -> bool {
    if matches!(t.install, Install::Homebrew { .. }) && !cfg!(target_arch = "x86_64") {
        return true;
    }
    if let Some(app_name) = &t.app {
        let dest = Path::new("/Applications").join(app_name);
        if dest.exists() && !can_modify_path_without_sudo(&dest) {
            return true;
        }
        if !dir_writable(Path::new("/Applications")) {
            return true;
        }
    }
    false
}

pub fn uninstall_needs_admin(t: &Tool) -> bool {
    if matches!(t.install, Install::Homebrew { .. }) {
        return true;
    }
    if installed_apps(t).iter().any(|p| !can_modify_path_without_sudo(p)) {
        return true;
    }
    if let (Install::Script { .. }, Some(cli)) = (&t.install, &t.cli) {
        if bin_dirs().into_iter().map(|d| d.join(cli)).filter(|p| p.symlink_metadata().is_ok()).any(|p| !can_modify_path_without_sudo(&p)) {
            return true;
        }
    }
    false
}

pub fn is_app_running(app: &Path) -> bool {
    let inside = app.join("Contents/MacOS/").display().to_string();
    sys::run("/usr/bin/pgrep", &["-f", &inside], 10).is_some_and(|o| o.ok)
}

pub fn uninstall_info(pack_tools: &[Tool], tool: &Tool) -> UninstallInfo {
    let current = check(tool);
    if current.state == State::Missing {
        return UninstallInfo {
            id: tool.id.clone(),
            name: tool.name.clone(),
            detail: String::new(),
            already_missing: true,
            running: false,
            needs_admin: false,
            dependents: Vec::new(),
            extra_warning: None,
            external_error: None,
        };
    }
    let dependents: Vec<String> = pack_tools.iter()
        .filter(|other| other.id != tool.id && other.requires.contains(&tool.id) && check(other).state != State::Missing)
        .map(|other| other.name.clone())
        .collect();
    let apps = installed_apps(tool);
    let running = apps.iter().any(|a| is_app_running(a));
    let needs_admin = uninstall_needs_admin(tool);
    let external_error = match &tool.install {
        Install::Brew { formulae } => {
            if find_in(&bin_dirs(), "brew").is_none() || !formulae.iter().any(|f| brew_has_formula(f)) {
                Some(tr!("{0} was not installed by Homebrew ({1}); uninstall it with its own uninstaller", tool.name, current.detail))
            } else {
                None
            }
        }
        _ => None,
    };
    let extra_warning = if matches!(tool.install, Install::Homebrew { .. }) {
        let count = brew_managed_package_count();
        (count > 0).then(|| tr!("Homebrew currently manages {0} packages on this Mac. Uninstalling Homebrew removes all of them.", count))
    } else {
        None
    };
    UninstallInfo {
        id: tool.id.clone(),
        name: tool.name.clone(),
        detail: current.detail,
        already_missing: false,
        running,
        needs_admin,
        dependents,
        extra_warning,
        external_error,
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c))
}

/// The command a user types to run this tool, if it has one.
pub fn command_of(t: &Tool) -> Option<String> {
    t.cli.clone().or_else(|| Path::new(t.app_cli.as_ref()?).file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// Links a command that lives inside an app and registers its folder for Terminal.
/// `None` = the tool has no command; `Some(false)` = a new Terminal window still cannot run it.
pub fn register_command(t: &Tool) -> Option<bool> {
    let name = command_of(t)?;
    if let Some(inside) = &t.app_cli {
        if let Some(app) = installed_app(t) {
            link_cli(&app.join(inside), &home().join(".local/bin"));
        }
    }
    if shellpath::reachable(&home(), &[&name]).contains(&name) {
        return Some(true);
    }
    let Some(dir) = find_in(&bin_dirs(), &name).and_then(|p| p.parent().map(PathBuf::from)) else { return Some(false) };
    Some(shellpath::ensure(&home(), &name, &dir).unwrap_or(false))
}

/// Ensures both Homebrew `shellenv` (when applicable) and the tool's CLI are reachable in a new login shell.
pub fn register_tool_path(t: &Tool) -> Option<bool> {
    if let (Install::Homebrew { .. }, Some(prefix)) = (&t.install, brew_prefix()) {
        let _ = shellpath::ensure_brew_shellenv(&home(), &prefix);
    }
    register_command(t)
}

/// Checks the whole pack in parallel because `codesign` on large bundles takes several seconds.
pub fn check_all(tools: &[Tool]) -> Vec<Check> {
    let mut checks: Vec<Check> = std::thread::scope(|s| {
        let jobs: Vec<_> = tools.iter().map(|t| s.spawn(move || check(t))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(Check { state: State::Broken, version: String::new(), detail: i18n::t("the check itself failed"), on_path: true, left: 0 })).collect()
    });
    // One shell start answers for every command.
    let names: Vec<String> = tools.iter().zip(&checks).filter(|(_, c)| c.state == State::Installed).filter_map(|(t, _)| command_of(t)).collect();
    let found = shellpath::reachable(&home(), &names.iter().map(String::as_str).collect::<Vec<_>>());
    for (t, c) in tools.iter().zip(&mut checks) {
        if let Some(name) = command_of(t).filter(|_| c.state == State::Installed) {
            c.on_path = found.contains(&name);
        }
    }
    checks
}

/// "yes" / "no" / "unknown": App Store sign-in read from the local Accounts SQLite database (read-only).
pub fn app_store_signed_in() -> &'static str {
    let db = home().join("Library/Accounts/Accounts4.sqlite");
    let sql = "select count(*) from ZACCOUNT a join ZACCOUNTTYPE t on a.ZACCOUNTTYPE=t.Z_PK \
               where t.ZIDENTIFIER='com.apple.account.iTunesStore' and a.ZACTIVE=1 and a.ZAUTHENTICATED=1";
    match sys::stdout("/usr/bin/sqlite3", &["-readonly", &db.display().to_string(), sql], 10).and_then(|s| s.trim().parse::<u32>().ok()) {
        Some(0) => "no",
        Some(_) => "yes",
        None => "unknown",
    }
}

pub fn open_app_store(id: &str) -> bool {
    id.chars().all(|c| c.is_ascii_digit()) && sys::run("/usr/bin/open", &[&format!("macappstore://apps.apple.com/app/id{id}")], 10).is_some_and(|o| o.ok)
}

/// Rejects an `.app` before placing it if it requires a newer macOS or lacks Intel support on x86_64.
fn fits_this_mac(app: &Path, os_major: u32) -> Result<(), String> {
    let info = plist::Value::from_file(app.join("Contents/Info.plist")).ok().and_then(|v| v.into_dictionary());
    let get = |k: &str| info.as_ref().and_then(|d| d.get(k)).and_then(|v| v.as_string()).unwrap_or_default().to_string();
    if let Some(min) = get("LSMinimumSystemVersion").split('.').next().and_then(|v| v.parse::<u32>().ok()) {
        if os_major > 0 && min > os_major {
            return Err(tr!("the app needs macOS {0} or later, this Mac runs macOS {1}", min, os_major));
        }
    }
    if cfg!(target_arch = "x86_64") {
        let exe = executable(app, &get("CFBundleExecutable")).display().to_string();
        let archs = sys::stdout("/usr/bin/lipo", &["-archs", &exe], 30).unwrap_or_default();
        if !archs.is_empty() && !archs.contains("x86_64") {
            return Err(i18n::t("this app is Apple Silicon only and does not run on Intel Macs"));
        }
    }
    Ok(())
}

fn symlink_points_to_stale_copy(link: &Path, target: &Path) -> bool {
    let Ok(existing) = fs::read_link(link) else { return false };
    if existing == target || !link.exists() {
        return existing != target;
    }
    let existing_str = existing.to_string_lossy();
    if existing_str.contains("/.Trash/") {
        return true;
    }
    // Also refresh a symlink that pointed inside another copy of the same `.app` bundle name.
    let bundle_name = target.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).and_then(|p| p.file_name());
    bundle_name.is_some_and(|b| existing.ancestors().any(|p| p.file_name() == Some(b)))
}

/// CLI symlink in `~/.local/bin`: preserves user binaries, refreshes broken or `.Trash`/stale bundle symlinks.
fn link_cli(target: &Path, dir: &Path) {
    let Some(name) = target.file_name() else { return };
    let link = dir.join(name);
    if link.is_symlink() && symlink_points_to_stale_copy(&link, target) {
        let _ = fs::remove_file(&link);
    }
    if target.is_file() && link.symlink_metadata().is_err() && fs::create_dir_all(dir).is_ok() {
        let _ = std::os::unix::fs::symlink(target, link);
    }
}

/// Removes symlinks in `dir` that point inside `target_prefix`, plus chained symlinks pointing to them.
fn unlink_clis_pointing_into(dir: &Path, target_prefix: &Path) {
    let mut removed_links = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if let Ok(dest) = fs::read_link(&path) {
            let resolved = if dest.is_relative() { dir.join(&dest) } else { dest };
            if resolved.starts_with(target_prefix) {
                let _ = fs::remove_file(&path);
                removed_links.push(path);
            }
        }
    }
    if !removed_links.is_empty() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if let Ok(dest) = fs::read_link(&path) {
                let resolved = if dest.is_relative() { dir.join(&dest) } else { dest };
                if removed_links.iter().any(|r| r == &resolved) || !path.exists() {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

fn strip_xml_blocks(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some((before, after_open)) = rest.split_once(&open) {
        out.push_str(before);
        match after_open.split_once(&close) {
            Some((_, tail)) => rest = tail,
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// First `<enclosure url="...">` outside `<sparkle:deltas>`, bounded strictly within that `<enclosure>` tag.
fn appcast_url(xml: &str) -> Option<String> {
    let clean = strip_xml_blocks(xml, "sparkle:deltas");
    let mut rest = clean.as_str();
    while let Some((_, after)) = rest.split_once("<enclosure") {
        let (attrs, tail) = after.split_once('>')?;
        for quote in ['"', '\''] {
            let pat = format!("url={quote}");
            if let Some((_, val_rest)) = attrs.split_once(&pat) {
                if let Some((raw, _)) = val_rest.split_once(quote) {
                    let url = raw.replace("&amp;", "&");
                    if !url.is_empty() {
                        return Some(url);
                    }
                }
            }
        }
        rest = tail;
    }
    None
}

/// Download URL and optional sha256 (`None` when the catalog specifies `no_check`).
fn cask_source(json: &serde_json::Value, intel: bool, os_major: u32) -> Result<(String, Option<String>), String> {
    if let Some(min) = json["depends_on"]["macos"][">="][0].as_str().and_then(|v| v.split('.').next()?.parse::<u32>().ok()) {
        if os_major < min {
            return Err(tr!("needs macOS {0} or later", min));
        }
    }
    let variations = &json["variations"];
    let name = |os: u32| match os { 12 => "monterey", 13 => "ventura", 14 => "sonoma", 15 => "sequoia", 26 => "tahoe", 27 => "golden_gate", _ => "" };
    let key = |os: u32| if intel { name(os).to_string() } else { format!("arm64_{}", name(os)) };
    let usable = |os: u32| Some(&variations[key(os)]).filter(|v| v["url"].is_string());
    let variant = usable(os_major).or_else(|| if intel { [27, 26, 15, 14, 13, 12].into_iter().find_map(usable) } else { None });
    let src = variant.unwrap_or(json);
    let url = src["url"].as_str().ok_or_else(|| i18n::t("the catalog has no download address"))?.to_string();
    Ok((url, src["sha256"].as_str().filter(|s| *s != "no_check").map(String::from)))
}

/// Locates `<app>` at the archive/DMG root or one non-symlink folder deep.
fn find_bundle_in_archive(root: &Path, app: &str) -> Result<PathBuf, ExecErr> {
    let direct = root.join(app);
    if direct.symlink_metadata().is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        return Ok(direct);
    }
    let mut saw_pkg = false;
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let p = entry.path();
        let Ok(meta) = p.symlink_metadata() else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        if p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "pkg" | "mpkg")) {
            saw_pkg = true;
        }
        if meta.is_dir() {
            let nested = p.join(app);
            if nested.symlink_metadata().is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
                return Ok(nested);
            }
            if fs::read_dir(&p).into_iter().flatten().flatten().any(|c| {
                c.path().extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "pkg" | "mpkg"))
            }) {
                saw_pkg = true;
            }
        }
    }
    if saw_pkg {
        Err(ExecErr::Failed(tr!("the download contains a package installer instead of {0}", app)))
    } else {
        Err(ExecErr::Failed(tr!("the download does not contain {0}", app)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArchiveKind {
    Zip,
    Dmg,
}

fn inspect_archive_header(file: &Path) -> Result<ArchiveKind, ExecErr> {
    let meta = fs::metadata(file).map_err(|e| ExecErr::Failed(e.to_string()))?;
    if meta.len() == 0 {
        return Err(ExecErr::Failed(i18n::t("the downloaded file is empty")));
    }
    let mut head = [0u8; 64];
    let n = fs::File::open(file).and_then(|mut f| f.read(&mut head)).map_err(|e| ExecErr::Failed(e.to_string()))?;
    let slice = &head[..n];
    if slice.starts_with(b"PK\x03\x04") || slice.starts_with(b"PK\x05\x06") {
        return Ok(ArchiveKind::Zip);
    }
    if slice.starts_with(b"xar!") {
        return Err(ExecErr::Failed(i18n::t("this download is a .pkg installer and cannot be copied cleanly")));
    }
    let ascii = String::from_utf8_lossy(slice).trim_start().to_ascii_lowercase();
    if ascii.starts_with("<!doctype html") || ascii.starts_with("<html") {
        return Err(ExecErr::Failed(i18n::t("the server returned a web page instead of an installer file")));
    }
    Ok(ArchiveKind::Dmg)
}

fn is_auth_failure(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("need sudo access")
        || lower.contains("sorry, try again")
        || lower.contains("incorrect password attempt")
        || lower.contains("sudo: no password was provided")
}

fn classify_exec_failure(what: &str, status: std::process::ExitStatus, full: &str, tail: &str) -> ExecErr {
    if is_auth_failure(full) {
        return ExecErr::AuthFailed(i18n::t("An administrator account and the right password are needed"));
    }
    let lower = full.to_ascii_lowercase();
    if lower.contains("no space left on device") {
        return ExecErr::Failed(tr!("{0} failed: not enough free disk space", what));
    }
    if lower.contains("has already locked") {
        return ExecErr::Failed(tr!("{0} failed: another Homebrew process is running; wait for it to finish and retry", what));
    }
    let code = status.code().unwrap_or(-1);
    if matches!(code, 6 | 7 | 16 | 18 | 28 | 35 | 56 | 60 | 92)
        || lower.contains("could not resolve host")
        || lower.contains("failed to connect")
        || lower.contains("operation timed out")
        || lower.contains("connection reset by peer")
        || lower.contains("http/2 stream")
    {
        return ExecErr::Failed(tr!("{0} failed: network error ({1})", what, tail));
    }
    if lower.contains("permission denied") || lower.contains("operation not permitted") {
        return ExecErr::Failed(tr!("{0} failed: permission denied ({1})", what, tail));
    }
    ExecErr::Failed(tr!("{0} failed ({1}): {2}", what, status, tail))
}

fn cleanup_unused_managed_paths(pack_tools: &[Tool]) {
    let h = home();
    let local_bin = h.join(".local/bin");
    let any_local = pack_tools.iter().filter_map(command_of).any(|cmd| local_bin.join(cmd).symlink_metadata().is_ok());
    if !any_local {
        let _ = shellpath::remove_dir(&h, &local_bin);
    }
    if !Path::new("/opt/homebrew/bin/brew").exists() {
        let _ = shellpath::remove_dir(&h, Path::new("/opt/homebrew/bin"));
    }
}

fn move_to_trash_or_delete(path: &Path, label: &str, trash_dir: &Path) -> Result<(), std::io::Error> {
    let seq = NEXT_SEQ.fetch_add(1, Relaxed);
    if fs::DirBuilder::new().recursive(true).mode(0o700).create(trash_dir).is_ok() {
        let dest = trash_dir.join(format!("{}-{seq}-{label}", std::process::id()));
        if fs::rename(path, &dest).is_ok() {
            return Ok(());
        }
    }
    if path.symlink_metadata()?.is_dir() && !path.is_symlink() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

impl Installer {
    pub fn with_log(path: PathBuf) -> Self {
        Self { log: Some(path), ..Default::default() }
    }

    pub fn with_log_headless(path: PathBuf) -> Self {
        Self { headless: true, log: Some(path), ..Default::default() }
    }

    pub fn headless() -> Self {
        Self { headless: true, ..Default::default() }
    }

    fn scrub(&self, text: &str) -> String {
        match self.secret.lock().ok().and_then(|g| g.clone()) {
            Some(s) => s.redact(text),
            None => text.to_string(),
        }
    }

    fn set(&self, id: &str, phase: &'static str, message: impl Into<String>) {
        let message = self.scrub(&message.into());
        if !matches!(phase, "queued" | "running") {
            self.note(&format!("{id}: {phase}: {message}"));
        }
        self.steps.lock().unwrap().insert(id.into(), Step { phase, message });
    }

    fn note(&self, text: &str) {
        let Some(path) = &self.log else { return };
        let clean = self.scrub(text);
        let _ = path.parent().map(fs::create_dir_all);
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = std::io::Write::write_all(&mut f, format!("[{}] {}\n", sys::now(), i18n::render(&clean, "en")).as_bytes());
        }
    }

    /// Runs a bounded helper command in its own process group, polling `self.cancel` every 40ms.
    fn run_cancellable(&self, mut cmd: Command, secs: u64) -> Result<Output, ExecErr> {
        if self.cancel.load(Relaxed) {
            return Err(ExecErr::Cancelled);
        }
        let mut child = cmd
            .env("PATH", path_env())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| ExecErr::Failed(e.to_string()))?;
        let pgid = child.id() as i32;
        let _guard = PgidGuard::new(pgid);
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut r) = pipe {
                    let _ = r.read_to_end(&mut buf);
                }
                buf
            })
        };
        let out_reader = drain(child.stdout.take().map(|p| Box::new(p) as _));
        let err_reader = drain(child.stderr.take().map(|p| Box::new(p) as _));
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ok(Output {
                        status,
                        stdout: out_reader.join().unwrap_or_default(),
                        stderr: err_reader.join().unwrap_or_default(),
                    });
                }
                Ok(None) if Instant::now() < end && !self.cancel.load(Relaxed) => {
                    std::thread::sleep(Duration::from_millis(40));
                }
                _ => {
                    let cancelled = self.cancel.load(Relaxed);
                    terminate_pgid(pgid);
                    let _ = child.wait();
                    return Err(if cancelled {
                        ExecErr::Cancelled
                    } else {
                        ExecErr::Failed(i18n::t("timed out"))
                    });
                }
            }
        }
    }

    fn ran_ok_cancellable(&self, prog: &str, args: &[&str], target: &Path, secs: u64) -> Result<bool, ExecErr> {
        let mut c = Command::new(prog);
        c.args(args).arg(target);
        Ok(self.run_cancellable(c, secs)?.status.success())
    }

    /// Runs a command with live tail progress; Stop or timeout cleanly terminates the entire process group.
    fn exec(&self, id: &str, what: &str, mut cmd: Command, work: &Path, secs: u64, watch: Option<&Path>) -> Result<(), ExecErr> {
        if self.cancel.load(Relaxed) {
            return Err(ExecErr::Cancelled);
        }
        let log = work.join("log.txt");
        let out = fs::File::create(&log).map_err(|e| ExecErr::Failed(e.to_string()))?;
        let err = out.try_clone().map_err(|e| ExecErr::Failed(e.to_string()))?;
        let mut child = cmd
            .env("PATH", path_env())
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .process_group(0)
            .spawn()
            .map_err(|e| ExecErr::Failed(format!("{what}: {e}")))?;
        let pgid = child.id() as i32;
        let _guard = PgidGuard::new(pgid);
        let tail = || {
            let text = self.scrub(&fs::read(&log).map(|b| String::from_utf8_lossy(&b).replace('\r', "\n")).unwrap_or_default());
            let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            lines.drain(..lines.len().saturating_sub(4));
            lines.join(" | ")
        };
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => {
                    let full = self.scrub(&String::from_utf8_lossy(&fs::read(&log).unwrap_or_default()).replace('\r', "\n"));
                    let lines: Vec<&str> = full.lines().collect();
                    self.note(&format!("{id}: output of \"{what}\":\n{}", lines[lines.len().saturating_sub(100)..].join("\n")));
                    return Err(classify_exec_failure(what, s, &full, &tail()));
                }
                Ok(None) if Instant::now() < end && !self.cancel.load(Relaxed) => {}
                _ => {
                    let cancelled = self.cancel.load(Relaxed);
                    terminate_pgid(pgid);
                    let _ = child.wait();
                    return Err(if cancelled {
                        ExecErr::Cancelled
                    } else {
                        ExecErr::Failed(format!("{what}: {}", i18n::t("timed out")))
                    });
                }
            }
            let progress = match watch.and_then(|f| f.metadata().ok()) {
                Some(m) => format!("{:.1} MB", m.len() as f64 / 1e6),
                None => tail(),
            };
            self.set(id, "running", format!("{what}… {progress}"));
            std::thread::sleep(Duration::from_millis(120));
        }
    }

    fn sudo_exec(&self, id: &str, what: &str, prog: &str, args: &[&Path], work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        let secret = admin.ok_or_else(|| ExecErr::AuthFailed(i18n::t("An administrator account and the right password are needed")))?;
        let askpass = Askpass::start(secret.clone()).map_err(|e| ExecErr::Failed(e.to_string()))?;
        let mut c = Command::new("/usr/bin/sudo");
        c.arg("-A").arg(prog).arg("--").args(args).env("SUDO_ASKPASS", askpass.program());
        self.exec(id, what, c, work, 300, None)
    }

    fn download(&self, id: &str, url: &str, to: &Path, work: &Path) -> Result<(), ExecErr> {
        if !url.starts_with("https://") {
            return Err(ExecErr::Failed(tr!("the download address is not HTTPS: {0}", url)));
        }
        let run_curl = |http11: bool| -> Result<(), ExecErr> {
            let _ = fs::remove_file(to);
            let mut c = Command::new("/usr/bin/curl");
            if http11 {
                c.arg("--http1.1");
            }
            c.args([
                "-fsSL", "--proto", "=https", "--proto-redir", "=https",
                "--retry", "2", "--retry-connrefused",
                "--connect-timeout", "20",
                "--speed-limit", "1024", "--speed-time", "30",
                "-o",
            ]).arg(to).arg(url);
            self.exec(id, &i18n::t("Downloading"), c, work, 3600, Some(to))
        };
        if let Err(first_err) = run_curl(false) {
            let _ = fs::remove_file(to);
            if matches!(first_err, ExecErr::Cancelled) || self.cancel.load(Relaxed) {
                return Err(ExecErr::Cancelled);
            }
            // Some CDNs (e.g. Lark) drop large HTTP/2 streams mid-transfer (`curl: (92)` / `(16)` / `(18)` / `(56)`).
            let raw_log = fs::read_to_string(work.join("log.txt")).unwrap_or_default().to_ascii_lowercase();
            let http2_or_partial = raw_log.contains("http/2")
                || raw_log.contains("curl: (92)")
                || raw_log.contains("curl: (16)")
                || raw_log.contains("curl: (18)")
                || raw_log.contains("curl: (56)");
            if !http2_or_partial {
                return Err(first_err);
            }
            self.note(&format!("{id}: retrying download over HTTPS/1.1 after stream interruption"));
            if let Err(second_err) = run_curl(true) {
                let _ = fs::remove_file(to);
                return Err(second_err);
            }
        }
        if fs::metadata(to).map(|m| m.len()).unwrap_or(0) == 0 {
            let _ = fs::remove_file(to);
            return Err(ExecErr::Failed(i18n::t("the downloaded file is empty")));
        }
        Ok(())
    }

    /// Downloads DMG/ZIP, verifies checksum and Apple signature, and atomically places into `/Applications`.
    fn install_app(&self, t: &Tool, url: &str, sha: Option<&str>, os_major: u32, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        let app = t.app.as_deref().ok_or_else(|| ExecErr::Failed(i18n::t("the pack definition has no app name")))?;
        let file = work.join("download");
        self.download(&t.id, url, &file, work)?;
        if let Some(want) = sha {
            let mut shasum = Command::new("/usr/bin/shasum");
            shasum.args(["-a", "256"]).arg(&file);
            let out = self.run_cancellable(shasum, 600)?;
            let got = String::from_utf8_lossy(&out.stdout);
            if !out.status.success() || got.split_whitespace().next() != Some(want) {
                let _ = fs::remove_file(&file);
                return Err(ExecErr::Failed(i18n::t("the downloaded file's sha256 does not match")));
            }
        }
        let kind = inspect_archive_header(&file)?;
        let mount = work.join("mnt");
        let out = work.join("out");
        // Register DMG guard BEFORE `hdiutil attach` so cancellation mid-mount still unmounts on Drop.
        let (_dmg_guard, root) = match kind {
            ArchiveKind::Zip => {
                let mut c = Command::new("/usr/bin/ditto");
                c.args(["-x", "-k"]).arg(&file).arg(&out);
                self.exec(&t.id, &i18n::t("Unzipping"), c, work, 900, None)?;
                (None, out)
            }
            ArchiveKind::Dmg => {
                let guard = DmgGuard::new(mount.clone());
                let mut c = Command::new("/bin/sh");
                c.args(["-c", "/usr/bin/yes | PAGER=/bin/cat /usr/bin/hdiutil attach -nobrowse -readonly -mountpoint \"$1\" \"$0\""]).arg(&file).arg(&mount);
                self.exec(&t.id, &i18n::t("Opening the DMG"), c, work, 900, None)?;
                (Some(guard), mount)
            }
        };
        let bundle = find_bundle_in_archive(&root, app)?;
        self.place_into(t, &bundle, app, os_major, work, Path::new("/Applications"), &home().join(".Trash"), admin)
    }

    /// Stages `<app>` in `dest_dir`, verifies signature/Gatekeeper/arch/OS, backs up any existing
    /// copy on the same filesystem, swaps atomically, verifies post-swap health (including `app_cli`),
    /// and rolls back the prior copy if any step fails.
    #[allow(clippy::too_many_arguments)]
    fn place_into(
        &self,
        t: &Tool,
        source: &Path,
        app: &str,
        os_major: u32,
        work: &Path,
        dest_dir: &Path,
        trash_dir: &Path,
        admin: Option<&Arc<Secret>>,
    ) -> Result<(), ExecErr> {
        if !source.is_dir() {
            return Err(ExecErr::Failed(tr!("the download does not contain {0}", app)));
        }
        let seq = NEXT_SEQ.fetch_add(1, Relaxed);
        let staging = dest_dir.join(format!(".checktoli-{}-{seq}", std::process::id()));
        let _staging_guard = TempDirGuard::new(staging.clone());
        let staged_dir = staging.join("staged");
        let backup_dir = staging.join("backup");
        if fs::create_dir_all(&staged_dir).and_then(|()| fs::create_dir_all(&backup_dir)).is_err() {
            self.sudo_exec(&t.id, &i18n::t("Copying to Applications"), "/bin/mkdir", &[&staged_dir, &backup_dir], work, admin)
                .map_err(|e| match e {
                    ExecErr::AuthFailed(_) => ExecErr::AuthFailed(tr!("cannot write to /Applications: {0}", i18n::t("An administrator account and the right password are needed"))),
                    other => other,
                })?;
        }
        let staged = staged_dir.join(app);
        let copy_res = if dir_writable(&staged_dir) {
            let mut c = Command::new("/usr/bin/ditto");
            c.arg(source).arg(&staged);
            self.exec(&t.id, &i18n::t("Copying to Applications"), c, work, 900, None)
        } else {
            self.sudo_exec(&t.id, &i18n::t("Copying to Applications"), "/usr/bin/ditto", &[source, &staged], work, admin)
        };
        copy_res?;

        self.set(&t.id, "running", i18n::t("Checking the signature…"));
        fits_this_mac(&staged, os_major).map_err(ExecErr::Failed)?;
        if !self.ran_ok_cancellable("/usr/bin/codesign", &["--verify", "--deep"], &staged, 300)? {
            return Err(ExecErr::Failed(i18n::t("the app's signature is not valid")));
        }
        // Every production tool with an `.app` pins `team`; unit tests with ad-hoc bundles set `team: None`.
        if t.team.is_some() && !self.ran_ok_cancellable("/usr/sbin/spctl", &["--assess", "--type", "execute"], &staged, 300)? {
            return Err(ExecErr::Failed(i18n::t("Gatekeeper rejected this app (not notarized by Apple)")));
        }
        let got = team_of(&staged).unwrap_or_default();
        if t.team.as_deref().is_some_and(|w| w != got) {
            return Err(ExecErr::Failed(tr!("signature is not from the expected publisher ({0})", got)));
        }
        if self.cancel.load(Relaxed) {
            return Err(ExecErr::Cancelled);
        }

        let dest = dest_dir.join(app);
        let backup = backup_dir.join(app);
        let had_existing = dest.exists();
        let move_path = |from: &Path, to: &Path| -> Result<(), ExecErr> {
            match fs::rename(from, to) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && admin.is_some() => {
                    self.sudo_exec(&t.id, &i18n::t("Copying to Applications"), "/bin/mv", &[from, to], work, admin)
                }
                Err(e) => Err(ExecErr::Failed(tr!("cannot write to /Applications: {0}", e))),
            }
        };
        let remove_path = |target: &Path| {
            if fs::remove_dir_all(target).is_err() && admin.is_some() {
                let _ = self.sudo_exec(&t.id, &i18n::t("Copying to Applications"), "/bin/rm", &[Path::new("-rf"), target], work, admin);
            }
        };

        if had_existing {
            move_path(&dest, &backup)?;
        }
        if let Err(e) = move_path(&staged, &dest) {
            if had_existing && backup.exists() {
                let _ = move_path(&backup, &dest);
            }
            return Err(e);
        }

        let placed_check = check_bundle_for_tool(t, &dest);
        if placed_check.state != State::Installed {
            remove_path(&dest);
            if had_existing && backup.exists() {
                let _ = move_path(&backup, &dest);
            }
            return Err(ExecErr::Failed(tr!("The installer finished but the check still fails. {0}", placed_check.detail)));
        }

        if had_existing && backup.exists() && move_to_trash_or_delete(&backup, app, trash_dir).is_err() {
            remove_path(&backup);
        }
        remove_path(&staging);
        Ok(())
    }

    fn install_one(&self, t: &Tool, os_major: u32, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        let intel = cfg!(target_arch = "x86_64");
        match &t.install {
            Install::Cask { token } => {
                if !token.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c)) {
                    return Err(ExecErr::Failed(i18n::t("invalid cask name")));
                }
                let file = work.join("cask.json");
                self.download(&t.id, &format!("https://formulae.brew.sh/api/cask/{token}.json"), &file, work)?;
                let json = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok())
                    .ok_or_else(|| ExecErr::Failed(i18n::t("could not read the download catalog")))?;
                let (url, sha) = cask_source(&json, intel, os_major).map_err(ExecErr::Failed)?;
                self.install_app(t, &url, sha.as_deref(), os_major, work, admin)?;
            }
            Install::Url { url, url_intel } => {
                self.install_app(t, url_intel.as_ref().filter(|_| intel).unwrap_or(url), None, os_major, work, admin)?;
            }
            Install::Sparkle { feed } => {
                let file = work.join("appcast.xml");
                self.download(&t.id, feed, &file, work)?;
                let url = appcast_url(&fs::read_to_string(&file).unwrap_or_default())
                    .ok_or_else(|| ExecErr::Failed(i18n::t("the update feed has no download")))?;
                self.install_app(t, &url, None, os_major, work, admin)?;
            }
            Install::Script { url, args } => {
                let file = work.join("install.sh");
                self.download(&t.id, url, &file, work)?;
                let mut c = Command::new("/bin/bash");
                c.arg(&file).args(args).current_dir(work);
                self.exec(&t.id, &i18n::t("Installing"), c, work, 1800, None)?;
            }
            Install::AppStore { .. } => {}
            Install::Homebrew { url } => self.install_homebrew(t, url, work, admin)?,
            Install::Brew { formulae } => self.install_brew(t, formulae, work)?,
            Install::Npm { package } => {
                if !safe_name(package) {
                    return Err(ExecErr::Failed(i18n::t("invalid npm package name")));
                }
                let npm = find_in(&bin_dirs(), "npm").ok_or_else(|| ExecErr::Failed(tr!("install {0} first", "Node.js")))?;
                let mut c = Command::new(npm);
                c.args(["install", "-g", package]).current_dir(work);
                self.exec(&t.id, &i18n::t("Installing with npm"), c, work, 1800, None)?;
            }
        }
        Ok(())
    }

    fn install_homebrew(&self, t: &Tool, url: &str, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        if cfg!(target_arch = "x86_64") {
            return Err(ExecErr::Failed(i18n::t("Homebrew no longer supports new installs on Intel Macs")));
        }
        let file = work.join("install.sh");
        self.download(&t.id, url, &file, work)?;
        let secret = admin.ok_or_else(|| ExecErr::AuthFailed(i18n::t("Skipped: it needs an administrator password")))?;
        let askpass = Askpass::start(secret.clone()).map_err(|e| ExecErr::Failed(e.to_string()))?;
        let mut c = Command::new("/bin/bash");
        c.arg(&file).current_dir(work).env("NONINTERACTIVE", "1").env("SUDO_ASKPASS", askpass.program());
        self.exec(&t.id, &i18n::t("Installing Homebrew"), c, work, 7200, None)
    }

    fn install_brew(&self, t: &Tool, formulae: &[String], work: &Path) -> Result<(), ExecErr> {
        if !formulae.iter().all(|f| safe_name(f)) {
            return Err(ExecErr::Failed(i18n::t("invalid formula name")));
        }
        let dirs = bin_dirs();
        let brew = find_in(&dirs, "brew").ok_or_else(|| ExecErr::Failed(tr!("install {0} first", "Homebrew")))?;
        let formula_works = |f: &str| -> bool {
            let Some(bin) = find_in(&dirs, f) else { return false };
            let probe_arg = t.probes.iter().find_map(|p| {
                let mut w = p.split_whitespace();
                (w.next() == Some(f)).then(|| w.collect::<Vec<_>>())
            });
            let args: Vec<&str> = match &probe_arg {
                Some(v) if !v.is_empty() => v.clone(),
                _ => vec!["--version"],
            };
            sys::run_with(&bin.display().to_string(), &args, 30, Some(&path_env())).is_some_and(|o| o.ok)
        };
        let mut missing = Vec::new();
        let mut broken = Vec::new();
        for f in formulae {
            if find_in(&dirs, f).is_none() {
                missing.push(f);
            } else if !formula_works(f) {
                broken.push(f);
            }
        }
        if !missing.is_empty() {
            let mut c = Command::new(&brew);
            c.arg("install").args(&missing).current_dir(work).env("HOMEBREW_NO_ASK", "1").env("HOMEBREW_NO_ENV_HINTS", "1");
            self.exec(&t.id, &i18n::t("Installing with Homebrew"), c, work, 3600, None)?;
        }
        if !broken.is_empty() || (missing.is_empty() && broken.is_empty()) {
            let targets: Vec<&String> = if broken.is_empty() { formulae.iter().collect() } else { broken };
            let mut c = Command::new(&brew);
            c.arg("reinstall").args(targets).current_dir(work).env("HOMEBREW_NO_ASK", "1").env("HOMEBREW_NO_ENV_HINTS", "1");
            self.exec(&t.id, &i18n::t("Installing with Homebrew"), c, work, 3600, None)?;
        }
        if formulae.iter().any(|f| f == "docker-compose") {
            let prefix = brew_prefix().ok_or_else(|| ExecErr::Failed(i18n::t("Homebrew not found")))?;
            add_plugin_dir(&home().join(".docker/config.json"), &prefix.join("lib/docker/cli-plugins").display().to_string())
                .map_err(ExecErr::Failed)?;
        }
        Ok(())
    }

    /// Ensures Terminal sees a newly or previously installed tool's command.
    fn after_present(&self, t: &Tool) -> Option<bool> {
        if let (Install::Homebrew { .. }, Some(prefix)) = (&t.install, brew_prefix()) {
            if let Err(e) = shellpath::ensure_brew_shellenv(&home(), &prefix) {
                self.note(&format!("{}: could not update shell profile: {e}", t.id));
            }
        }
        register_command(t)
    }

    /// Installs sequentially; one failure does not block independent tools. Returns `true` if `admin` failed auth.
    pub fn run(&self, tools: &[Tool], os_major: u32, admin: Option<Arc<Secret>>, checked: &dyn Fn(&Tool, Check)) -> bool {
        sweep_stale_artifacts();
        *self.secret.lock().unwrap() = admin.clone();
        let _secret_scope = SecretScope(self);
        let mut auth_failed = false;

        for t in tools {
            self.set(&t.id, "queued", i18n::t("Waiting"));
        }
        let mut no_admin: Vec<&str> = Vec::new();
        for t in tools {
            if self.cancel.load(Relaxed) {
                self.set(&t.id, "cancelled", i18n::t("Stopped"));
                continue;
            }
            self.set(&t.id, "running", i18n::t("Checking…"));
            let unreachable = |t: &Tool| tr!("Installed, but a new Terminal window still cannot run {0}", command_of(t).unwrap_or_default());
            let before = check(t);
            if before.state == State::Installed {
                let on_path = self.after_present(t) != Some(false);
                checked(t, Check { on_path, ..before });
                if on_path {
                    self.set(&t.id, "skipped", i18n::t("Already installed, skipped"));
                } else {
                    self.set(&t.id, "failed", unreachable(t));
                }
                continue;
            }
            if (admin.is_none() || auth_failed) && (needs_admin(t) || t.requires.iter().any(|r| no_admin.contains(&r.as_str()))) {
                no_admin.push(&t.id);
                self.set(&t.id, "skipped", i18n::t("Skipped: it needs an administrator password"));
                continue;
            }
            if let Some(need) = tools.iter().find(|x| t.requires.contains(&x.id) && check(x).state != State::Installed) {
                self.set(&t.id, "failed", tr!("Not installed: {0} is needed first", need.name));
                continue;
            }
            if let Install::AppStore { id } = &t.install {
                if self.headless {
                    self.set(
                        &t.id,
                        "limitation",
                        format!(
                            "LIMITATION (GUI required): {} is distributed only via the Mac App Store. Sign in to the App Store in a macOS GUI session and install macappstore://apps.apple.com/app/id{}",
                            t.name, id
                        ),
                    );
                    continue;
                }
                let msg = match app_store_signed_in() {
                    "no" => i18n::t("Sign in to the App Store with an Apple ID, then use the App Store button on this row."),
                    state => {
                        let opened = open_app_store(id);
                        let hint = if state == "unknown" { format!(" {}", i18n::t("If you are not signed in with an Apple ID, sign in to the App Store first.")) } else { String::new() };
                        format!("{}{hint}", i18n::t(if opened { k!("Opened the App Store: choose Get/Buy, then Check again.") } else { k!("Could not open the App Store.") }))
                    }
                };
                self.set(&t.id, "manual", msg);
                continue;
            }
            let seq = NEXT_SEQ.fetch_add(1, Relaxed);
            let work = std::env::temp_dir().join(format!("checktoli-install-{}-{seq}-{}", std::process::id(), t.id));
            cleanup_work_dir(&work);
            let _work_guard = TempDirGuard::new(work.clone());
            let result = fs::create_dir_all(&work)
                .map_err(|e| ExecErr::Failed(e.to_string()))
                .and_then(|()| self.install_one(t, os_major, &work, admin.as_ref()));
            cleanup_work_dir(&work);

            let mut after = check(t);
            if result.is_ok() && after.state == State::Installed {
                after.on_path = self.after_present(t) != Some(false);
            }
            checked(t, after.clone());
            match (result, after.state) {
                (Ok(()), State::Installed) if after.on_path => {
                    let todo = t.note.as_deref().map(|n| format!(". {}", i18n::t(n))).unwrap_or_default();
                    self.set(&t.id, "done", format!("{}{todo}", tr!("Installed {0}", after.version)));
                }
                (Ok(()), State::Installed) => self.set(&t.id, "failed", unreachable(t)),
                (Ok(()), _) => self.set(&t.id, "failed", tr!("The installer finished but the check still fails. {0}", after.detail)),
                (Err(ExecErr::Cancelled), _) => self.set(&t.id, "cancelled", i18n::t("Stopped")),
                (Err(ExecErr::AuthFailed(e)), _) => {
                    auth_failed = true;
                    no_admin.push(&t.id);
                    self.set(&t.id, "failed", e);
                }
                (Err(ExecErr::Failed(e)), _) => self.set(&t.id, "failed", e),
            }
        }
        auth_failed
    }

    fn quit_app_before_uninstall(&self, t: &Tool, app_path: &Path) -> Result<(), ExecErr> {
        if !is_app_running(app_path) {
            return Ok(());
        }
        let info = plist::Value::from_file(app_path.join("Contents/Info.plist")).ok().and_then(|v| v.into_dictionary());
        let bundle_id = info.as_ref().and_then(|d| d.get("CFBundleIdentifier")).and_then(|v| v.as_string()).unwrap_or_default().to_string();
        if bundle_id == "com.braitoli.checktoli" {
            return Err(ExecErr::Failed(i18n::t("Checktoli cannot uninstall itself while running")));
        }
        self.set(&t.id, "running", tr!("Closing {0}…", t.name));
        if t.id == "cua-driver" {
            if let Some(cli) = &t.app_cli {
                let mut stop = Command::new(app_path.join(cli));
                stop.arg("stop");
                let _ = self.run_cancellable(stop, 10);
            }
        }
        let is_agent = info.as_ref().and_then(|d| d.get("LSUIElement"))
            .is_some_and(|v| v.as_boolean() == Some(true) || v.as_string() == Some("1"));
        if !bundle_id.is_empty() && bundle_id.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
            let mut osa = Command::new("/usr/bin/osascript");
            osa.args(["-e", &format!("tell application id \"{bundle_id}\" to quit")]);
            let out = self.run_cancellable(osa, 20)?;
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("(-128)") || stderr.to_ascii_lowercase().contains("user canceled") {
                return Err(ExecErr::Failed(tr!("Could not uninstall {0}: quitting the app was cancelled", t.name)));
            }
        }
        let wait_until = Instant::now() + Duration::from_secs(5);
        while is_app_running(app_path) && Instant::now() < wait_until {
            if self.cancel.load(Relaxed) {
                return Err(ExecErr::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        // Background menu-bar utilities (`LSUIElement`), helper daemons, or headless SSH sessions
        // where AppleEvents cannot reach WindowServer: fall back cleanly to SIGTERM.
        if is_app_running(app_path) && (self.headless || is_agent || bundle_id.is_empty() || t.helper.is_some()) {
            let inside = app_path.join("Contents/MacOS/").display().to_string();
            let mut pkill = Command::new("/usr/bin/pkill");
            pkill.args(["-TERM", "-f", &inside]);
            let _ = self.run_cancellable(pkill, 10)?;
            let term_wait = Instant::now() + Duration::from_secs(4);
            while is_app_running(app_path) && Instant::now() < term_wait {
                if self.cancel.load(Relaxed) {
                    return Err(ExecErr::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        if is_app_running(app_path) {
            return Err(ExecErr::Failed(tr!("{0} is still running. Quit it first, then try again.", t.name)));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn remove_validated_app_bundle(
        &self,
        t: &Tool,
        expected_app: &str,
        app_path: &Path,
        allowed_roots: &[PathBuf],
        trash_dir: &Path,
        work: &Path,
        admin: Option<&Arc<Secret>>,
    ) -> Result<(), ExecErr> {
        let valid_name = !expected_app.is_empty()
            && !expected_app.contains('/')
            && expected_app.ends_with(".app")
            && app_path.file_name().and_then(|n| n.to_str()) == Some(expected_app);
        let valid_parent = app_path.parent().is_some_and(|p| allowed_roots.iter().any(|r| r == p));
        if !valid_name || !valid_parent {
            return Err(ExecErr::Failed(i18n::t("refusing to remove an unexpected application path")));
        }
        if can_modify_path_without_sudo(app_path) && move_to_trash_or_delete(app_path, expected_app, trash_dir).is_ok() {
            return Ok(());
        }
        if admin.is_some() {
            return self.sudo_exec(&t.id, &i18n::t("Uninstalling"), "/bin/rm", &[Path::new("-rf"), app_path], work, admin);
        }
        Err(ExecErr::AuthFailed(tr!("An administrator password is needed to uninstall {0}", t.name)))
    }

    fn remove_cli_file(&self, t: &Tool, path: &Path, trash_dir: &Path, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        let label = path.file_name().unwrap_or_default().to_string_lossy();
        if can_modify_path_without_sudo(path) && move_to_trash_or_delete(path, &label, trash_dir).is_ok() {
            return Ok(());
        }
        if admin.is_some() {
            return self.sudo_exec(&t.id, &i18n::t("Uninstalling"), "/bin/rm", &[Path::new("-rf"), path], work, admin);
        }
        Err(ExecErr::AuthFailed(tr!("An administrator password is needed to uninstall {0}", t.name)))
    }

    fn uninstall_one(&self, pack_tools: &[Tool], t: &Tool, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), ExecErr> {
        let roots = app_dirs();
        let trash = home().join(".Trash");
        let local_bin = home().join(".local/bin");

        if let Some(app_name) = &t.app {
            let existing = installed_apps(t);
            for app_path in &existing {
                self.quit_app_before_uninstall(t, app_path)?;
                unlink_clis_pointing_into(&local_bin, app_path);
            }
            if let Install::Cask { token } = &t.install {
                if safe_name(token) && brew_prefix().is_some_and(|p| p.join("Caskroom").join(token).exists()) {
                    if let Some(brew) = find_in(&bin_dirs(), "brew") {
                        let mut c = Command::new(brew);
                        c.args(["uninstall", "--cask", token]).current_dir(work).env("HOMEBREW_NO_ASK", "1");
                        let _ask = match admin {
                            Some(sec) => {
                                let a = Askpass::start(sec.clone()).map_err(|e| ExecErr::Failed(e.to_string()))?;
                                c.env("SUDO_ASKPASS", a.program());
                                Some(a)
                            }
                            None => None,
                        };
                        let _ = self.exec(&t.id, &i18n::t("Uninstalling"), c, work, 900, None);
                    }
                }
            }
            for app_path in existing {
                if app_path.exists() {
                    self.remove_validated_app_bundle(t, app_name, &app_path, &roots, &trash, work, admin)?;
                }
            }
        }

        match &t.install {
            Install::Script { .. } => {
                if let Some(cli) = &t.cli {
                    for dir in bin_dirs() {
                        let bin = dir.join(cli);
                        if bin.symlink_metadata().is_ok() {
                            unlink_clis_pointing_into(&local_bin, &bin);
                            self.remove_cli_file(t, &bin, &trash, work, admin)?;
                        }
                        if t.id == "uv" {
                            let uvx = dir.join("uvx");
                            if uvx.symlink_metadata().is_ok() {
                                let _ = self.remove_cli_file(t, &uvx, &trash, work, admin);
                            }
                        }
                    }
                    if t.id == "claude" {
                        let share = home().join(".local/share/claude");
                        if share.exists() {
                            let _ = move_to_trash_or_delete(&share, "claude-runtime", &trash);
                        }
                    }
                }
            }
            Install::Brew { formulae } => {
                if !formulae.iter().all(|f| safe_name(f)) {
                    return Err(ExecErr::Failed(i18n::t("invalid formula name")));
                }
                let brew = find_in(&bin_dirs(), "brew").ok_or_else(|| {
                    ExecErr::Failed(tr!("{0} was not installed by Homebrew ({1}); uninstall it with its own uninstaller", t.name, check(t).detail))
                })?;
                let managed: Vec<&String> = formulae.iter().filter(|f| brew_has_formula(f)).collect();
                if managed.is_empty() {
                    return Err(ExecErr::Failed(tr!("{0} was not installed by Homebrew ({1}); uninstall it with its own uninstaller", t.name, check(t).detail)));
                }
                if t.id == "docker" {
                    if let Some(colima) = find_in(&bin_dirs(), "colima") {
                        let mut stop = Command::new(colima);
                        stop.arg("stop").current_dir(work);
                        if let Err(ExecErr::Cancelled) = self.exec(&t.id, &i18n::t("Stopping virtual machine"), stop, work, 60, None) {
                            return Err(ExecErr::Cancelled);
                        }
                    }
                }
                let prefix_before = brew_prefix();
                let mut c = Command::new(brew);
                c.arg("uninstall").args(managed).current_dir(work).env("HOMEBREW_NO_ASK", "1").env("HOMEBREW_NO_ENV_HINTS", "1");
                self.exec(&t.id, &i18n::t("Uninstalling"), c, work, 1800, None)?;
                if formulae.iter().any(|f| f == "docker-compose") {
                    if let Some(prefix) = prefix_before {
                        let _ = remove_plugin_dir(&home().join(".docker/config.json"), &prefix.join("lib/docker/cli-plugins").display().to_string());
                    }
                }
            }
            Install::Npm { package } => {
                if !safe_name(package) {
                    return Err(ExecErr::Failed(i18n::t("invalid npm package name")));
                }
                if let Some(npm) = find_in(&bin_dirs(), "npm") {
                    let mut c = Command::new(npm);
                    c.args(["uninstall", "-g", package]).current_dir(work);
                    self.exec(&t.id, &i18n::t("Uninstalling"), c, work, 900, None)?;
                }
                if let Some(cli) = &t.cli {
                    for dir in bin_dirs() {
                        let bin = dir.join(cli);
                        if bin.symlink_metadata().is_ok() {
                            let _ = self.remove_cli_file(t, &bin, &trash, work, admin);
                        }
                    }
                }
            }
            Install::Homebrew { .. } => {
                let secret = admin.ok_or_else(|| ExecErr::AuthFailed(tr!("An administrator password is needed to uninstall {0}", t.name)))?;
                let file = work.join("uninstall-brew.sh");
                self.download(&t.id, "https://raw.githubusercontent.com/Homebrew/install/HEAD/uninstall.sh", &file, work)?;
                let askpass = Askpass::start(secret.clone()).map_err(|e| ExecErr::Failed(e.to_string()))?;
                let mut c = Command::new("/bin/bash");
                c.arg(&file).arg("--non-interactive").current_dir(work)
                    .env("NONINTERACTIVE", "1")
                    .env("SUDO_ASKPASS", askpass.program());
                self.exec(&t.id, &i18n::t("Uninstalling"), c, work, 3600, None)?;
                let _ = shellpath::remove_dir(&home(), Path::new("/opt/homebrew/bin"));
            }
            Install::Cask { .. } | Install::Url { .. } | Install::Sparkle { .. } | Install::AppStore { .. } => {}
        }

        cleanup_unused_managed_paths(pack_tools);
        Ok(())
    }

    /// Uninstalls one tool and verifies `check(tool) == State::Missing`.
    /// Returns `(uninstalled_ok, auth_failed)`.
    pub fn run_uninstall(&self, pack_tools: &[Tool], tool: &Tool, admin: Option<Arc<Secret>>, checked: &dyn Fn(&Tool, Check)) -> (bool, bool) {
        sweep_stale_artifacts();
        *self.secret.lock().unwrap() = admin.clone();
        let _secret_scope = SecretScope(self);

        let before = check(tool);
        if before.state == State::Missing {
            checked(tool, before);
            self.set(&tool.id, "skipped", i18n::t("Not installed"));
            return (true, false);
        }

        self.set(&tool.id, "running", i18n::t("Uninstalling…"));
        let seq = NEXT_SEQ.fetch_add(1, Relaxed);
        let work = std::env::temp_dir().join(format!("checktoli-install-{}-{seq}-rm-{}", std::process::id(), tool.id));
        cleanup_work_dir(&work);
        let _work_guard = TempDirGuard::new(work.clone());
        let result = fs::create_dir_all(&work)
            .map_err(|e| ExecErr::Failed(e.to_string()))
            .and_then(|()| self.uninstall_one(pack_tools, tool, &work, admin.as_ref()));
        cleanup_work_dir(&work);

        let after = check(tool);
        checked(tool, after.clone());
        match (result, after.state) {
            (Ok(()), State::Missing) => {
                self.set(&tool.id, "done", i18n::t("Uninstalled"));
                (true, false)
            }
            (Ok(()), _) => {
                self.set(&tool.id, "failed", tr!("Uninstall finished, but {0} is still present ({1})", tool.name, after.detail));
                (false, false)
            }
            (Err(ExecErr::Cancelled), _) => {
                self.set(&tool.id, "cancelled", i18n::t("Stopped"));
                (false, false)
            }
            (Err(ExecErr::AuthFailed(e)), _) => {
                self.set(&tool.id, "failed", e);
                (false, true)
            }
            (Err(ExecErr::Failed(e)), _) => {
                self.set(&tool.id, "failed", e);
                (false, false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ran_ok(cmd: &str, args: &[&str], path: &Path) -> bool {
        Command::new(cmd).args(args).arg(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    fn dummy_tool(id: &str, app: Option<&str>, cli: Option<&str>, install: Install) -> Tool {
        Tool {
            id: id.into(),
            name: id.into(),
            app: app.map(Into::into),
            cli: cli.map(Into::into),
            probes: vec![],
            requires: vec![],
            team: None,
            app_cli: None,
            note: None,
            needs: vec![],
            helper: None,
            install,
        }
    }

    fn make_signed_app(dir: &Path, app_name: &str, version: &str, cli_script: Option<(&str, &str)>) -> PathBuf {
        let app = dir.join(app_name);
        let stem = Path::new(app_name).file_stem().unwrap().to_string_lossy().into_owned();
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        fs::copy("/usr/bin/true", app.join("Contents/MacOS").join(&stem)).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>CFBundleIdentifier</key><string>com.example.{stem}</string>\n<key>CFBundleExecutable</key><string>{stem}</string>\n<key>CFBundleShortVersionString</key><string>{version}</string>\n</dict></plist>\n"
        );
        fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        if let Some((rel, body)) = cli_script {
            let cli_path = app.join(rel);
            fs::create_dir_all(cli_path.parent().unwrap()).unwrap();
            fs::write(&cli_path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&cli_path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        assert!(ran_ok("/usr/bin/codesign", &["--force", "--deep", "--sign", "-"], &app));
        app
    }

    #[test]
    fn shipped_packs_parse_and_are_complete() {
        let all = packs();
        let files = fs::read_dir(pack_dir().unwrap()).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count();
        assert_eq!(all.len(), files, "unreadable file in packs/");
        let p = all.iter().find(|p| p.id == "marketing-ai").expect("missing marketing-ai pack");
        assert_eq!(p.tools.len(), 23);
        for t in &p.tools {
            assert!(t.app.is_some() || t.cli.is_some(), "{}", t.id);
            match &t.install {
                Install::Script { url, .. } | Install::Homebrew { url } => assert!(url.starts_with("https://"), "{}", t.id),
                Install::Brew { formulae } => assert!(t.cli.is_some() && formulae.iter().all(|f| safe_name(f)), "{}", t.id),
                Install::Npm { package } => assert!(t.cli.is_some() && safe_name(package), "{}", t.id),
                Install::Sparkle { feed } => assert!(feed.starts_with("https://") && t.app.is_some() && t.team.is_some(), "{}", t.id),
                Install::AppStore { id } => assert!(id.chars().all(|c| c.is_ascii_digit()), "{}", t.id),
                _ => assert!(t.app.is_some() && t.team.is_some(), "{}: downloaded apps must pin a TeamIdentifier", t.id),
            }
            assert!(t.app_cli.is_none() || t.app.is_some(), "{}", t.id);
            let at = |id: &str| p.tools.iter().position(|x| x.id == id);
            assert!(t.requires.iter().all(|r| at(r).is_some_and(|i| i < at(&t.id).unwrap())), "{}: prerequisites must appear earlier", t.id);
        }
    }

    #[test]
    fn missing_and_broken_are_never_installed() {
        assert_eq!(check(&dummy_tool("x", Some("NoSuchApp.app"), None, Install::AppStore { id: "1".into() })).state, State::Missing);
        assert_eq!(check(&dummy_tool("x", None, Some("no-such-cli-command"), Install::AppStore { id: "1".into() })).state, State::Missing);
        let dir = std::env::temp_dir().join(format!("kt-app-{}/X.app/Contents", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(check_app(dir.parent().unwrap(), None).state, State::Broken);
        fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn cask_source_respects_arch_checksum_and_minimum_os() {
        let j = json!({"url": "https://a/arm.dmg", "sha256": "abc", "depends_on": {"macos": {">=": ["14"]}},
            "variations": {"sonoma": {"url": "https://a/intel.dmg", "sha256": "no_check"}, "arm64_sonoma": {"url": "https://a/other"}}});
        assert_eq!(cask_source(&j, false, 26).unwrap(), ("https://a/arm.dmg".into(), Some("abc".into())));
        assert_eq!(cask_source(&j, true, 26).unwrap(), ("https://a/intel.dmg".into(), None));
        assert!(cask_source(&j, false, 13).is_err());
    }

    #[test]
    fn every_listed_command_must_work() {
        let dir = std::env::temp_dir().join(format!("kt-bin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        let dirs = [dir.clone()];
        let probes = ["a -version".to_string(), "b --version".to_string()];
        assert_eq!(check_cli("a", &probes, &dirs).state, State::Missing);
        script("a", "echo 'a version 1.0 Copyright 2026'");
        assert_eq!(check_cli("a", &probes, &dirs).state, State::Broken);
        script("b", "exit 1");
        assert_eq!(check_cli("a", &probes, &dirs).state, State::Broken);
        script("b", "echo 2.3.4");
        let ok = check_cli("a", &probes, &dirs);
        assert_eq!((ok.state, ok.version.as_str()), (State::Installed, "a version 1.0 · b 2.3.4"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn docker_plugin_dir_is_added_once_and_removed_cleanly() {
        let dir = std::env::temp_dir().join(format!("kt-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.json");
        fs::write(&config, r#"{"auths":{"x":{}}}"#).unwrap();
        for _ in 0..2 {
            add_plugin_dir(&config, "/p").unwrap();
        }
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        assert_eq!(v, json!({"auths":{"x":{}}, "cliPluginsExtraDirs":["/p"]}));
        remove_plugin_dir(&config, "/p").unwrap();
        let after: serde_json::Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        assert_eq!(after, json!({"auths":{"x":{}}}));
        fs::write(&config, "broken").unwrap();
        assert!(add_plugin_dir(&config, "/p").is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), "broken");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_an_app_adds_to_itself_are_not_damage() {
        let head = "--prepared:/A.app/x\n/A.app: a sealed resource is missing or invalid\n";
        assert!(only_added(&format!("{head}file added: /A.app/Contents/Resources/ptl.dat\n")));
        assert!(!only_added(&format!("{head}file added: /A.app/a\nfile modified: /A.app/b\n")));
        assert!(!only_added(&format!("{head}file missing: /A.app/b\n")));
        assert!(!only_added("/A.app: code object is not signed at all\n"));
        assert!(!only_added(head));
    }

    #[test]
    fn real_codesign_seal_tolerates_added_but_not_changed_files() {
        let app = std::env::temp_dir().join(format!("kt-seal-{}/S.app", std::process::id()));
        let res = app.join("Contents/Resources");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(&res).unwrap();
        fs::copy("/usr/bin/true", app.join("Contents/MacOS/S")).unwrap();
        fs::write(res.join("data"), "a").unwrap();
        assert!(ran_ok("/usr/bin/codesign", &["--force", "--sign", "-"], &app));
        assert!(seal_intact(&app));
        fs::write(res.join("model.dat"), "x").unwrap();
        assert!(seal_intact(&app));
        fs::write(res.join("data"), "b").unwrap();
        assert!(!seal_intact(&app));
        fs::remove_file(res.join("data")).unwrap();
        assert!(!seal_intact(&app));
        fs::remove_dir_all(app.parent().unwrap()).unwrap();
    }

    #[test]
    fn executable_defaults_to_the_bundle_name() {
        let app = Path::new("/Applications/Muse.app");
        assert_eq!(executable(app, ""), app.join("Contents/MacOS/Muse"));
        assert_eq!(executable(app, "x"), app.join("Contents/MacOS/x"));
    }

    #[test]
    fn appcast_gives_the_full_download_and_never_falls_into_deltas() {
        let xml = r#"<item><enclosure
          url="https://a/full.dmg?x=1&amp;y=2" length="1"/><sparkle:deltas><enclosure url="https://a/delta"/></sparkle:deltas></item>"#;
        assert_eq!(appcast_url(xml).as_deref(), Some("https://a/full.dmg?x=1&y=2"));
        // First enclosure lacks `url=`: must NOT cross `>` into `<sparkle:deltas>`.
        let broken_first = r#"<item><enclosure length="1"/><sparkle:deltas><enclosure url="https://a/delta"/></sparkle:deltas></item>"#;
        assert_eq!(appcast_url(broken_first), None);
        assert_eq!(appcast_url("<rss></rss>"), None);
    }

    #[test]
    fn cask_variation_follows_the_running_macos() {
        let j = json!({"url": "https://a/arm-new.dmg", "variations": {
            "big_sur": {"url": "https://a/intel-old.dmg"}, "sonoma": {"url": "https://a/intel-14.dmg"}, "tahoe": {"url": "https://a/intel-26.dmg"},
            "arm64_sonoma": {"url": "https://a/arm-14.dmg"}}});
        let url = |intel, os| cask_source(&j, intel, os).unwrap().0;
        assert_eq!(url(true, 14), "https://a/intel-14.dmg");
        assert_eq!(url(true, 26), "https://a/intel-26.dmg");
        assert_eq!(url(true, 99), "https://a/intel-26.dmg");
        assert_eq!(url(false, 14), "https://a/arm-14.dmg");
        assert_eq!(url(false, 26), "https://a/arm-new.dmg");
    }

    #[test]
    fn failed_command_redacts_secrets_classifies_errors_and_kills_child_tree_on_cancel() {
        let work = std::env::temp_dir().join(format!("kt-exec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).unwrap();
        let i = Installer::default();
        *i.secret.lock().unwrap() = Some(Arc::new(Secret::new("TopSecret!99".into())));
        let sh = |s: &str| { let mut c = Command::new("/bin/sh"); c.args(["-c", s]); c };

        let e = i.exec("x", "Test", sh("echo 'boom TopSecret!99'; exit 3"), &work, 10, None).unwrap_err();
        let msg = e.message();
        assert!(msg.contains("boom [REDACTED]") && !msg.contains("TopSecret!99"), "{msg}");

        let enospc = i.exec("x", "Test", sh("echo 'No space left on device'; exit 1"), &work, 10, None).unwrap_err();
        assert!(i18n::render(&enospc.message(), "en").contains("not enough free disk space"));

        let pid_file = work.join("grandchild.pid");
        let cancel_flag = Arc::new(Installer::default());
        let killer = cancel_flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            killer.cancel.store(true, Relaxed);
        });
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let res = cancel_flag.exec("x", "Test", sh(&script), &work, 60, None);
        assert_eq!(res, Err(ExecErr::Cancelled));
        let grandchild: u32 = fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!admin::pid_alive(grandchild), "grandchild process {grandchild} leaked after cancel");
        fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn archive_header_and_nested_bundle_discovery_reject_bad_downloads() {
        let dir = std::env::temp_dir().join(format!("kt-arch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let empty = dir.join("empty");
        fs::write(&empty, b"").unwrap();
        assert!(inspect_archive_header(&empty).is_err());

        let html = dir.join("error.html");
        fs::write(&html, b"<!DOCTYPE html><html><body>404</body></html>").unwrap();
        assert!(inspect_archive_header(&html).is_err());

        let pkg = dir.join("raw.pkg");
        fs::write(&pkg, b"xar!\x00\x1c\x00\x01").unwrap();
        assert!(inspect_archive_header(&pkg).is_err());

        let zip = dir.join("ok.zip");
        fs::write(&zip, b"PK\x03\x04rest").unwrap();
        assert_eq!(inspect_archive_header(&zip).unwrap(), ArchiveKind::Zip);

        // Nested 1-level `.app` inside a versioned subfolder is found; symlinked `/Applications` is ignored.
        let extracted = dir.join("extracted");
        fs::create_dir_all(extracted.join("Release-1.2/Demo.app")).unwrap();
        std::os::unix::fs::symlink("/Applications", extracted.join("Applications")).unwrap();
        assert_eq!(find_bundle_in_archive(&extracted, "Demo.app").unwrap(), extracted.join("Release-1.2/Demo.app"));
        assert!(find_bundle_in_archive(&extracted, "Other.app").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_place_creates_missing_trash_and_rolls_back_working_app_on_bad_upgrade() {
        let root = std::env::temp_dir().join(format!("kt-place-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src_v1 = root.join("src_v1");
        let src_v2_ok = root.join("src_v2_ok");
        let src_v3_bad = root.join("src_v3_bad");
        let apps = root.join("Applications");
        // Intentionally do NOT create `trash` beforehand to simulate a brand-new macOS user account.
        let trash = root.join("MissingHome/.Trash");
        let work = root.join("work");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&work).unwrap();

        let mut tool = dummy_tool("demo", Some("Demo.app"), None, Install::Url { url: "https://example.com/demo.dmg".into(), url_intel: None });
        tool.app_cli = Some("Contents/Resources/bin/demo".into());

        let b1 = make_signed_app(&src_v1, "Demo.app", "1.0", Some(("Contents/Resources/bin/demo", "echo 1.0")));
        let installer = Installer::default();
        installer.place_into(&tool, &b1, "Demo.app", 15, &work, &apps, &trash, None).unwrap();
        assert_eq!(check_bundle_for_tool(&tool, &apps.join("Demo.app")).version, "1.0");

        // Upgrade to v2.0 succeeds and creates `.Trash` automatically for the replaced v1.0 bundle.
        let b2 = make_signed_app(&src_v2_ok, "Demo.app", "2.0", Some(("Contents/Resources/bin/demo", "echo 2.0")));
        installer.place_into(&tool, &b2, "Demo.app", 15, &work, &apps, &trash, None).unwrap();
        assert_eq!(check_bundle_for_tool(&tool, &apps.join("Demo.app")).version, "2.0");
        assert!(trash.is_dir());

        // Upgrade to v3.0 whose embedded CLI fails (`exit 1`) rolls back v2.0 intact!
        let b3 = make_signed_app(&src_v3_bad, "Demo.app", "3.0", Some(("Contents/Resources/bin/demo", "exit 1")));
        assert!(installer.place_into(&tool, &b3, "Demo.app", 15, &work, &apps, &trash, None).is_err());
        let preserved = check_bundle_for_tool(&tool, &apps.join("Demo.app"));
        assert_eq!((preserved.state, preserved.version.as_str()), (State::Installed, "2.0"));

        // Fresh install of a broken bundle when no prior copy existed leaves nothing in `Applications`.
        let apps_fresh = root.join("ApplicationsFresh");
        fs::create_dir_all(&apps_fresh).unwrap();
        assert!(installer.place_into(&tool, &b3, "Demo.app", 15, &work, &apps_fresh, &trash, None).is_err());
        assert!(!apps_fresh.join("Demo.app").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn real_dmg_mount_detaches_cleanly_on_failure_and_leaves_no_mount() {
        let root = std::env::temp_dir().join(format!("kt-dmg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src");
        let mnt = root.join("mnt");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("hello.txt"), "hi").unwrap();
        let dmg = root.join("test.dmg");
        assert!(sys::run("/usr/bin/hdiutil", &["create", "-quiet", "-volname", "KtTest", "-fs", "HFS+", "-srcfolder", &src.display().to_string(), &dmg.display().to_string()], 60).unwrap().ok);

        {
            let _guard = DmgGuard::new(mnt.clone());
            assert!(sys::run("/usr/bin/hdiutil", &["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint", &mnt.display().to_string(), &dmg.display().to_string()], 60).unwrap().ok);
            assert!(is_mountpoint(&mnt));
        }
        assert!(!is_mountpoint(&mnt));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validated_app_bundle_removal_cleans_app_and_chained_symlinks() {
        let root = std::env::temp_dir().join(format!("kt-uninst-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let apps = root.join("Applications");
        let trash = root.join("Trash");
        let bin = root.join("bin");
        let work = root.join("work");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&work).unwrap();

        let bundle = make_signed_app(&apps, "Demo.app", "1.0", Some(("Contents/Resources/bin/demo", "echo 1.0")));
        link_cli(&bundle.join("Contents/Resources/bin/demo"), &bin);
        std::os::unix::fs::symlink(bin.join("demo"), bin.join("demo-alias")).unwrap();
        // Unrelated user symlink in the same bin folder must stay untouched.
        std::os::unix::fs::symlink("/usr/bin/true", bin.join("keep-me")).unwrap();

        let tool = dummy_tool("demo", Some("Demo.app"), None, Install::Url { url: "https://example.com/demo.dmg".into(), url_intel: None });
        let installer = Installer::default();
        unlink_clis_pointing_into(&bin, &bundle);
        installer.remove_validated_app_bundle(&tool, "Demo.app", &bundle, std::slice::from_ref(&apps), &trash, &work, None).unwrap();

        assert!(!bundle.exists());
        assert!(bin.join("demo").symlink_metadata().is_err());
        assert!(bin.join("demo-alias").symlink_metadata().is_err());
        assert!(bin.join("keep-me").exists());

        // Path traversal / unexpected root is rejected.
        assert!(installer.remove_validated_app_bundle(&tool, "../Demo.app", &root.join("Demo.app"), &[apps], &trash, &work, None).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
