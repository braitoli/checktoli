//! Cửa sổ kiểm tra (WKWebView). Trang nằm trong app, không mở cổng mạng, không dùng Safari.
use crate::collect::Expect;
use crate::model::{item, verdict, Status, Status::*};
use crate::session::Session;
use crate::{stress, sys};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, WindowBuilder};
use wry::http::{Request, Response};

const BUNDLE_ID: &str = "com.braitoli.kiemtramac";
const UI: &str = include_str!("../ui/index.html");

enum Ui {
    Js(String),
    Fullscreen(bool),
    Print,
    Quit,
}

struct App {
    dir: PathBuf,
    session: Mutex<Option<Session>>,
    job: Arc<stress::Job>,
    busy: AtomicBool,
    keys: AtomicBool,
    proxy: Mutex<EventLoopProxy<Ui>>,
}

impl App {
    fn ui(&self, m: Ui) {
        let _ = self.proxy.lock().unwrap().send_event(m);
    }

    fn state(&self) -> Value {
        let manual: Vec<String> = self.session.lock().unwrap().as_ref().map(|s| {
            crate::session::pending_items(&s.expect.kind).into_iter().map(|i| i.id)
                .filter(|id| !matches!(id.as_str(), "cpu" | "gpu" | "memory" | "speed" | "dep_server")).collect()
        }).unwrap_or_default();
        let s = self.session.lock().unwrap();
        let Some(s) = s.as_ref() else { return json!({ "started": false }) };
        let (v, reasons) = verdict(&s.items);
        json!({
            "started": true, "kind": s.expect.kind, "machine": s.machine, "serial": s.serial_read,
            "items": s.items.iter().map(|i| json!({"id": i.id, "group": i.group, "title": i.title, "status": i.status,
                "label": i.status.label(), "value": i.value, "note": i.note, "critical": i.critical, "manual": manual.contains(&i.id)})).collect::<Vec<_>>(),
            "verdict": v.label(), "verdictKey": v, "reasons": reasons,
            "busy": self.busy.load(Relaxed), "log": *self.job.log.lock().unwrap(), "dir": self.dir.to_string_lossy(),
        })
    }

    fn save(&self) -> Result<PathBuf, String> {
        match self.session.lock().unwrap().as_ref() {
            Some(s) => s.save(&self.dir).map_err(|e| format!("Không ghi được vào {}: {e}", self.dir.display())),
            None => Err("chưa bắt đầu".into()),
        }
    }

    fn update(&self, f: impl FnOnce(&mut Session)) {
        if let Some(s) = self.session.lock().unwrap().as_mut() {
            f(s);
        }
        let _ = self.save();
    }

    fn handle(self: &Arc<Self>, path: &str, body: Value) -> Value {
        let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
        match path {
            "/api/state" => self.state(),
            "/api/start" => {
                let exp = Expect { kind: text("kind"), serial: text("serial"), made: text("made") };
                let s = Session::new(exp, &self.dir);
                *self.session.lock().unwrap() = Some(s);
                let _ = self.save();
                self.state()
            }
            "/api/rescan" => {
                let exp = self.session.lock().unwrap().as_ref().map(|s| s.expect.clone());
                if let (Some(exp), false) = (exp, self.busy.load(Relaxed)) {
                    let _ = self.save();
                    let s = Session::new(exp, &self.dir);
                    *self.session.lock().unwrap() = Some(s);
                    let _ = self.save();
                }
                self.state()
            }
            "/api/mark" => {
                if let Ok(st) = serde_json::from_value::<Status>(body["status"].clone()) {
                    let value = if body["value"].is_string() { text("value") } else { "người kiểm xác nhận".into() };
                    self.update(|s| s.mark(&text("id"), st, if st == NotChecked { "" } else { &value }));
                }
                self.state()
            }
            "/api/load" => {
                self.start_load(body["minutes"].as_f64().unwrap_or(10.0).clamp(0.2, 60.0));
                self.state()
            }
            "/api/cancel" => {
                self.job.cancel.store(true, Relaxed);
                self.state()
            }
            "/api/admin" => {
                self.admin_check();
                self.state()
            }
            "/api/ports" => json!(port_snapshot()),
            "/api/touchid" => touch_id(),
            "/api/keys" => {
                self.keys.store(body["on"].as_bool().unwrap_or(false), Relaxed);
                json!({})
            }
            "/api/fullscreen" => {
                self.ui(Ui::Fullscreen(body["on"].as_bool().unwrap_or(false)));
                json!({})
            }
            "/api/open" => {
                open_fixed(&text("what"));
                json!({})
            }
            "/api/report" => match self.save() {
                Ok(p) => {
                    let _ = sys::run("/usr/bin/open", &["-R", &p.to_string_lossy()], 10);
                    json!({ "path": p.to_string_lossy() })
                }
                Err(e) => json!({ "error": e }),
            },
            "/api/reporthtml" => json!({ "html": self.session.lock().unwrap().as_ref().map(|s| s.html()) }),
            "/api/print" => {
                self.ui(Ui::Print);
                json!({})
            }
            "/api/quit" => {
                self.job.cancel.store(true, Relaxed);
                let _ = self.save();
                self.ui(Ui::Quit);
                json!({})
            }
            _ => json!({ "error": "không rõ" }),
        }
    }

    fn start_load(self: &Arc<Self>, minutes: f64) {
        let Some(kind) = self.session.lock().unwrap().as_ref().map(|s| s.expect.kind.clone()) else { return };
        if self.busy.swap(true, Relaxed) {
            return;
        }
        self.job.cancel.store(false, Relaxed);
        let app = self.clone();
        std::thread::spawn(move || {
            // Giữ máy thức trong lúc đo; caffeinate tự thoát khi app thoát.
            let awake = std::process::Command::new("/usr/bin/caffeinate").args(["-dims", "-w", &std::process::id().to_string()]).spawn();
            for step in 0..3 {
                if app.job.cancel.load(Relaxed) {
                    break;
                }
                let items = match step {
                    0 => stress::disk_speed(&app.job, 1024),
                    1 => stress::memory(&app.job, 64.0),
                    _ => stress::cpu_gpu(&app.job, minutes, kind == "air"),
                };
                // Không ghi đè kết quả đã đo bằng "chưa kiểm" khi bấm dừng.
                app.update(|s| items.into_iter().filter(|i| i.status != NotChecked || !app.job.cancel.load(Relaxed)).for_each(|i| s.put(i)));
            }
            if let Ok(mut c) = awake {
                let _ = c.kill();
                let _ = c.wait();
            }
            *app.job.log.lock().unwrap() = if app.job.cancel.load(Relaxed) { "Đã dừng".into() } else { "Đã chạy xong".into() };
            app.busy.store(false, Relaxed);
        });
    }

    /// Một lần hỏi mật khẩu admin (hộp thoại của macOS), chỉ chạy lệnh đọc.
    fn admin_check(&self) {
        let script = "do shell script \"/usr/bin/profiles show -type enrollment 2>&1; echo ----; /bin/ls /Library/Logs/DiagnosticReports /Library/Logs/DiagnosticReports/Retired 2>/dev/null; true\" with administrator privileges";
        let out = sys::run("/usr/bin/osascript", &["-e", script], 240);
        let Some(out) = out.filter(|o| o.ok) else { return };
        let text = out.stdout.replace('\r', "\n");
        let (enroll, logs) = text.split_once("----").unwrap_or((&text, ""));
        let dep = dep_status(enroll);
        let first: String = enroll.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect::<Vec<_>>().join(" ");
        let panics: Vec<&str> = logs.lines().filter(|l| crate::collect::is_panic(l.trim())).collect();
        self.update(|s| {
            s.mark("dep_server", dep, &first.chars().take(160).collect::<String>());
            if !panics.is_empty() {
                s.put(item("6. Lịch sử lỗi", "panics", "Kernel panic / GPU restart", if panics.len() >= 3 { Fail } else { Warn },
                    format!("{} file: {}", panics.len(), panics.iter().take(5).copied().collect::<Vec<_>>().join(", ")), "Đọc bằng quyền admin."));
            }
        });
    }
}

/// Đọc kết quả `profiles show -type enrollment`. Không nhận ra thì để "chưa kiểm".
pub fn dep_status(out: &str) -> Status {
    if ["OrganizationName", "ConfigurationURL", "ConfigurationWebURL"].iter().any(|k| out.contains(k)) {
        Fail
    } else if out.contains("not DEP enabled") || (out.contains("Device Enrollment configuration:") && out.contains("(null)")) {
        Pass
    } else {
        NotChecked
    }
}

/// Những gì đang cắm: trang so hai lần chụp để biết cổng vừa thử có nhận hay không.
fn port_snapshot() -> Vec<String> {
    let mut v = Vec::new();
    if let Some(list) = sys::plist_out("/usr/sbin/ioreg", &["-a", "-r", "-c", "IOUSBHostDevice", "-l"]).and_then(|p| p.into_array()) {
        for d in list.iter().filter_map(|d| d.as_dictionary()) {
            let loc = d.get("locationID").and_then(|x| x.as_unsigned_integer()).unwrap_or(0);
            let name = d.get("USB Product Name").and_then(|x| x.as_string()).unwrap_or("thiết bị USB");
            v.push(format!("USB (cổng {:02x}): {name}", loc >> 24));
        }
    }
    for bus in sys::profiler("SPThunderboltDataType").unwrap_or_default() {
        let r = &bus["receptacle_1_tag"];
        if r["receptacle_status_key"].as_str().is_some_and(|s| s != "receptacle_no_devices_connected") {
            v.push(format!("Thunderbolt cổng {}", r["receptacle_id_key"].as_str().unwrap_or("?")));
        }
    }
    for gpu in sys::profiler("SPDisplaysDataType").unwrap_or_default() {
        for d in gpu["spdisplays_ndrvs"].as_array().into_iter().flatten() {
            if d["spdisplays_connection_type"] != "spdisplays_internal" {
                v.push(format!("Màn hình ngoài: {}", d["_name"].as_str().unwrap_or("?")));
            }
        }
    }
    for dev in sys::profiler("SPAudioDataType").unwrap_or_default() {
        for d in dev["_items"].as_array().into_iter().flatten() {
            let builtin = d["coreaudio_device_transport"] == "coreaudio_device_type_builtin";
            v.push(format!("{}: {}", if builtin { "Âm thanh trong máy" } else { "Âm thanh ngoài" }, d["_name"].as_str().unwrap_or("?")));
        }
    }
    if let Some(out) = sys::stdout("/sbin/ifconfig", &[], 10) {
        let mut name = "";
        for l in out.lines() {
            if !l.starts_with('\t') {
                name = l.split(':').next().unwrap_or("");
            } else if name.starts_with("en") && l.trim() == "status: active" {
                v.push(format!("Mạng đang nối: {name}"));
            }
        }
    }
    if sys::stdout("/usr/sbin/ioreg", &["-r", "-c", "AppleSmartBattery"], 10).is_some_and(|s| s.contains("\"ExternalConnected\" = Yes")) {
        v.push("Đang cấp nguồn".into());
    }
    v
}

fn touch_id() -> Value {
    use objc2_local_authentication::{LAContext, LAPolicy};
    let policy = LAPolicy::DeviceOwnerAuthenticationWithBiometrics;
    let ctx = unsafe { LAContext::new() };
    if let Err(e) = unsafe { ctx.canEvaluatePolicy_error(policy) } {
        return json!({ "ok": false, "message": format!("Không thử được (mã {}): {}", e.code(), e.localizedDescription()) });
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let reply = block2::RcBlock::new(move |ok: objc2::runtime::Bool, _e: *mut objc2_foundation::NSError| {
        let _ = tx.send(ok.as_bool());
    });
    let reason = objc2_foundation::NSString::from_str("kiểm tra cảm biến Touch ID");
    unsafe { ctx.evaluatePolicy_localizedReason_reply(policy, &reason, &reply) };
    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(true) => json!({ "ok": true, "message": "Touch ID nhận vân tay" }),
        Ok(false) => json!({ "ok": false, "message": "Không nhận hoặc đã hủy" }),
        Err(_) => json!({ "ok": false, "message": "Hết giờ" }),
    }
}

/// Chỉ mở đúng các đích cố định này.
fn open_fixed(what: &str) {
    let url = match what {
        "coverage" => "https://checkcoverage.apple.com/",
        "about" => "x-apple.systempreferences:com.apple.SystemProfiler.AboutExtension",
        "account" => "x-apple.systempreferences:com.apple.systempreferences.AppleIDSettings",
        "touchid" => "x-apple.systempreferences:com.apple.Touch-ID-Settings.extension",
        _ => return,
    };
    let _ = sys::run("/usr/bin/open", &[url], 10);
}

/// Sau khi app thoát: thu hồi quyền camera/micro và xóa dữ liệu macOS tạo cho app.
fn cleanup_after_exit() {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return;
    }
    let script = format!(
        "sleep 2; /usr/bin/tccutil reset All {id}; /usr/bin/defaults delete {id}; \
         cd \"$HOME/Library\" && /bin/rm -rf \"WebKit/{id}\" \"Caches/{id}\" \"HTTPStorages/{id}\" \"HTTPStorages/{id}.binarycookies\" \
         \"Saved Application State/{id}.savedState\" \"Preferences/{id}.plist\"; \
         for k in DARWIN_USER_TEMP_DIR DARWIN_USER_CACHE_DIR; do d=$(/usr/bin/getconf $k); \
         [ -n \"$d\" ] && /bin/rm -rf \"$d\"/{id} \"$d\"/*+{id}; done",
        id = BUNDLE_ID
    );
    let _ = std::process::Command::new("/bin/sh").args(["-c", &script])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

pub fn run(dir: PathBuf) {
    let event_loop = EventLoopBuilder::<Ui>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Kiểm tra Mac cũ")
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 760.0))
        .build(&event_loop)
        .expect("không tạo được cửa sổ");
    let app = Arc::new(App {
        dir,
        session: Mutex::new(None),
        job: Arc::default(),
        busy: AtomicBool::new(false),
        keys: AtomicBool::new(false),
        proxy: Mutex::new(event_loop.create_proxy()),
    });

    let handler = app.clone();
    let webview = wry::WebViewBuilder::new()
        .with_incognito(true)
        .with_autoplay(true)
        .with_asynchronous_custom_protocol("app".into(), move |_, req: Request<Vec<u8>>, responder| {
            let app = handler.clone();
            std::thread::spawn(move || {
                let path = req.uri().path().to_string();
                let (mime, body) = if path.starts_with("/api/") {
                    let input = serde_json::from_slice(req.body()).unwrap_or(Value::Null);
                    ("application/json", app.handle(&path, input).to_string().into_bytes())
                } else {
                    ("text/html; charset=utf-8", UI.as_bytes().to_vec())
                };
                responder.respond(Response::builder().header("Content-Type", mime).body(body).unwrap());
            });
        })
        .with_url("app://localhost/")
        .build(&window)
        .expect("không tạo được webview");

    // Nhận phím và lực bấm ngay trong app (không cần quyền Accessibility).
    let keys = app.clone();
    let monitor = block2::RcBlock::new(move |ev: NonNull<NSEvent>| -> *mut NSEvent {
        let e = unsafe { ev.as_ref() };
        let kind = e.r#type();
        if kind == NSEventType::Pressure {
            if e.stage() >= 2 {
                keys.ui(Ui::Js("window.onForce&&onForce()".into()));
            }
        } else if keys.keys.load(Relaxed) {
            if kind == NSEventType::KeyDown || kind == NSEventType::FlagsChanged {
                keys.ui(Ui::Js(format!("window.onNativeKey&&onNativeKey({})", e.keyCode())));
            }
            // Nuốt phím khi đang thử bàn phím để Command-Q, Command-W không đóng app.
            if kind != NSEventType::FlagsChanged {
                return std::ptr::null_mut();
            }
        }
        ev.as_ptr()
    });
    let mask = NSEventMask::KeyDown | NSEventMask::KeyUp | NSEventMask::FlagsChanged | NSEventMask::Pressure;
    let _monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &monitor) };

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let mut quit = false;
        match event {
            Event::UserEvent(Ui::Js(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(Ui::Fullscreen(on)) => window.set_fullscreen(on.then_some(Fullscreen::Borderless(None))),
            Event::UserEvent(Ui::Print) => {
                let _ = webview.print();
            }
            Event::UserEvent(Ui::Quit) => quit = true,
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                app.job.cancel.store(true, Relaxed);
                let _ = app.save();
                quit = true;
            }
            _ => {}
        }
        if quit {
            cleanup_after_exit();
            *flow = ControlFlow::Exit;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dep_output() {
        assert_eq!(dep_status("Device Enrollment configuration:\n{\n OrganizationName = \"X\";\n}"), Fail);
        assert_eq!(dep_status("Error fetching Device Enrollment configuration: Client is not DEP enabled."), Pass);
        assert_eq!(dep_status("Device Enrollment configuration:\n(null)"), Pass);
        assert_eq!(dep_status("Error: could not connect"), NotChecked);
    }
}
