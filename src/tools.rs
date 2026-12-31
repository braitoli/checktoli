//! Gói công cụ: đọc định nghĩa trong `packs/*.json`, kiểm từng công cụ và cài cái còn thiếu.
//! Không bao giờ cài lại cái đang lành, và chỉ báo "đã cài" sau khi kiểm lại thấy thật.
use crate::admin::{Askpass, Secret};
use crate::i18n;
use crate::shellpath;
use crate::sys;
use crate::{k, tr};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Install {
    /// Địa chỉ và mã sha256 bản mới nhất lấy từ danh mục công khai của Homebrew (không cần cài brew).
    Cask { token: String },
    /// DMG hoặc ZIP tải thẳng từ nhà phát hành.
    Url { url: String, url_intel: Option<String> },
    /// Nguồn cập nhật Sparkle (appcast) của nhà phát hành: lấy file tải của bản mới nhất.
    Sparkle { feed: String },
    /// Bộ cài dòng lệnh chính thức của nhà phát hành.
    Script { url: String, #[serde(default)] args: Vec<String> },
    AppStore { id: String },
    /// Bộ cài chính thức của Homebrew, không hỏi gì; quyền admin qua hộp thoại mật khẩu.
    Homebrew { url: String },
    /// `brew install`; tên formula trùng tên lệnh để chỉ cài cái còn thiếu.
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
    /// Các lệnh phải chạy được mới tính là đã cài, vd "ffprobe -version". Trống = `cli --version`.
    #[serde(default)]
    pub probes: Vec<String>,
    /// Id công cụ phải cài trước (đứng trước trong gói).
    #[serde(default)]
    pub requires: Vec<String>,
    /// TeamIdentifier chữ ký Apple phải khớp
    pub team: Option<String>,
    /// Lệnh nằm trong app (đường dẫn tính từ gốc .app), cũng phải chạy được mới tính là đã cài.
    pub app_cli: Option<String>,
    /// Việc người dùng còn phải làm sau khi cài (cấp quyền...).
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

/// Tiến độ một công cụ trong lượt cài.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    /// "queued" | "running" | "done" | "skipped" | "manual" | "failed"
    pub phase: &'static str,
    pub message: String,
}

#[derive(Default)]
pub struct Installer {
    pub busy: AtomicBool,
    pub cancel: AtomicBool,
    pub steps: Mutex<HashMap<String, Step>>,
    /// Nhật ký giữ lại sau khi thoát app; `None` = không ghi.
    pub log: Option<PathBuf>,
}

pub fn log_path() -> PathBuf {
    home().join("Library/Logs/Checktoli/install.log")
}

/// Chỉ đọc định nghĩa gói nằm trong app (chúng quyết định lệnh nào được chạy).
fn pack_dir() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.parent()?.join("Resources/packs")));
    beside.filter(|d| d.is_dir()).or_else(|| cfg!(debug_assertions).then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("packs")))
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

/// App mở từ Finder không có PATH của shell nên tự liệt kê chỗ các công cụ dòng lệnh hay nằm.
fn bin_dirs() -> Vec<PathBuf> {
    vec![home().join(".local/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()]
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

fn ran_ok(cmd: &str, args: &[&str], path: &Path) -> bool {
    Command::new(cmd).args(args).arg(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Thiếu `CFBundleExecutable` (Muse) thì macOS lấy tên bundle làm tên file chạy.
fn executable(app: &Path, declared: &str) -> PathBuf {
    let name = if declared.is_empty() { app.file_stem().unwrap_or_default() } else { declared.as_ref() };
    app.join("Contents/MacOS").join(name)
}

/// Chữ ký còn nguyên. Tệp app tự tải thêm vào bundle (CapCut tải model, Python ghi cache) không tính là hỏng;
/// tệp bị sửa hay bị mất thì có.
fn seal_intact(app: &Path) -> bool {
    Command::new("/usr/bin/codesign").args(["--verify", "--verbose=2"]).arg(app).output()
        // Câu kết luận ra stderr, còn các dòng "file added/modified/missing" ra stdout.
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

pub fn check(t: &Tool) -> Check {
    let missing = Check { state: State::Missing, version: String::new(), detail: String::new(), on_path: true, left: 0 };
    let app = installed_app(t);
    if let Some(app) = app {
        let found = check_app(&app, t.team.as_deref());
        let Some(inside) = t.app_cli.as_ref().filter(|_| found.state == State::Installed) else { return found };
        let bin = app.join(inside).display().to_string();
        return match sys::run_with(&bin, &["--version"], 30, Some(&path_env())) {
            Some(o) if o.ok => found,
            _ => Check { state: State::Broken, detail: tr!("command {0} inside the app does not run", inside), ..found },
        };
    }
    let Some(cli) = &t.cli else { return missing };
    check_cli(cli, &t.probes, &bin_dirs())
}

fn find_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.symlink_metadata().is_ok())
}

/// Thiếu lệnh chính = chưa cài; có lệnh chính mà một lệnh đi kèm thiếu hay không chạy = lỗi.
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
                // Số trơ trọi (npm in "11.6.0") thì ghi thêm tên lệnh cho dễ đọc.
                versions.push(if probes.len() > 1 && line.starts_with(|c: char| c.is_ascii_digit() || c == 'v') { format!("{name} {line}") } else { line.to_string() });
            }
            _ => return broken(tr!("{0} {1} does not run", bin.display(), args.join(" "))),
        }
    }
    Check { state: State::Installed, version: versions.join(" · "), detail: main.display().to_string(), on_path: true, left: 0 }
}

/// Công cụ được chọn (`ids` rỗng = cả gói) kèm mọi thứ chúng cần, giữ thứ tự trong gói.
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

/// Thêm `brew shellenv` vào ~/.zprofile nếu chưa có; nội dung cũ giữ nguyên.
fn ensure_shellenv(profile: &Path, prefix: &Path) -> std::io::Result<()> {
    let brew = format!("{}/bin/brew shellenv", prefix.display());
    let old = match fs::read_to_string(profile) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if old.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(&brew)) {
        return Ok(());
    }
    let gap = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
    let mut f = fs::OpenOptions::new().create(true).append(true).open(profile)?;
    std::io::Write::write_all(&mut f, format!("{gap}eval \"$({brew})\"\n").as_bytes())
}

/// Để `docker compose` thấy plugin của Homebrew: thêm thư mục vào `cliPluginsExtraDirs`, giữ nguyên khóa khác.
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

/// Thư mục gốc Homebrew đang dùng (/opt/homebrew hoặc /usr/local).
fn brew_prefix() -> Option<PathBuf> {
    find_in(&bin_dirs(), "brew")?.parent()?.parent().map(PathBuf::from)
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

/// Installing this needs sudo (only Homebrew: apps are copied without it).
pub fn needs_admin(t: &Tool) -> bool {
    matches!(t.install, Install::Homebrew { .. }) && !cfg!(target_arch = "x86_64")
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
    // Already works, wherever it lives.
    if shellpath::reachable(&home(), &[&name]).contains(&name) {
        return Some(true);
    }
    if let Some(inside) = &t.app_cli {
        let app = installed_app(t)?;
        link_cli(&app.join(inside), &home().join(".local/bin"));
    }
    let Some(dir) = find_in(&bin_dirs(), &name).and_then(|p| p.parent().map(PathBuf::from)) else { return Some(false) };
    Some(shellpath::ensure(&home(), &name, &dir).unwrap_or(false))
}

/// Kiểm cả gói song song vì `codesign` trên app lớn khá chậm.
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

/// "yes" / "no" / "unknown": đăng nhập App Store theo cơ sở dữ liệu tài khoản của macOS (chỉ đọc).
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

/// Từ chối trước khi chép: app đòi macOS mới hơn, hoặc không chạy được trên chip của máy này.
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

/// Lối tắt dòng lệnh; đã có sẵn thứ gì ở đó thì để nguyên (trừ lối tắt đã gãy).
fn link_cli(target: &Path, dir: &Path) {
    let Some(name) = target.file_name() else { return };
    let link = dir.join(name);
    if link.is_symlink() && !link.exists() {
        let _ = fs::remove_file(&link);
    }
    if target.is_file() && link.symlink_metadata().is_err() && fs::create_dir_all(dir).is_ok() {
        let _ = std::os::unix::fs::symlink(target, link);
    }
}

/// Địa chỉ `<enclosure url="...">` đầu tiên (mục mới nhất nằm trên, bản vá delta nằm sau).
fn appcast_url(xml: &str) -> Option<String> {
    let after = xml.split_once("<enclosure")?.1.split_once("url=\"")?.1;
    Some(after.split_once('"')?.0.replace("&amp;", "&"))
}

/// Địa chỉ tải và sha256 (None nếu danh mục ghi `no_check`: khi đó chỉ dựa vào chữ ký Apple).
fn cask_source(json: &serde_json::Value, intel: bool, os_major: u32) -> Result<(String, Option<String>), String> {
    if let Some(min) = json["depends_on"]["macos"][">="][0].as_str().and_then(|v| v.split('.').next()?.parse::<u32>().ok()) {
        if os_major < min {
            return Err(tr!("needs macOS {0} or later", min));
        }
    }
    // Mục gốc là bản Apple Silicon mới nhất. `variations` có khóa theo đời macOS: "sonoma" (Intel), "arm64_sonoma".
    let variations = &json["variations"];
    let name = |os: u32| match os { 12 => "monterey", 13 => "ventura", 14 => "sonoma", 15 => "sequoia", 26 => "tahoe", 27 => "golden_gate", _ => "" };
    let key = |os: u32| if intel { name(os).to_string() } else { format!("arm64_{}", name(os)) };
    let usable = |os: u32| Some(&variations[key(os)]).filter(|v| v["url"].is_string());
    // Intel trên đời macOS không có mục riêng: lấy bản Intel của đời mới nhất, không lấy bản gốc (arm64).
    let variant = usable(os_major).or_else(|| if intel { [27, 26, 15, 14, 13, 12].into_iter().find_map(usable) } else { None });
    let src = variant.unwrap_or(json);
    let url = src["url"].as_str().ok_or_else(|| i18n::t("the catalog has no download address"))?.to_string();
    Ok((url, src["sha256"].as_str().filter(|s| *s != "no_check").map(String::from)))
}

impl Installer {
    fn set(&self, id: &str, phase: &'static str, message: impl Into<String>) {
        let message = message.into();
        if !matches!(phase, "queued" | "running") {
            self.note(&format!("{id}: {phase}: {message}"));
        }
        self.steps.lock().unwrap().insert(id.into(), Step { phase, message });
    }

    fn note(&self, text: &str) {
        let Some(path) = &self.log else { return };
        let _ = path.parent().map(fs::create_dir_all);
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = std::io::Write::write_all(&mut f, format!("[{}] {}\n", sys::now(), i18n::render(text, "en")).as_bytes());
        }
    }

    /// Chạy một lệnh, đưa dòng cuối của đầu ra lên giao diện; bấm Dừng hoặc quá giờ thì giết cả nhóm tiến trình.
    fn exec(&self, id: &str, what: &str, mut cmd: Command, work: &Path, secs: u64, watch: Option<&Path>) -> Result<(), String> {
        let log = work.join("log.txt");
        let out = fs::File::create(&log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut child = cmd.env("PATH", path_env()).stdin(Stdio::null()).stdout(out).stderr(err).process_group(0).spawn()
            .map_err(|e| format!("{what}: {e}"))?;
        let tail = || {
            let text = fs::read(&log).map(|b| String::from_utf8_lossy(&b).replace('\r', "\n")).unwrap_or_default();
            let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            lines.drain(..lines.len().saturating_sub(4));
            lines.join(" | ")
        };
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => {
                    let full = String::from_utf8_lossy(&fs::read(&log).unwrap_or_default()).replace('\r', "\n");
                    let lines: Vec<&str> = full.lines().collect();
                    self.note(&format!("{id}: output of \"{what}\":\n{}", lines[lines.len().saturating_sub(100)..].join("\n")));
                    return Err(tr!("{0} failed ({1}): {2}", what, s, tail()));
                }
                Ok(None) if Instant::now() < end && !self.cancel.load(Relaxed) => {}
                _ => {
                    unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
                    let _ = child.wait();
                    return Err(format!("{what}: {}", i18n::t(if self.cancel.load(Relaxed) { k!("stopped") } else { k!("timed out") })));
                }
            }
            let progress = match watch.and_then(|f| f.metadata().ok()) {
                Some(m) => format!("{:.0} MB", m.len() as f64 / 1e6),
                None => tail(),
            };
            self.set(id, "running", format!("{what}… {progress}"));
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    fn download(&self, id: &str, url: &str, to: &Path, work: &Path) -> Result<(), String> {
        if !url.starts_with("https://") {
            return Err(tr!("the download address is not HTTPS: {0}", url));
        }
        let mut c = Command::new("/usr/bin/curl");
        c.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "20", "-o"]).arg(to).arg(url);
        self.exec(id, &i18n::t("Downloading"), c, work, 3600, Some(to))
    }

    /// Tải DMG/ZIP, kiểm mã và chữ ký rồi mới chép vào /Applications.
    fn install_app(&self, t: &Tool, url: &str, sha: Option<&str>, os_major: u32, work: &Path) -> Result<(), String> {
        let app = t.app.as_deref().ok_or_else(|| i18n::t("the pack definition has no app name"))?;
        let file = work.join("download");
        self.download(&t.id, url, &file, work)?;
        if let Some(want) = sha {
            let got = sys::stdout("/usr/bin/shasum", &["-a", "256", &file.display().to_string()], 600).unwrap_or_default();
            if got.split_whitespace().next() != Some(want) {
                return Err(i18n::t("the downloaded file's sha256 does not match"));
            }
        }
        let mount = work.join("mnt");
        let out = work.join("out");
        let mut magic = [0u8; 2];
        fs::File::open(&file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic)).map_err(|e| e.to_string())?;
        let zip = &magic == b"PK";
        let root = if zip {
            let mut c = Command::new("/usr/bin/ditto");
            c.args(["-x", "-k"]).arg(&file).arg(&out);
            self.exec(&t.id, &i18n::t("Unzipping"), c, work, 900, None)?;
            out
        } else {
            // `yes` qua được DMG có màn hình đồng ý điều khoản.
            let mut c = Command::new("/bin/sh");
            c.args(["-c", "/usr/bin/yes | PAGER=/bin/cat /usr/bin/hdiutil attach -nobrowse -readonly -mountpoint \"$1\" \"$0\""]).arg(&file).arg(&mount);
            self.exec(&t.id, &i18n::t("Opening the DMG"), c, work, 900, None)?;
            mount.clone()
        };
        let result = self.place(t, &root.join(app), app, os_major, work);
        if !zip {
            let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mount).status();
        }
        result
    }

    fn place(&self, t: &Tool, source: &Path, app: &str, os_major: u32, work: &Path) -> Result<(), String> {
        if !source.is_dir() {
            return Err(tr!("the download does not contain {0}", app));
        }
        let dir = PathBuf::from("/Applications");
        // Chép vào thư mục ẩn nhưng giữ nguyên tên app: đổi tên bundle làm `codesign` báo Muse "not signed at all".
        let staging = dir.join(format!(".checktoli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).map_err(|e| tr!("cannot write to /Applications: {0}", e))?;
        let staged = staging.join(app);
        let mut c = Command::new("/usr/bin/ditto");
        c.arg(source).arg(&staged);
        let done = self.exec(&t.id, &i18n::t("Copying to Applications"), c, work, 900, None).and_then(|()| {
            self.set(&t.id, "running", i18n::t("Checking the signature…"));
            fits_this_mac(&staged, os_major)?;
            // Không dùng `--strict`: nó loại cả app đã công chứng chỉ vì còn thuộc tính Finder trong DMG (ego lite).
            if !ran_ok("/usr/bin/codesign", &["--verify", "--deep"], &staged) {
                return Err(i18n::t("the app's signature is not valid"));
            }
            if !ran_ok("/usr/sbin/spctl", &["--assess", "--type", "execute"], &staged) {
                return Err(i18n::t("Gatekeeper rejected this app (not notarized by Apple)"));
            }
            let got = team_of(&staged).unwrap_or_default();
            if t.team.as_deref().is_some_and(|w| w != got) {
                return Err(tr!("signature is not from the expected publisher ({0})", got));
            }
            let dest = dir.join(app);
            if dest.exists() {
                // Chỉ tới đây khi bản cũ bị lỗi: chuyển vào Thùng rác để lấy lại được.
                let old = home().join(".Trash").join(format!("{}-{app}", std::process::id()));
                fs::rename(&dest, old).map_err(|e| tr!("cannot move the old copy to the Trash: {0}", e))?;
            }
            fs::rename(&staged, &dest).map_err(|e| tr!("cannot write to /Applications: {0}", e))
        });
        let _ = fs::remove_dir_all(&staging);
        done
    }

    fn install_one(&self, t: &Tool, os_major: u32, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), String> {
        let intel = cfg!(target_arch = "x86_64");
        match &t.install {
            Install::Cask { token } => {
                if !token.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c)) {
                    return Err(i18n::t("invalid cask name"));
                }
                let file = work.join("cask.json");
                self.download(&t.id, &format!("https://formulae.brew.sh/api/cask/{token}.json"), &file, work)?;
                let json = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| i18n::t("could not read the download catalog"))?;
                let (url, sha) = cask_source(&json, intel, os_major)?;
                self.install_app(t, &url, sha.as_deref(), os_major, work)?;
            }
            Install::Url { url, url_intel } => self.install_app(t, url_intel.as_ref().filter(|_| intel).unwrap_or(url), None, os_major, work)?,
            Install::Sparkle { feed } => {
                let file = work.join("appcast.xml");
                self.download(&t.id, feed, &file, work)?;
                let url = appcast_url(&fs::read_to_string(&file).unwrap_or_default()).ok_or_else(|| i18n::t("the update feed has no download"))?;
                self.install_app(t, &url, None, os_major, work)?;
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
                    return Err(i18n::t("invalid npm package name"));
                }
                let npm = find_in(&bin_dirs(), "npm").ok_or_else(|| tr!("install {0} first", "Node.js"))?;
                let mut c = Command::new(npm);
                c.args(["install", "-g", package]).current_dir(work);
                self.exec(&t.id, &i18n::t("Installing with npm"), c, work, 1800, None)?;
            }
        }
        Ok(())
    }

    fn install_homebrew(&self, t: &Tool, url: &str, work: &Path, admin: Option<&Arc<Secret>>) -> Result<(), String> {
        if cfg!(target_arch = "x86_64") {
            return Err(i18n::t("Homebrew no longer supports new installs on Intel Macs"));
        }
        let file = work.join("install.sh");
        self.download(&t.id, url, &file, work)?;
        let secret = admin.ok_or_else(|| i18n::t("Skipped: it needs an administrator password"))?;
        // Serves the password only while the installer runs.
        let askpass = Askpass::start(secret.clone()).map_err(|e| e.to_string())?;
        let mut c = Command::new("/bin/bash");
        c.arg(&file).current_dir(work).env("NONINTERACTIVE", "1").env("SUDO_ASKPASS", askpass.program());
        // Máy mới còn phải tải Command Line Tools nên cho nhiều thời gian.
        self.exec(&t.id, &i18n::t("Installing Homebrew"), c, work, 7200, None).map_err(|e| {
            if e.contains("Need sudo access") {
                i18n::t("An administrator account and the right password are needed")
            } else {
                e
            }
        })
    }

    fn install_brew(&self, t: &Tool, formulae: &[String], work: &Path) -> Result<(), String> {
        if !formulae.iter().all(|f| safe_name(f)) {
            return Err(i18n::t("invalid formula name"));
        }
        let dirs = bin_dirs();
        let brew = find_in(&dirs, "brew").ok_or_else(|| tr!("install {0} first", "Homebrew"))?;
        // Chỉ cài cái còn thiếu để không đụng tới bản đang dùng (vd docker của Docker Desktop).
        let missing: Vec<&String> = formulae.iter().filter(|f| find_in(&dirs, f).is_none()).collect();
        let (verb, list) = if missing.is_empty() { ("reinstall", formulae.iter().collect()) } else { ("install", missing) };
        let mut c = Command::new(brew);
        c.arg(verb).args(list).current_dir(work).env("HOMEBREW_NO_ASK", "1").env("HOMEBREW_NO_ENV_HINTS", "1");
        self.exec(&t.id, &i18n::t("Installing with Homebrew"), c, work, 3600, None)?;
        if formulae.iter().any(|f| f == "docker-compose") {
            let prefix = brew_prefix().ok_or_else(|| i18n::t("Homebrew not found"))?;
            add_plugin_dir(&home().join(".docker/config.json"), &prefix.join("lib/docker/cli-plugins").display().to_string())?;
        }
        Ok(())
    }

    /// Đã có Homebrew thì bảo đảm Terminal thấy nó. Returns whether the tool's command now works.
    fn after_present(&self, t: &Tool) -> Option<bool> {
        if let (Install::Homebrew { .. }, Some(prefix)) = (&t.install, brew_prefix()) {
            if let Err(e) = ensure_shellenv(&home().join(".zprofile"), &prefix) {
                self.note(&format!("{}: could not write ~/.zprofile: {e}", t.id));
            }
        }
        register_command(t)
    }

    /// Cài lần lượt. Một mục hỏng không chặn các mục sau. `checked` báo ngay trạng thái mới của từng mục.
    /// `admin` = None skips what needs an administrator password, and what depends on it.
    pub fn run(&self, tools: &[Tool], os_major: u32, admin: Option<Arc<Secret>>, checked: &dyn Fn(&Tool, Check)) {
        for t in tools {
            self.set(&t.id, "queued", i18n::t("Waiting"));
        }
        let mut no_admin: Vec<&str> = Vec::new();
        for t in tools {
            if self.cancel.load(Relaxed) {
                self.set(&t.id, "skipped", i18n::t("Stopped"));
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
            if admin.is_none() && (needs_admin(t) || t.requires.iter().any(|r| no_admin.contains(&r.as_str()))) {
                no_admin.push(&t.id);
                self.set(&t.id, "skipped", i18n::t("Skipped: it needs an administrator password"));
                continue;
            }
            if let Some(need) = tools.iter().find(|x| t.requires.contains(&x.id) && check(x).state != State::Installed) {
                self.set(&t.id, "failed", tr!("Not installed: {0} is needed first", need.name));
                continue;
            }
            if let Install::AppStore { id } = &t.install {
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
            let work = std::env::temp_dir().join(format!("checktoli-install-{}-{}", std::process::id(), t.id));
            let _ = fs::remove_dir_all(&work);
            let result = fs::create_dir_all(&work).map_err(|e| e.to_string()).and_then(|()| self.install_one(t, os_major, &work, admin.as_ref()));
            // Không xóa nếu DMG còn gắn, tránh đụng vào ổ đang mở.
            if !work.join("mnt").read_dir().is_ok_and(|mut d| d.next().is_some()) {
                let _ = fs::remove_dir_all(&work);
            }
            let mut after = check(t);
            if after.state == State::Installed {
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
                (Err(e), _) => self.set(&t.id, "failed", e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shipped_packs_parse_and_are_complete() {
        let all = packs();
        // Gói hỏng JSON sẽ lặng lẽ biến mất khỏi giao diện: mọi file trong packs/ phải đọc được.
        let files = fs::read_dir(pack_dir().unwrap()).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count();
        assert_eq!(all.len(), files, "có file trong packs/ không đọc được");
        let p = all.iter().find(|p| p.id == "marketing-ai").expect("thiếu gói marketing-ai");
        assert_eq!(p.tools.len(), 23);
        for t in &p.tools {
            assert!(t.app.is_some() || t.cli.is_some(), "{}", t.id);
            match &t.install {
                Install::Script { url, .. } | Install::Homebrew { url } => assert!(url.starts_with("https://"), "{}", t.id),
                Install::Brew { formulae } => assert!(t.cli.is_some() && formulae.iter().all(|f| safe_name(f)), "{}", t.id),
                Install::Npm { package } => assert!(t.cli.is_some() && safe_name(package), "{}", t.id),
                Install::Sparkle { feed } => assert!(feed.starts_with("https://") && t.app.is_some() && t.team.is_some(), "{}", t.id),
                Install::AppStore { id } => assert!(id.chars().all(|c| c.is_ascii_digit()), "{}", t.id),
                _ => assert!(t.app.is_some() && t.team.is_some(), "{}: app tải về phải ghim chữ ký", t.id),
            }
            assert!(t.app_cli.is_none() || t.app.is_some(), "{}", t.id);
            let at = |id: &str| p.tools.iter().position(|x| x.id == id);
            assert!(t.requires.iter().all(|r| at(r).is_some_and(|i| i < at(&t.id).unwrap())), "{}: thứ cần trước phải đứng trước", t.id);

        }
    }

    #[test]
    fn missing_and_broken_are_never_installed() {
        let tool = |app: Option<&str>, cli: Option<&str>| Tool { id: "x".into(), name: "x".into(), app: app.map(Into::into), cli: cli.map(Into::into), probes: vec![], requires: vec![], team: None, app_cli: None, note: None, needs: vec![], helper: None, install: Install::AppStore { id: "1".into() } };
        assert_eq!(check(&tool(Some("Khong Co.app"), None)).state, State::Missing);
        assert_eq!(check(&tool(None, Some("khong-co-lenh-nay"))).state, State::Missing);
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
        fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        let dirs = [dir.clone()];
        let probes = ["a -version".to_string(), "b --version".to_string()];
        assert_eq!(check_cli("a", &probes, &dirs).state, State::Missing);
        script("a", "[ \"$1\" = -version ] && echo 'a version 8.0 Copyright x'");
        let half = check_cli("a", &probes, &dirs);
        assert_eq!((half.state, half.detail.contains("b")), (State::Broken, true));
        script("b", "echo 1.2.3");
        let ok = check_cli("a", &probes, &dirs);
        assert_eq!((ok.state, ok.version.as_str()), (State::Installed, "a version 8.0 · b 1.2.3"));
        script("b", "exit 1");
        assert_eq!(check_cli("a", &probes, &dirs).state, State::Broken);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choosing_a_tool_brings_what_it_needs_first() {
        let all = packs().into_iter().find(|p| p.id == "marketing-ai").unwrap().tools;
        let ids = |want: &str| with_requirements(&all, &[want.to_string()]).into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids("hyperframes"), ["brew", "node", "hyperframes"]);
        assert_eq!(ids("uv"), ["uv"]);
        assert_eq!(with_requirements(&all, &[]).len(), all.len());
    }

    #[test]
    fn shell_profile_and_docker_config_keep_what_was_there() {
        let dir = std::env::temp_dir().join(format!("kt-cfg-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let profile = dir.join(".zprofile");
        fs::write(&profile, "export A=1").unwrap();
        for _ in 0..2 {
            ensure_shellenv(&profile, Path::new("/opt/homebrew")).unwrap();
        }
        assert_eq!(fs::read_to_string(&profile).unwrap(), "export A=1\neval \"$(/opt/homebrew/bin/brew shellenv)\"\n");

        let config = dir.join("config.json");
        fs::write(&config, r#"{"auths":{"x":{}}}"#).unwrap();
        for _ in 0..2 {
            add_plugin_dir(&config, "/p").unwrap();
        }
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        assert_eq!(v, json!({"auths":{"x":{}}, "cliPluginsExtraDirs":["/p"]}));
        fs::write(&config, "hỏng").unwrap();
        assert!(add_plugin_dir(&config, "/p").is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), "hỏng");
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

    /// Chạy `codesign` thật trên một bundle ký ad-hoc: đầu ra của nó chia giữa stdout và stderr.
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
    fn appcast_gives_the_full_download_not_a_delta() {
        let xml = r#"<item><enclosure
          url="https://a/full.dmg?x=1&amp;y=2" length="1"/><sparkle:deltas><enclosure url="https://a/delta"/></sparkle:deltas></item>"#;
        assert_eq!(appcast_url(xml).as_deref(), Some("https://a/full.dmg?x=1&y=2"));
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
    fn failed_command_reports_its_output_and_cancel_stops_it() {
        let work = std::env::temp_dir().join(format!("kt-exec-{}", std::process::id()));
        fs::create_dir_all(&work).unwrap();
        let i = Installer::default();
        let sh = |s: &str| { let mut c = Command::new("/bin/sh"); c.args(["-c", s]); c };
        let e = i.exec("x", "Thử", sh("echo vo-roi; exit 3"), &work, 10, None).unwrap_err();
        assert!(e.contains("vo-roi"), "{e}");
        i.cancel.store(true, Relaxed);
        assert!(i.exec("x", "Thử", sh("sleep 30"), &work, 60, None).unwrap_err().contains(&crate::i18n::t("stopped")));
        fs::remove_dir_all(work).unwrap();
    }
}
