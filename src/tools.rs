//! Gói công cụ: đọc định nghĩa trong `packs/*.json`, kiểm từng công cụ và cài cái còn thiếu.
//! Không bao giờ cài lại cái đang lành, và chỉ báo "đã cài" sau khi kiểm lại thấy thật.
use crate::sys;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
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
}

#[derive(Clone, Debug, Deserialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub app: Option<String>,
    pub cli: Option<String>,
    /// TeamIdentifier chữ ký Apple phải khớp
    pub team: Option<String>,
    /// Lệnh nằm trong app (đường dẫn tính từ gốc .app), cũng phải chạy được mới tính là đã cài.
    pub app_cli: Option<String>,
    /// Tạo lối tắt `app_cli` trong ~/.local/bin sau khi cài.
    #[serde(default)]
    pub link: bool,
    /// Việc người dùng còn phải làm sau khi cài (cấp quyền...).
    pub note: Option<String>,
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
    home().join("Library/Logs/KiemTraMac/install.log")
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

fn path_env() -> String {
    let mut p: Vec<String> = bin_dirs().iter().map(|d| d.display().to_string()).collect();
    p.push("/usr/bin:/bin:/usr/sbin:/sbin".into());
    p.join(":")
}

fn app_dirs() -> Vec<PathBuf> {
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

fn check_app(app: &Path, team: Option<&str>) -> Check {
    let info = plist::Value::from_file(app.join("Contents/Info.plist")).ok().and_then(|v| v.into_dictionary());
    let get = |k: &str| info.as_ref().and_then(|d| d.get(k)).and_then(|v| v.as_string()).unwrap_or_default().to_string();
    let version = get("CFBundleShortVersionString");
    let broken = |why: String| Check { state: State::Broken, version: version.clone(), detail: why };
    if info.is_none() || !executable(app, &get("CFBundleExecutable")).is_file() {
        return broken("thiếu file chạy trong app".into());
    }
    if !ran_ok("/usr/bin/codesign", &["--verify"], app) {
        return broken("chữ ký hỏng: app thiếu hoặc bị sửa file".into());
    }
    if let Some(want) = team {
        let got = team_of(app).unwrap_or_default();
        if got != want {
            return broken(format!("chữ ký không đúng nhà phát hành ({got})"));
        }
    }
    Check { state: State::Installed, version, detail: app.display().to_string() }
}

pub fn check(t: &Tool) -> Check {
    let missing = Check { state: State::Missing, version: String::new(), detail: String::new() };
    let app = t.app.as_ref().and_then(|a| app_dirs().iter().map(|d| d.join(a)).find(|p| p.exists()));
    if let Some(app) = app {
        let found = check_app(&app, t.team.as_deref());
        let Some(inside) = t.app_cli.as_ref().filter(|_| found.state == State::Installed) else { return found };
        let bin = app.join(inside).display().to_string();
        return match sys::run(&bin, &["--version"], 30) {
            Some(o) if o.ok => found,
            _ => Check { state: State::Broken, detail: format!("lệnh {inside} trong app không chạy được"), ..found },
        };
    }
    let Some(cli) = &t.cli else { return missing };
    let Some(bin) = bin_dirs().iter().map(|d| d.join(cli)).find(|p| p.symlink_metadata().is_ok()) else { return missing };
    let shown = bin.display().to_string();
    match sys::run(&shown, &["--version"], 30) {
        Some(o) if o.ok => Check { state: State::Installed, version: o.stdout.lines().next().unwrap_or_default().trim().to_string(), detail: shown },
        _ => Check { state: State::Broken, version: String::new(), detail: format!("{shown} --version không chạy được") },
    }
}

/// Kiểm cả gói song song vì `codesign` trên app lớn khá chậm.
pub fn check_all(tools: &[Tool]) -> Vec<Check> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = tools.iter().map(|t| s.spawn(move || check(t))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(Check { state: State::Broken, version: String::new(), detail: "lỗi khi kiểm".into() })).collect()
    })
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
            return Err(format!("app cần macOS {min} trở lên, máy đang chạy macOS {os_major}"));
        }
    }
    if cfg!(target_arch = "x86_64") {
        let exe = executable(app, &get("CFBundleExecutable")).display().to_string();
        let archs = sys::stdout("/usr/bin/lipo", &["-archs", &exe], 30).unwrap_or_default();
        if !archs.is_empty() && !archs.contains("x86_64") {
            return Err("app này chỉ có bản cho Apple Silicon, không chạy được trên Mac Intel".into());
        }
    }
    Ok(())
}

/// Lối tắt dòng lệnh; đã có sẵn thứ gì ở đó thì để nguyên.
fn link_cli(target: &Path, dir: &Path) {
    let Some(name) = target.file_name() else { return };
    let link = dir.join(name);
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
            return Err(format!("cần macOS {min} trở lên"));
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
    let url = src["url"].as_str().ok_or("danh mục không có địa chỉ tải")?.to_string();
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
            let _ = std::io::Write::write_all(&mut f, format!("[{}] {text}\n", sys::now()).as_bytes());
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
                    self.note(&format!("{id}: đầu ra của \"{what}\":\n{}", lines[lines.len().saturating_sub(100)..].join("\n")));
                    return Err(format!("{what} lỗi ({s}): {}", tail()));
                }
                Ok(None) if Instant::now() < end && !self.cancel.load(Relaxed) => {}
                _ => {
                    unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
                    let _ = child.wait();
                    return Err(format!("{what}: {}", if self.cancel.load(Relaxed) { "đã dừng" } else { "quá giờ" }));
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
            return Err(format!("địa chỉ tải không phải HTTPS: {url}"));
        }
        let mut c = Command::new("/usr/bin/curl");
        c.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "20", "-o"]).arg(to).arg(url);
        self.exec(id, "Đang tải", c, work, 3600, Some(to))
    }

    /// Tải DMG/ZIP, kiểm mã và chữ ký rồi mới chép vào /Applications.
    fn install_app(&self, t: &Tool, url: &str, sha: Option<&str>, os_major: u32, work: &Path) -> Result<(), String> {
        let app = t.app.as_deref().ok_or("định nghĩa gói thiếu tên app")?;
        let file = work.join("download");
        self.download(&t.id, url, &file, work)?;
        if let Some(want) = sha {
            let got = sys::stdout("/usr/bin/shasum", &["-a", "256", &file.display().to_string()], 600).unwrap_or_default();
            if got.split_whitespace().next() != Some(want) {
                return Err("sha256 của file tải về không khớp".into());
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
            self.exec(&t.id, "Đang giải nén", c, work, 900, None)?;
            out
        } else {
            // `yes` qua được DMG có màn hình đồng ý điều khoản.
            let mut c = Command::new("/bin/sh");
            c.args(["-c", "/usr/bin/yes | PAGER=/bin/cat /usr/bin/hdiutil attach -nobrowse -readonly -mountpoint \"$1\" \"$0\""]).arg(&file).arg(&mount);
            self.exec(&t.id, "Đang mở DMG", c, work, 900, None)?;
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
            return Err(format!("file tải về không chứa {app}"));
        }
        let dir = PathBuf::from("/Applications");
        // Chép vào thư mục ẩn nhưng giữ nguyên tên app: đổi tên bundle làm `codesign` báo Muse "not signed at all".
        let staging = dir.join(format!(".kiemtramac-{}", std::process::id()));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).map_err(|e| format!("không ghi được vào /Applications: {e}"))?;
        let staged = staging.join(app);
        let mut c = Command::new("/usr/bin/ditto");
        c.arg(source).arg(&staged);
        let done = self.exec(&t.id, "Đang chép vào Applications", c, work, 900, None).and_then(|()| {
            self.set(&t.id, "running", "Đang kiểm chữ ký…");
            fits_this_mac(&staged, os_major)?;
            // Không dùng `--strict`: nó loại cả app đã công chứng chỉ vì còn thuộc tính Finder trong DMG (ego lite).
            if !ran_ok("/usr/bin/codesign", &["--verify", "--deep"], &staged) {
                return Err("chữ ký của app không hợp lệ".into());
            }
            if !ran_ok("/usr/sbin/spctl", &["--assess", "--type", "execute"], &staged) {
                return Err("Gatekeeper từ chối app này (chưa được Apple công chứng)".into());
            }
            let got = team_of(&staged).unwrap_or_default();
            if t.team.as_deref().is_some_and(|w| w != got) {
                return Err(format!("chữ ký không đúng nhà phát hành ({got})"));
            }
            let dest = dir.join(app);
            if dest.exists() {
                // Chỉ tới đây khi bản cũ bị lỗi: chuyển vào Thùng rác để lấy lại được.
                let old = home().join(".Trash").join(format!("{}-{app}", std::process::id()));
                fs::rename(&dest, old).map_err(|e| format!("không chuyển được bản cũ vào Thùng rác: {e}"))?;
            }
            fs::rename(&staged, &dest).map_err(|e| format!("không ghi được vào /Applications: {e}"))
        });
        let _ = fs::remove_dir_all(&staging);
        done
    }

    fn install_one(&self, t: &Tool, os_major: u32, work: &Path) -> Result<(), String> {
        let intel = cfg!(target_arch = "x86_64");
        match &t.install {
            Install::Cask { token } => {
                if !token.chars().all(|c| c.is_ascii_alphanumeric() || "-@.".contains(c)) {
                    return Err("tên cask không hợp lệ".into());
                }
                let file = work.join("cask.json");
                self.download(&t.id, &format!("https://formulae.brew.sh/api/cask/{token}.json"), &file, work)?;
                let json = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("không đọc được danh mục tải")?;
                let (url, sha) = cask_source(&json, intel, os_major)?;
                self.install_app(t, &url, sha.as_deref(), os_major, work)?;
            }
            Install::Url { url, url_intel } => self.install_app(t, url_intel.as_ref().filter(|_| intel).unwrap_or(url), None, os_major, work)?,
            Install::Sparkle { feed } => {
                let file = work.join("appcast.xml");
                self.download(&t.id, feed, &file, work)?;
                let url = appcast_url(&fs::read_to_string(&file).unwrap_or_default()).ok_or("nguồn cập nhật không có file tải")?;
                self.install_app(t, &url, None, os_major, work)?;
            }
            Install::Script { url, args } => {
                let file = work.join("install.sh");
                self.download(&t.id, url, &file, work)?;
                let mut c = Command::new("/bin/bash");
                c.arg(&file).args(args).current_dir(work);
                self.exec(&t.id, "Đang cài", c, work, 1800, None)?;
            }
            Install::AppStore { .. } => {}
        }
        if let (true, Some(app), Some(inside)) = (t.link, &t.app, &t.app_cli) {
            link_cli(&Path::new("/Applications").join(app).join(inside), &home().join(".local/bin"));
        }
        Ok(())
    }

    /// Cài lần lượt. Một mục hỏng không chặn các mục sau. `checked` báo ngay trạng thái mới của từng mục.
    pub fn run(&self, tools: &[Tool], os_major: u32, checked: &dyn Fn(&Tool, Check)) {
        for t in tools {
            self.set(&t.id, "queued", "Đang chờ");
        }
        for t in tools {
            if self.cancel.load(Relaxed) {
                self.set(&t.id, "skipped", "Đã dừng");
                continue;
            }
            self.set(&t.id, "running", "Đang kiểm…");
            if check(t).state == State::Installed {
                self.set(&t.id, "skipped", "Đã cài — bỏ qua");
                continue;
            }
            if let Install::AppStore { id } = &t.install {
                let msg = match app_store_signed_in() {
                    "no" => "Cần đăng nhập Apple ID trong App Store, rồi bấm nút App Store ở dòng này.".to_string(),
                    state => {
                        let opened = open_app_store(id);
                        let hint = if state == "unknown" { " Nếu chưa đăng nhập Apple ID thì đăng nhập trong App Store trước." } else { "" };
                        if opened { format!("Đã mở App Store: bấm Nhận/Mua rồi bấm Kiểm lại.{hint}") } else { format!("Không mở được App Store.{hint}") }
                    }
                };
                self.set(&t.id, "manual", msg);
                continue;
            }
            let work = std::env::temp_dir().join(format!("kiemtramac-cai-{}-{}", std::process::id(), t.id));
            let _ = fs::remove_dir_all(&work);
            let result = fs::create_dir_all(&work).map_err(|e| e.to_string()).and_then(|()| self.install_one(t, os_major, &work));
            // Không xóa nếu DMG còn gắn, tránh đụng vào ổ đang mở.
            if !work.join("mnt").read_dir().is_ok_and(|mut d| d.next().is_some()) {
                let _ = fs::remove_dir_all(&work);
            }
            let after = check(t);
            checked(t, after.clone());
            match (result, after.state) {
                (Ok(()), State::Installed) => {
                    let todo = t.note.as_deref().map(|n| format!(". {n}")).unwrap_or_default();
                    self.set(&t.id, "done", format!("Đã cài {}{todo}", after.version));
                }
                (Ok(()), _) => self.set(&t.id, "failed", format!("Bộ cài báo xong nhưng kiểm lại không đạt. {}", after.detail)),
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
        assert_eq!(p.tools.len(), 17);
        for t in &p.tools {
            assert!(t.app.is_some() || t.cli.is_some(), "{}", t.id);
            match &t.install {
                Install::Script { url, .. } => assert!(url.starts_with("https://"), "{}", t.id),
                Install::Sparkle { feed } => assert!(feed.starts_with("https://") && t.app.is_some() && t.team.is_some(), "{}", t.id),
                Install::AppStore { id } => assert!(id.chars().all(|c| c.is_ascii_digit()), "{}", t.id),
                _ => assert!(t.app.is_some() && t.team.is_some(), "{}: app tải về phải ghim chữ ký", t.id),
            }
            assert!(t.app_cli.is_none() || t.app.is_some(), "{}", t.id);

        }
    }

    #[test]
    fn missing_and_broken_are_never_installed() {
        let tool = |app: Option<&str>, cli: Option<&str>| Tool { id: "x".into(), name: "x".into(), app: app.map(Into::into), cli: cli.map(Into::into), team: None, app_cli: None, link: false, note: None, install: Install::AppStore { id: "1".into() } };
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
        assert!(i.exec("x", "Thử", sh("sleep 30"), &work, 60, None).unwrap_err().contains("đã dừng"));
        fs::remove_dir_all(work).unwrap();
    }
}
