//! Core dispatcher for the native UI: every request is `(path, JSON) -> JSON`.
use crate::admin::{self, Secret, SessionAdmin, ADMIN_TTL};
use crate::collect::Expect;
use crate::i18n::{self, t};
use crate::model::{item, summary, Status, Status::*};
use crate::session::Session;
use crate::{accessories, fixtures, k, models, ready, setup, shellpath, stress, sys, tools, tr};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

const BUNDLE_ID: &str = "com.braitoli.checktoli";
/// Kept beside the reports: macOS preferences are wiped when the app quits.
const SETTINGS: &str = "settings.json";

static SIGNAL_PIPE_WRITE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_termination_signal(sig: libc::c_int) {
    let fd = SIGNAL_PIPE_WRITE.load(Relaxed);
    if fd >= 0 {
        let byte = [sig as u8];
        let _ = unsafe { libc::write(fd, byte.as_ptr() as *const _, 1) };
    }
}

fn install_signal_cleanup_once() {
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
        SIGNAL_PIPE_WRITE.store(fds[1], Relaxed);
        let read_fd = fds[0];
        std::thread::spawn(move || {
            let mut buf = [0u8; 1];
            if unsafe { libc::read(read_fd, buf.as_mut_ptr() as *mut _, 1) } == 1 {
                tools::emergency_cleanup();
                let sig = buf[0] as libc::c_int;
                unsafe {
                    libc::signal(sig, libc::SIG_DFL);
                    libc::raise(sig);
                }
            }
        });
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            unsafe {
                libc::signal(sig, on_termination_signal as *const () as libc::sighandler_t);
            }
        }
    });
}

struct BusyGuard<'a>(&'a AtomicBool);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

pub struct App {
    dir: PathBuf,
    session: Mutex<Option<Session>>,
    job: Arc<stress::Job>,
    busy: AtomicBool,
    /// Current hardware scan step shown in the progress view.
    step: Mutex<String>,
    installer: tools::Installer,
    /// Cached pack check results so progress polling does not re-run `codesign` every second.
    checked: Mutex<(String, Vec<tools::Check>, &'static str)>,
    /// Verified administrator password with in-memory TTL and attempt capping.
    admin: Mutex<SessionAdmin>,
    accessories: Arc<accessories::AccessoryState>,
}

impl App {
    pub fn new(dir: PathBuf) -> Arc<App> {
        install_signal_cleanup_once();
        tools::sweep_stale_artifacts();
        // English unless chosen before; the environment variable is for automated runs.
        let saved = std::fs::read(dir.join(SETTINGS)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(code) = std::env::var("CHECKTOLI_LANG").ok().or_else(|| saved?["language"].as_str().map(String::from)) {
            i18n::set_lang(&code);
        }
        Arc::new(App {
            dir,
            session: Mutex::new(None),
            job: Arc::default(),
            busy: AtomicBool::new(false),
            step: Mutex::default(),
            installer: tools::Installer::with_log(tools::log_path()),
            checked: Mutex::default(),
            admin: Mutex::default(),
            accessories: Arc::default(),
        })
    }

    fn state(&self) -> Value {
        let s = self.session.lock().unwrap();
        let Some(s) = s.as_ref() else { return json!({ "started": false }) };
        let manual: Vec<String> = crate::session::pending_items(&s.caps).into_iter().map(|i| i.id)
            .filter(|id| !matches!(id.as_str(), "cpu" | "gpu" | "fan" | "memory" | "speed" | "dep_server")).collect();
        let (v, reasons) = summary(&s.items);
        json!({
            "started": true, "machine": s.machine, "serial": s.serial_read, "checkedAt": s.checked_at, "caps": s.caps, "expect": s.expect,
            "items": s.items.iter().map(|i| json!({"id": i.id, "group": i.group, "title": i.title, "status": i.status,
                "label": i.status.label(), "value": i.value, "note": Session::note_of(i), "hint": i.note, "critical": i.critical, "manual": manual.contains(&i.id),
                "byHand": i.value == t(crate::session::BY_HAND_NA)})).collect::<Vec<_>>(),
            "verdict": v.label_for(s.expect.new_mac == "1"), "newMac": s.expect.new_mac == "1", "verdictKey": v, "reasons": reasons,
            "advisory": crate::session::advisory(&s.items, s.expect.new_mac == "1"),
            "busy": self.busy.load(Relaxed), "log": *self.job.log.lock().unwrap(), "dir": self.dir.to_string_lossy(),
        })
    }

    fn save(&self) -> Result<PathBuf, String> {
        match self.session.lock().unwrap().as_ref() {
            Some(s) => s.save(&self.dir).map_err(|e| tr!("Cannot write to {0}: {1}", self.dir.display(), e)),
            None => Err(t("not started yet")),
        }
    }

    fn update(&self, f: impl FnOnce(&mut Session)) {
        if let Some(s) = self.session.lock().unwrap().as_mut() {
            f(s);
        }
        let _ = self.save();
    }

    fn scan(&self, exp: Expect, touch_id: bool, fixture: &str) {
        let step = |s: &str| *self.step.lock().unwrap() = s.to_string();
        let s = match fixtures::raw(fixture) {
            Some(raw) => {
                let mut s = Session::from_raw(raw, exp, &self.dir);
                s.machine = tr!("SIMULATED DATA · {0}", s.machine);
                s
            }
            None => Session::new(exp, &self.dir, touch_id, &step),
        };
        *self.session.lock().unwrap() = Some(s);
        let _ = self.save();
        step("");
    }

    /// Fast hardware identification for the opening screen.
    fn detect(&self, fixture: &str) -> Value {
        let raw = fixtures::raw(fixture);
        let hw = match &raw {
            Some(r) => r.hardware.clone(),
            None => sys::profiler("SPHardwareDataType").and_then(|v| v.into_iter().next()),
        };
        let get = |k: &str| hw.as_ref().and_then(|h| h[k].as_str()).unwrap_or_default().to_string();
        let bytes = match &raw {
            Some(r) => r.disk_bytes,
            None => sys::plist_out("/usr/sbin/diskutil", &["info", "-plist", "/"]).and_then(|p| p.into_dictionary())
                .and_then(|d| d.get("APFSContainerSize").or_else(|| d.get("TotalSize")).and_then(|v| v.as_unsigned_integer())),
        };
        let chip = if get("chip_type").is_empty() { get("cpu_type") } else { get("chip_type") };
        let generation = match &raw {
            Some(r) => r.caps.generation.clone(),
            None => models::marketing_name(&get("machine_model"), get("chip_type").starts_with("Apple")).unwrap_or_default(),
        };
        let os = match &raw {
            Some(r) => r.os_version.clone(),
            None => sys::stdout("/usr/bin/sw_vers", &["-productVersion"], 10).map(|s| s.trim().into()),
        };
        let serial = if get("serial_number").is_empty() { "unknown".into() } else { get("serial_number") };
        let caps = models::caps(&models::Detected { hardware: hw.as_ref(), ibridge: None, touch_id: false, tb_ports: 0, generation: None });
        let saved = crate::session::saved_expect(&self.dir, &caps, &serial);
        json!({ "saved": saved, "family": get("machine_name"), "generation": generation, "model": get("machine_model"), "chip": chip,
            "ram": get("physical_memory"), "serial": get("serial_number"), "os": os.unwrap_or_default(),
            "diskGb": bytes.map(crate::collect::nominal_gb) })
    }

    /// Pack list and per-tool status. `fresh` re-checks the Mac unless an operation is currently running.
    fn tool_state(&self, pack_id: &str, fresh: bool) -> Value {
        self.refresh_tools(pack_id, fresh && !self.installer.busy.load(Relaxed))
    }

    fn refresh_tools(&self, pack_id: &str, force_check: bool) -> Value {
        let packs = tools::packs();
        let Some(pack) = packs.iter().find(|p| p.id == pack_id).or_else(|| packs.first()) else {
            return json!({ "packs": [], "pack": "", "tools": [], "appStore": "unknown", "busy": false, "cancelling": false });
        };
        if force_check || self.checked.lock().unwrap().0 != pack.id {
            let mut checks = tools::check_all(&pack.tools);
            let file = self.confirmations();
            std::thread::scope(|s| {
                for (t, c) in pack.tools.iter().zip(&mut checks) {
                    let file = &file;
                    s.spawn(move || c.left = ready::left(t, c, file));
                }
            });
            *self.checked.lock().unwrap() = (pack.id.clone(), checks, tools::app_store_signed_in());
        }
        let checked = self.checked.lock().unwrap();
        let steps = self.installer.steps.lock().unwrap();
        let busy = self.installer.busy.load(Relaxed);
        json!({
            "packs": packs.iter().map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>(),
            "pack": pack.id,
            "tools": pack.tools.iter().zip(&checked.1).map(|(t, c)| json!({"id": t.id, "name": t.name, "state": c.state, "version": c.version,
                "detail": c.detail, "onPath": c.on_path, "left": c.left, "note": t.note.as_deref().map(i18n::t), "appStore": matches!(t.install, tools::Install::AppStore { .. }),
                "phase": steps.get(&t.id).map(|s| s.phase), "message": steps.get(&t.id).map(|s| s.message.as_str())})).collect::<Vec<_>>(),
            "appStore": checked.2,
            "busy": busy,
            "cancelling": busy && self.installer.cancel.load(Relaxed),
        })
    }

    fn reusable_admin(&self) -> Option<Arc<Secret>> {
        self.admin.lock().unwrap().usable_with(ADMIN_TTL, admin::verify)
    }

    /// `ids` empty = whole pack. Healthy installed tools are skipped automatically.
    fn start_install(self: &Arc<Self>, pack_id: &str, ids: Vec<String>, skip_admin: bool) {
        let Some(pack) = tools::packs().into_iter().find(|p| p.id == pack_id) else { return };
        let secret = if skip_admin {
            self.admin.lock().unwrap().invalidate();
            None
        } else {
            self.reusable_admin()
        };
        if self.installer.busy.swap(true, Relaxed) {
            return;
        }
        self.installer.cancel.store(false, Relaxed);
        self.installer.steps.lock().unwrap().clear();
        let app = self.clone();
        std::thread::spawn(move || {
            let _busy_guard = BusyGuard(&app.installer.busy);
            let os = sys::stdout("/usr/bin/sw_vers", &["-productVersion"], 10).and_then(|v| v.split('.').next()?.trim().parse().ok()).unwrap_or(0);
            let chosen = tools::with_requirements(&pack.tools, &ids);
            let awake = std::process::Command::new("/usr/bin/caffeinate").args(["-ims", "-w", &std::process::id().to_string()]).spawn();
            let file = app.confirmations();
            let auth_failed = app.installer.run(&chosen, os, secret, &|t, mut check| {
                check.left = ready::left(t, &check, &file);
                let mut checked = app.checked.lock().unwrap();
                if checked.0 == pack.id {
                    if let Some(i) = pack.tools.iter().position(|x| x.id == t.id) {
                        checked.1[i] = check;
                    }
                }
            });
            if auth_failed {
                app.admin.lock().unwrap().invalidate();
            }
            if let Ok(mut c) = awake {
                let _ = c.kill();
                let _ = c.wait();
            }
            app.refresh_tools(&pack.id, true);
        });
    }

    fn start_uninstall(self: &Arc<Self>, pack_id: &str, id: String) {
        let Some(pack) = tools::packs().into_iter().find(|p| p.id == pack_id) else { return };
        let Some(tool) = pack.tools.iter().find(|t| t.id == id).cloned() else { return };
        let secret = self.reusable_admin();
        if self.installer.busy.swap(true, Relaxed) {
            return;
        }
        self.installer.cancel.store(false, Relaxed);
        self.installer.steps.lock().unwrap().remove(&tool.id);
        let app = self.clone();
        std::thread::spawn(move || {
            let _busy_guard = BusyGuard(&app.installer.busy);
            let awake = std::process::Command::new("/usr/bin/caffeinate").args(["-ims", "-w", &std::process::id().to_string()]).spawn();
            let file = app.confirmations();
            let (removed, auth_failed) = app.installer.run_uninstall(&pack.tools, &tool, secret, &|t, mut check| {
                check.left = ready::left(t, &check, &file);
                let mut checked = app.checked.lock().unwrap();
                if checked.0 == pack.id {
                    if let Some(i) = pack.tools.iter().position(|x| x.id == t.id) {
                        checked.1[i] = check;
                    }
                }
            });
            if removed {
                ready::clear_confirmed_for_tool(&file, &tool.id);
            }
            if auth_failed {
                app.admin.lock().unwrap().invalidate();
            }
            if let Ok(mut c) = awake {
                let _ = c.kill();
                let _ = c.wait();
            }
            app.refresh_tools(&pack.id, true);
        });
    }

    fn confirmations(&self) -> PathBuf {
        ready::support_dir().join("confirmed.json")
    }

    /// Prompts when requested install tools need sudo and no valid in-memory password is available.
    fn needs_password_for_install(&self, pack_id: &str, ids: &[String]) -> Option<Value> {
        if self.installer.busy.load(Relaxed) || self.reusable_admin().is_some() {
            return None;
        }
        let pack = tools::packs().into_iter().find(|p| p.id == pack_id)?;
        let chosen = tools::with_requirements(&pack.tools, ids);
        let blocked = tools::blocked_without_admin(&chosen);
        if blocked.is_empty() {
            return None;
        }
        let blocked_ids: Vec<&str> = blocked.iter().map(|t| t.id.as_str()).collect();
        let can_skip = chosen.iter().any(|t| !blocked_ids.contains(&t.id.as_str()) && tools::check(t).state != tools::State::Installed);
        let names: Vec<String> = blocked.iter().map(|t| t.name.clone()).collect();
        self.admin.lock().unwrap().begin_prompt();
        Some(json!({ "mode": "install", "tools": names.join(", "), "isAdmin": admin::is_admin(), "canSkip": can_skip }))
    }

    fn needs_password_for_uninstall(&self, pack_id: &str, id: &str) -> Option<Value> {
        if self.installer.busy.load(Relaxed) || self.reusable_admin().is_some() {
            return None;
        }
        let pack = tools::packs().into_iter().find(|p| p.id == pack_id)?;
        let tool = pack.tools.iter().find(|t| t.id == id)?;
        if tools::check(tool).state == tools::State::Missing || !tools::uninstall_needs_admin(tool) {
            return None;
        }
        self.admin.lock().unwrap().begin_prompt();
        Some(json!({ "mode": "uninstall", "tools": tool.name, "isAdmin": admin::is_admin(), "canSkip": false }))
    }

    /// Default settings and rollback actions (`""` | `"apply"` | `"restore_dock"` | `"revert_trackpad"` | `"revoke_path"`).
    fn setup_state(&self, simulated: bool, action: &str) -> Value {
        let laptop = setup::is_laptop();
        let apps = setup::dock_apps(&tools::app_dirs());
        let backups = ready::support_dir().join("Backups");
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        let mut log: Vec<String> = Vec::new();
        if !action.is_empty() && !simulated {
            if self.installer.busy.swap(true, Relaxed) {
                log.push(t("Wait for the current operation to finish first."));
            } else {
                let _busy_guard = BusyGuard(&self.installer.busy);
                match action {
                    "apply" => {
                        if laptop {
                            log.push(if setup::enable_tap_to_click(&backups) { t("Tap to click is on") } else { t("Could not turn on tap to click") });
                        }
                        match setup::apply_dock(&backups, &apps) {
                            Ok(setup::DockChange { removed, added, backup }) => {
                                if !removed.is_empty() {
                                    log.push(tr!("Removed from the Dock: {0}", removed.join(", ")));
                                }
                                if !added.is_empty() {
                                    log.push(tr!("Added to the Dock: {0}", added.join(", ")));
                                }
                                match backup {
                                    Some(file) => log.push(tr!("The previous Dock is saved in {0}", file.display())),
                                    None => log.push(t("The Dock is already as wanted")),
                                }
                            }
                            Err(e) => log.push(e),
                        }
                    }
                    "restore_dock" => match setup::restore_dock(&backups) {
                        Ok(file) => log.push(tr!("Restored the Dock from {0}", file.display())),
                        Err(e) => log.push(e),
                    },
                    "revert_trackpad" => match setup::revert_tap_to_click(&backups) {
                        Ok(()) => log.push(t("Reverted the trackpad tap-to-click setting")),
                        Err(e) => log.push(e),
                    },
                    "revoke_path" => match shellpath::revoke_all(&home) {
                        Ok(files) if files.is_empty() => log.push(t("No Checktoli PATH entries were found")),
                        Ok(files) => {
                            let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
                            log.push(tr!("Removed Checktoli PATH entries from {0}", names.join(", ")));
                        }
                        Err(e) => log.push(tr!("Could not update shell profile: {0}", e)),
                    },
                    _ => {}
                }
            }
        }
        json!({
            "laptop": laptop,
            "tapOn": laptop && setup::tap_to_click_on(),
            "add": apps.iter().map(|a| a.name()).collect::<Vec<_>>().join(", "),
            "dockBackup": setup::has_dock_backup(&backups),
            "trackpadBackup": setup::has_trackpad_backup(&backups),
            "managedPath": shellpath::has_managed_entries(&home),
            "busy": self.installer.busy.load(Relaxed),
            "log": log,
        })
    }

    /// Runs a request and translates the reply into the current language.
    pub fn handle(self: &Arc<Self>, path: &str, body: Value) -> Value {
        let mut reply = self.route(path, body);
        i18n::render_json(&mut reply, i18n::lang());
        reply
    }

    fn set_language(&self, code: &str) {
        if !i18n::set_lang(code) {
            return;
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.dir.join(SETTINGS), json!({ "language": i18n::lang() }).to_string());
        // Re-issue the reports already written so they match the screen.
        if self.session.lock().unwrap().is_some() {
            let _ = self.save();
        }
    }

    fn route(self: &Arc<Self>, path: &str, body: Value) -> Value {
        let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
        match path {
            // Translates a token built by the interface.
            "render" => json!({ "text": text("text") }),
            "lang" => {
                self.set_language(&text("set"));
                let languages: Vec<Value> = i18n::LANGUAGES.iter().map(|(code, name)| json!({ "code": code, "name": name })).collect();
                json!({ "lang": i18n::lang(), "languages": languages })
            }
            "detect" => self.detect(&text("fixture")),
            "progress" => json!({ "step": *self.step.lock().unwrap(), "log": *self.job.log.lock().unwrap(), "busy": self.busy.load(Relaxed) }),
            "state" => self.state(),
            "start" => {
                let exp = Expect { serial: text("serial"), made: text("made"), chip: text("chip"), ram: text("ram"), ssd: text("ssd"), new_mac: text("new_mac") };
                self.scan(exp, body["touchid"].as_bool().unwrap_or(false), &text("fixture"));
                self.state()
            }
            "rescan" => {
                let exp = self.session.lock().unwrap().as_ref().map(|s| (s.expect.clone(), s.caps.touch_id));
                if let (Some((exp, touch)), false) = (exp, self.busy.load(Relaxed)) {
                    let _ = self.save();
                    self.scan(exp, touch, &text("fixture"));
                }
                self.state()
            }
            "mark" => {
                if let Ok(st) = serde_json::from_value::<Status>(body["status"].clone()) {
                    let value = if body["value"].is_string() { text("value") } else { t("confirmed by the inspector") };
                    self.update(|s| s.mark(&text("id"), st, if st == NotChecked { "" } else { &value }));
                }
                self.state()
            }
            "load" => {
                self.start_load(body["minutes"].as_f64().unwrap_or(10.0).clamp(0.2, 60.0));
                self.state()
            }
            "cancel" => {
                self.job.cancel.store(true, Relaxed);
                self.state()
            }
            "admin" => {
                self.admin_check();
                self.state()
            }
            "tools" => self.tool_state(&text("pack"), body["fresh"].as_bool().unwrap_or(false)),
            "install" => {
                let pack = text("pack");
                let ids: Vec<String> = body["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                let skip = text("adminMode") == "skip";
                if !skip {
                    if let Some(ask) = self.needs_password_for_install(&pack, &ids) {
                        let mut state = self.tool_state(&pack, false);
                        state["needAdmin"] = ask;
                        return state;
                    }
                }
                self.start_install(&pack, ids, skip);
                self.tool_state(&pack, false)
            }
            "uninstall_info" => {
                let Some(pack) = tools::packs().into_iter().find(|p| p.id == text("pack")).or_else(|| tools::packs().into_iter().next()) else {
                    return json!({ "error": t("unknown request") });
                };
                let Some(tool) = pack.tools.iter().find(|t| t.id == text("id")) else {
                    return json!({ "error": t("unknown request") });
                };
                json!(tools::uninstall_info(&pack.tools, tool))
            }
            "uninstall" => {
                let pack = text("pack");
                let id = text("id");
                if let Some(ask) = self.needs_password_for_uninstall(&pack, &id) {
                    let mut state = self.tool_state(&pack, false);
                    state["needAdmin"] = ask;
                    return state;
                }
                self.start_uninstall(&pack, id);
                self.tool_state(&pack, false)
            }
            "admin_password" => {
                if self.installer.busy.load(Relaxed) {
                    let wrong = self.admin.lock().unwrap().wrong_attempts();
                    return json!({ "ok": false, "wrong": wrong, "locked": false });
                }
                let secret = Secret::new(text("password"));
                let (ok, wrong, locked) = self.admin.lock().unwrap().submit_with(secret, admin::verify);
                json!({ "ok": ok, "wrong": wrong, "locked": locked })
            }
            "admin_forget" => {
                self.admin.lock().unwrap().invalidate();
                json!({})
            }
            "ready" | "ready_act" => {
                let tool = tools::packs().into_iter().filter(|p| p.id == text("pack")).flat_map(|p| p.tools).find(|t| t.id == text("id"));
                let Some(tool) = tool else { return json!({}) };
                let file = self.confirmations();
                // PATH repair touches the same shell profiles that install, uninstall, and settings rollback write.
                if path == "ready_act" && !(text("action") == "fix_path" && self.installer.busy.load(Relaxed)) {
                    ready::act(&tool, &text("key"), &text("action"), &file);
                }
                ready::report(&tool, &file)
            }
            "setup" => {
                let simulated = body["fixture"].as_str().is_some_and(|f| !f.is_empty());
                let mut action = text("action");
                if action.is_empty() && body["apply"].as_bool().unwrap_or(false) {
                    action = "apply".into();
                }
                self.setup_state(simulated, &action)
            }
            "install_cancel" => {
                self.installer.cancel.store(true, Relaxed);
                self.tool_state(&text("pack"), false)
            }
            "app_store" => {
                let tool = tools::packs().into_iter().filter(|p| p.id == text("pack")).flat_map(|p| p.tools).find(|t| t.id == text("id"));
                if let Some(tools::Install::AppStore { id }) = tool.map(|t| t.install) {
                    tools::open_app_store(&id);
                }
                json!({})
            }
            "ports" => json!(port_snapshot()),
            "open" => {
                open_fixed(&text("what"));
                json!({})
            }
            "report" => match self.save() {
                Ok(p) => json!({ "path": p.to_string_lossy() }),
                Err(e) => json!({ "error": e }),
            },
            "quit" => {
                self.job.cancel.store(true, Relaxed);
                self.installer.cancel.store(true, Relaxed);
                self.accessories.cancel_and_wait();
                self.admin.lock().unwrap().invalidate();
                // Wait for active installer/uninstaller to unwind cleanly, then sweep any remaining resources.
                for _ in 0..160 {
                    if !self.installer.busy.load(Relaxed) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                tools::emergency_cleanup();
                let _ = self.save();
                cleanup_after_exit();
                json!({})
            }
            _ => self.accessories.route(path, body).unwrap_or_else(|| json!({ "error": t("unknown request") })),
        }
    }

    fn start_load(self: &Arc<Self>, minutes: f64) {
        let Some((caps, nvme, spinning)) = self.session.lock().unwrap().as_ref().map(|s| {
            let has = |id: &str| s.items.iter().any(|i| i.id == id);
            (s.caps.clone(), has("critical_warning"), has("hdd"))
        }) else { return };
        if self.busy.swap(true, Relaxed) {
            return;
        }
        self.job.cancel.store(false, Relaxed);
        let app = self.clone();
        std::thread::spawn(move || {
            let awake = std::process::Command::new("/usr/bin/caffeinate").args(["-dims", "-w", &std::process::id().to_string()]).spawn();
            for step in 0..3 {
                if app.job.cancel.load(Relaxed) {
                    break;
                }
                let items = match step {
                    0 => stress::disk_speed(&app.job, 1024, &caps, nvme, spinning),
                    1 => stress::memory(&app.job, 64.0),
                    _ => stress::cpu_gpu(&app.job, minutes, &caps),
                };
                app.update(|s| items.into_iter().filter(|i| i.status != NotChecked || !app.job.cancel.load(Relaxed)).for_each(|i| s.put(i)));
            }
            if let Ok(mut c) = awake {
                let _ = c.kill();
                let _ = c.wait();
            }
            *app.job.log.lock().unwrap() = t(if app.job.cancel.load(Relaxed) { k!("Stopped") } else { k!("Finished") });
            app.busy.store(false, Relaxed);
        });
    }

    /// One-time macOS authorization prompt (read-only hardware/MDM/firmware inspection).
    fn admin_check(&self) {
        let script = format!("do shell script \"{}\" with administrator privileges", ADMIN_CHECK_SHELL_CMD);
        let out = sys::run("/usr/bin/osascript", &["-e", &script], 240);
        let Some(out) = out.filter(|o| o.ok) else { return };
        self.update(|s| apply_admin_check_output(s, &out.stdout));
    }
}

/// Read-only hardware/MDM/firmware inspection command shared by GUI (`osascript`) and CLI (`sudo -A`).
pub const ADMIN_CHECK_SHELL_CMD: &str =
    "/usr/bin/profiles show -type enrollment 2>&1; echo ----; /bin/ls /Library/Logs/DiagnosticReports /Library/Logs/DiagnosticReports/Retired 2>/dev/null; /usr/sbin/firmwarepasswd -check 2>/dev/null; true";

/// Parses the output of `ADMIN_CHECK_SHELL_CMD` and updates the inspection session in place.
pub fn apply_admin_check_output(s: &mut Session, raw_stdout: &str) {
    let text = raw_stdout.replace('\r', "\n");
    let (enroll, logs) = text.split_once("----").unwrap_or((&text, ""));
    let dep = dep_status(enroll);
    let first: String = enroll.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect::<Vec<_>>().join(" ");
    let panics: Vec<&str> = logs.lines().filter(|l| crate::collect::is_panic(l.trim())).collect();
    let firmware = logs.lines().find_map(|l| l.trim().strip_prefix("Password Enabled:")).map(str::trim).map(String::from);
    if let (Some(f), false) = (&firmware, s.caps.apple_silicon) {
        let st = if f == "Yes" { Fail } else { Pass };
        s.put(item(format!("2. {}", t("Locks")), "firmware", t("Firmware password (Intel)"), st, f.clone(), t("If it is on, the seller must remove it before you pay.")));
    }
    s.mark("dep_server", dep, &first.chars().take(160).collect::<String>());
    crate::session::preliminary_mdm(&mut s.items);
    if !panics.is_empty() {
        s.put(item(format!("6. {}", t("Error history")), "panics", t("Kernel panic / GPU restart"), if panics.len() >= 3 { Fail } else { Warn },
            tr!("{0} files: {1}", panics.len(), panics.iter().take(5).copied().collect::<Vec<_>>().join(", ")), t("Read with administrator rights.")));
    }
}

/// Parses `profiles show -type enrollment`; unrecognized output remains `NotChecked`.
pub fn dep_status(out: &str) -> Status {
    if ["OrganizationName", "ConfigurationURL", "ConfigurationWebURL"].iter().any(|k| out.contains(k)) {
        Fail
    } else if out.contains("not DEP enabled") || (out.contains("Device Enrollment configuration:") && out.contains("(null)")) {
        Pass
    } else {
        NotChecked
    }
}

/// Snapshot of currently connected port devices for diff-based port testing.
fn port_snapshot() -> Vec<Value> {
    let mut v = Vec::new();
    let port = |kind: &str, args: Vec<String>| json!({ "kind": kind, "args": args });
    if let Some(list) = sys::plist_out("/usr/sbin/ioreg", &["-a", "-r", "-c", "IOUSBHostDevice", "-l"]).and_then(|p| p.into_array()) {
        for d in list.iter().filter_map(|d| d.as_dictionary()) {
            let loc = d.get("locationID").and_then(|x| x.as_unsigned_integer()).unwrap_or(0);
            let name = d.get("USB Product Name").and_then(|x| x.as_string()).unwrap_or_default();
            v.push(port("usb", vec![format!("{:02x}", loc >> 24), name.to_string()]));
        }
    }
    for bus in sys::profiler("SPThunderboltDataType").unwrap_or_default() {
        let r = &bus["receptacle_1_tag"];
        if r["receptacle_status_key"].as_str().is_some_and(|s| s != "receptacle_no_devices_connected") {
            v.push(port("thunderbolt", vec![r["receptacle_id_key"].as_str().unwrap_or("?").into()]));
        }
    }
    for gpu in sys::profiler("SPDisplaysDataType").unwrap_or_default() {
        for d in gpu["spdisplays_ndrvs"].as_array().into_iter().flatten() {
            if d["spdisplays_connection_type"] != "spdisplays_internal" {
                v.push(port("display", vec![d["_name"].as_str().unwrap_or("?").into()]));
            }
        }
    }
    for dev in sys::profiler("SPAudioDataType").unwrap_or_default() {
        for d in dev["_items"].as_array().into_iter().flatten() {
            let builtin = d["coreaudio_device_transport"] == "coreaudio_device_type_builtin";
            let kind = if builtin { "audio" } else { "audio_external" };
            v.push(port(kind, vec![d["_name"].as_str().unwrap_or("?").into()]));
        }
    }
    if let Some(out) = sys::stdout("/sbin/ifconfig", &[], 10) {
        let mut name = "";
        for l in out.lines() {
            if !l.starts_with('\t') {
                name = l.split(':').next().unwrap_or("");
            } else if name.starts_with("en") && l.trim() == "status: active" {
                v.push(port("network", vec![name.to_string()]));
            }
        }
    }
    if sys::stdout("/usr/sbin/ioreg", &["-r", "-c", "AppleSmartBattery"], 10).is_some_and(|s| s.contains("\"ExternalConnected\" = Yes")) {
        v.push(port("power", Vec::new()));
    }
    v
}

fn open_fixed(what: &str) {
    let url = match what {
        "coverage" => "https://checkcoverage.apple.com/",
        "about" => "x-apple.systempreferences:com.apple.SystemProfiler.AboutExtension",
        "account" => "x-apple.systempreferences:com.apple.systempreferences.AppleIDSettings",
        "erase" => "x-apple.systempreferences:com.apple.Transfer-Reset-Settings.extension",
        "touchid" => "x-apple.systempreferences:com.apple.Touch-ID-Settings.extension",
        _ => return,
    };
    let _ = sys::run("/usr/bin/open", &[url], 10);
}

/// After exit: revokes temporary TCC camera/mic permissions and removes transient app caches.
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

    #[test]
    fn concurrency_guard_blocks_conflicting_operations_while_installer_is_busy() {
        let dir = std::env::temp_dir().join(format!("kt-core-busy-{}", std::process::id()));
        let app = App::new(dir.clone());
        app.installer.busy.store(true, Relaxed);

        // Password submission is rejected while busy.
        let pw = app.handle("admin_password", json!({"password": "abc"}));
        assert_eq!(pw["ok"], false);

        // Mutating setup action is blocked cleanly instead of racing on shell profiles or Dock.
        let setup = app.handle("setup", json!({"action": "revoke_path"}));
        assert_eq!(setup["busy"], true);
        assert!(!setup["log"].as_array().unwrap().is_empty());

        app.installer.busy.store(false, Relaxed);
        let _ = std::fs::remove_dir_all(dir);
    }
}
