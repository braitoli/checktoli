//! Chạy lệnh có sẵn của macOS, luôn kèm thời gian giới hạn.
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Out {
    pub ok: bool,
    pub stdout: String,
}

/// Tiến trình này có đang chạy qua Rosetta không.
fn translated() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        let mut v: i32 = 0;
        let mut len = size_of::<i32>();
        let r = unsafe { libc::sysctlbyname(c"sysctl.proc_translated".as_ptr(), &mut v as *mut _ as _, &mut len, std::ptr::null_mut(), 0) };
        r == 0 && v == 1
    })
}

/// `None` nếu lệnh không chạy được hoặc quá giờ. Không bao giờ coi là "đạt".
pub fn run(cmd: &str, args: &[&str], secs: u64) -> Option<Out> {
    run_with(cmd, args, secs, None)
}

/// Như `run`, thêm PATH: app mở từ Finder không có PATH của shell nên script `env node` (npm...) sẽ không chạy.
pub fn run_with(cmd: &str, args: &[&str], secs: u64, path: Option<&str>) -> Option<Out> {
    // Chạy qua Rosetta thì công cụ hệ thống con cũng bị dịch và báo sai máy
    // (dòng máy "Mac", không có tên chip): ép chúng chạy đúng kiến trúc thật.
    let mut command = if translated() {
        let mut c = Command::new("/usr/bin/arch");
        c.arg("-arm64").arg(cmd);
        c
    } else {
        Command::new(cmd)
    };
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let mut child = command
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        })
    };
    let o = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let end = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    Some(Out {
        ok: status.success(),
        stdout: o.join().unwrap_or_default(),
    })
}

pub fn stdout(cmd: &str, args: &[&str], secs: u64) -> Option<String> {
    run(cmd, args, secs).filter(|o| o.ok).map(|o| o.stdout)
}

/// Mảng kết quả của một kiểu dữ liệu `system_profiler -json`.
pub fn profiler(kind: &str) -> Option<Vec<Value>> {
    let out = stdout("/usr/sbin/system_profiler", &["-json", kind], 45)?;
    let v: Value = serde_json::from_str(&out).ok()?;
    v.get(kind)?.as_array().cloned()
}

pub fn plist_out(cmd: &str, args: &[&str]) -> Option<plist::Value> {
    let out = stdout(cmd, args, 30)?;
    plist::from_bytes(out.as_bytes()).ok()
}

pub fn now() -> String {
    stdout("/bin/date", &["+%Y-%m-%d %H:%M"], 5)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
