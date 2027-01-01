//! "Is it usable?" per tool: installed, command in Terminal, permissions, sign-in and settings,
//! each with numbered steps and a button that opens the right place. macOS does not let an app
//! grant privacy permissions or read those of other apps, so those are confirmed by the user and
//! always labelled as such; nothing here edits TCC.
use crate::i18n::{self, t};
use crate::model::{Item as ScanItem, Status as ScanStatus};
use crate::tools::{self, Check, Install, State, Tool};
use crate::{k, sys, tr};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// Per Mac, outside the folder the app cleans when it quits.
pub fn support_dir() -> PathBuf {
    home().join("Library/Application Support/Checktoli")
}

fn confirmed(file: &Path) -> BTreeSet<String> {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn set_confirmed(file: &Path, id: &str, key: &str, on: bool) {
    let mut set = confirmed(file);
    let entry = format!("{id}:{key}");
    if on { set.insert(entry); } else { set.remove(&entry); }
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, serde_json::to_vec_pretty(&set).unwrap_or_default());
}

/// Clears saved manual confirmations for `id` when that tool is uninstalled.
pub fn clear_confirmed_for_tool(file: &Path, id: &str) {
    let prefix = format!("{id}:");
    let mut set = confirmed(file);
    let before = set.len();
    set.retain(|entry| !entry.starts_with(&prefix));
    if set.len() != before {
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, serde_json::to_vec_pretty(&set).unwrap_or_default());
    }
}

/// The System Settings page for each permission.
pub fn settings_url(what: &str) -> Option<&'static str> {
    Some(match what {
        "accessibility" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        "input_monitoring" => "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
        "screen_recording" => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        "camera" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera",
        "microphone" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
        "notifications" => "x-apple.systempreferences:com.apple.Notifications-Settings.extension",
        "vietnamese_input" => "x-apple.systempreferences:com.apple.Keyboard-Settings.extension",
        _ => return None,
    })
}

fn permission_name(need: &str) -> &'static str {
    match need {
        "accessibility" => k!("Accessibility"),
        "input_monitoring" => k!("Input Monitoring"),
        "screen_recording" => k!("Screen Recording"),
        "camera" => k!("Camera"),
        "microphone" => k!("Microphone"),
        _ => k!("Notifications"),
    }
}

fn action(id: impl Into<String>, label: String) -> Value {
    json!({ "id": id.into(), "label": label })
}

struct Item {
    key: String,
    title: String,
    /// "ok" (checked here) | "confirmed" (the user said so) | "missing" (checked here) | "confirm"
    status: &'static str,
    steps: Vec<String>,
    actions: Vec<Value>,
}

/// What cua-driver says about its own permissions; trusted only when its own daemon answered.
pub fn cua_permission(json: &str, need: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(json).ok()?;
    (v["source"]["attribution"] == "driver-daemon").then(|| v[need].as_bool()).flatten()
}

/// Whether one of the enabled keyboards is a built-in Vietnamese one.
pub fn has_vietnamese_keyboard(hitoolbox: &plist::Value) -> Option<bool> {
    let list = hitoolbox.as_dictionary()?.get("AppleEnabledInputSources")?.as_array()?;
    Some(list.iter().filter_map(plist::Value::as_dictionary).any(|d| {
        ["Input Mode", "KeyboardLayout Name"].iter().any(|k| d.get(k).and_then(plist::Value::as_string).is_some_and(|v| v.contains("Vietnamese")))
    }))
}

/// Some(true/false) when the app can tell by itself, None when only the user can.
fn detect(tool: &Tool, need: &str, app: Option<&Path>) -> Option<bool> {
    match need {
        "accessibility" | "screen_recording" if tool.id == "cua-driver" => {
            let bin = app?.join(tool.app_cli.as_ref()?).display().to_string();
            cua_permission(&sys::stdout(&bin, &["permissions", "status", "--json"], 20)?, need)
        }
        // Only presence is read; an API key setup has no account entry, so absence proves nothing.
        "login" if tool.id == "claude" => std::fs::read_to_string(home().join(".claude.json")).ok()?.contains("\"oauthAccount\"").then_some(true),
        "running" => {
            let inside = app?.join("Contents/MacOS/").display().to_string();
            Some(sys::run("/usr/bin/pgrep", &["-f", &inside], 10)?.ok)
        }
        "colima" => Some(sys::run_with("/opt/homebrew/bin/colima", &["status"], 30, Some(&tools::path_env())).or_else(|| sys::run_with("/usr/local/bin/colima", &["status"], 30, Some(&tools::path_env())))?.ok),
        "vietnamese_input" => has_vietnamese_keyboard(&sys::plist_out("/usr/bin/defaults", &["export", "com.apple.HIToolbox", "-"])?).map(|v| !v),
        _ => None,
    }
}

fn need_item(tool: &Tool, need: &str, app: Option<&Path>) -> Item {
    let name = tool.name.clone();
    // System Settings lists apps by their file name (CuaDriver), not by the name in our list.
    let listed = app.and_then(|a| a.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tool.name.clone());
    let found = detect(tool, need, app);
    let listed = match &tool.helper {
        Some(helper) if matches!(need, "accessibility" | "screen_recording") => helper.clone(),
        _ => listed,
    };
    let open_app = || action("open_app", tr!("Open {0}", name));
    let settings = || action(format!("settings:{need}"), t("Open System Settings"));
    let press = |label: String| tr!("Press \"{0}\".", label);
    // What the app can see itself has no "I did it" button.
    let done = || tr!("Come back here and press \"{0}\".", if found.is_some() { t("Check again") } else { t("I did it") });
    let (title, steps, actions) = match need {
        "accessibility" | "input_monitoring" | "screen_recording" => {
            let pane = t(permission_name(need));
            (tr!("{0} permission", pane), vec![
                tr!("Press \"{0}\" once, so macOS adds it to the list.", tr!("Open {0}", name)),
                tr!("Press \"{0}\". It opens Privacy & Security > {1}.", t("Open System Settings"), pane),
                tr!("Turn on the switch next to {0}. If it is not in the list, press + and choose it from Applications.", listed),
                done(),
            ], vec![open_app(), settings()])
        }
        "camera" | "microphone" => (tr!("{0} permission", t(permission_name(need))), vec![
            tr!("Open {0}, start a call or a recording, and choose Allow when macOS asks.", name),
            tr!("If you chose Don't Allow before: press \"{0}\" and turn on {1}.", t("Open System Settings"), listed),
            done(),
        ], vec![open_app(), settings()]),
        "notifications" => (tr!("{0} permission", t("Notifications")), vec![
            tr!("Press \"{0}\" once, so macOS adds it to the list.", tr!("Open {0}", name)),
            tr!("Press \"{0}\". It opens Notifications; click {1} in the list if it is not already shown.", t("Open System Settings"), listed),
            t("Turn on Allow notifications."),
            done(),
        ], vec![open_app(), settings()]),
        "login" if tool.cli.is_some() => (t("Sign in to your account"), vec![
            tr!("Press \"{0}\". It starts {1}.", t("Open Terminal"), tool.cli.clone().unwrap_or_default()),
            t("Follow the sign-in steps on screen; your browser may open."),
            done(),
        ], vec![action("terminal:login", t("Open Terminal"))]),
        "login" => (t("Sign in to your account"), vec![
            press(tr!("Open {0}", name)), tr!("Sign in with your account inside {0}.", name), done(),
        ], vec![open_app()]),
        "running" => (tr!("{0} is running", name), vec![
            press(tr!("Open {0}", name)), tr!("Press \"{0}\".", t("Check again")),
        ], vec![open_app()]),
        "colima" => (t("Virtual machine for Docker"), vec![
            tr!("Press \"{0}\". It starts the virtual machine Docker needs; the first start can take a few minutes.", t("Open Terminal")),
            tr!("When Terminal says it is done, press \"{0}\".", t("Check again")),
        ], vec![action("terminal:colima", t("Open Terminal"))]),
        _ => (t("No second Vietnamese keyboard"), vec![
            tr!("Press \"{0}\". It opens Keyboard settings.", t("Open System Settings")),
            t("Next to Input Sources press Edit, select each Vietnamese keyboard and press − to remove it; keep ABC."),
            tr!("Press \"{0}\".", t("Check again")),
        ], vec![settings()]),
    };
    let status = match found {
        Some(true) => "ok",
        Some(false) => "missing",
        None => "confirm",
    };
    Item { key: need.into(), title, status, steps, actions }
}

fn done(status: &str) -> bool {
    matches!(status, "ok" | "confirmed")
}

/// How many items of an installed tool are still open, using a check already made.
pub fn left(tool: &Tool, check: &Check, file: &Path) -> usize {
    if check.state != State::Installed {
        return 0;
    }
    items(tool, check, file).iter().filter(|i| !done(i.status)).count()
}

fn items(tool: &Tool, check: &Check, file: &Path) -> Vec<Item> {
    let app = tools::installed_app(tool);
    let installed = check.state == State::Installed;
    let broken = check.state == State::Broken;
    let install_label = if broken { t("Retry") } else { t("Install") };
    let mut items = vec![Item {
        key: "installed".into(),
        title: if broken { tr!("Broken install: {0}", check.detail) } else { t("Installed") },
        status: if installed { "ok" } else { "missing" },
        steps: vec![tr!("Press \"{0}\".", install_label.clone())],
        actions: vec![action("install", install_label)],
    }];
    if installed {
        if let Some(command) = tools::command_of(tool) {
            items.push(Item {
                key: "command".into(),
                title: tr!("Terminal command {0}", command),
                status: if check.on_path { "ok" } else { "missing" },
                steps: vec![tr!("Press \"{0}\".", t("Fix")), tr!("Open a new Terminal window and type {0}.", command)],
                actions: vec![action("fix_path", t("Fix"))],
            });
        }
        let said = confirmed(file);
        for need in &tool.needs {
            let mut item = need_item(tool, need, app.as_deref());
            if item.status == "confirm" {
                if said.contains(&format!("{}:{need}", tool.id)) {
                    item.status = "confirmed";
                    item.actions.push(action("unconfirm", t("Undo")));
                } else {
                    item.actions.push(action("confirm", t("I did it")));
                }
            }
            items.push(item);
        }
    }
    items
}

/// Structured description of a check or setup step that strictly requires macOS GUI / TCC / physical access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GuiLimitation {
    pub key: String,
    pub title: String,
    pub reason: String,
    pub settings_url: Option<String>,
    pub manual_steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReadinessItemSummary {
    pub key: String,
    pub title: String,
    pub status: String,
    pub gui_only: bool,
    pub settings_url: Option<String>,
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolReadiness {
    /// "ready" | "needs_setup" | "needs_manual_gui_setup" | "not_installed" | "partial"
    pub status: &'static str,
    pub ready: bool,
    pub missing_requirements: Vec<String>,
    pub limitations: Vec<GuiLimitation>,
    pub items: Vec<ReadinessItemSummary>,
}

/// True when resolving this readiness requirement requires a macOS Aqua GUI session, TCC approval, or interactive sign-in.
pub fn is_gui_only_need(need: &str) -> bool {
    matches!(
        need,
        "accessibility"
            | "input_monitoring"
            | "screen_recording"
            | "camera"
            | "microphone"
            | "notifications"
            | "vietnamese_input"
            | "login"
            | "running"
    )
}

fn gui_limitation_reason(tool: &Tool, need: &str) -> String {
    match need {
        "accessibility" | "input_monitoring" | "screen_recording" | "camera" | "microphone" => {
            format!("macOS TCC privacy permission ({need}) cannot be granted over SSH; requires interactive approval in System Settings.")
        }
        "notifications" => {
            "macOS notification permission must be enabled in System Settings inside a GUI session.".into()
        }
        "vietnamese_input" => {
            "Removing a built-in macOS Vietnamese input source requires System Settings > Keyboard in a GUI session.".into()
        }
        "login" if tool.cli.is_some() => {
            format!("Interactive account/OAuth sign-in for {} requires browser or interactive terminal login.", tool.name)
        }
        "login" => {
            format!("Signing in to {} requires launching the desktop app in a macOS GUI session.", tool.name)
        }
        "running" => {
            format!("Launching {} as a menu-bar / desktop app requires an active macOS Aqua GUI session.", tool.name)
        }
        _ => "Requires interactive macOS GUI session.".into(),
    }
}

/// Shared readiness classification used by headless CLI (`status`, `list`, `setup`/`check`, `install`).
/// Never reports a tool as `ready` if any GUI permission, sign-in, or CLI requirement is still open.
pub fn classify_tool_readiness(tool: &Tool, check: &Check, file: &Path) -> ToolReadiness {
    let lang = i18n::lang();
    let r = |s: &str| i18n::render(s, lang);
    let raw_items = items(tool, check, file);
    let mut item_views = Vec::with_capacity(raw_items.len());
    let mut missing_requirements = Vec::new();
    let mut limitations = Vec::new();

    if check.state == State::Missing {
        if let Install::AppStore { id } = &tool.install {
            let url = format!("macappstore://apps.apple.com/app/id{id}");
            limitations.push(GuiLimitation {
                key: "app_store".into(),
                title: format!("Mac App Store installation ({})", tool.name),
                reason: "Mac App Store apps cannot be purchased or installed over SSH; requires macOS App Store GUI with an Apple ID.".into(),
                settings_url: Some(url.clone()),
                manual_steps: vec![
                    "Sign in to the Mac App Store with an Apple ID in a macOS GUI session.".into(),
                    format!("Open {url} and click Get/Install."),
                    format!("Re-run `checktoli-cli check --tool {}` to verify.", tool.id),
                ],
            });
        }
    }

    for it in raw_items {
        let is_done = done(it.status);
        let gui_only = is_gui_only_need(&it.key);
        let url = settings_url(&it.key).map(String::from);
        let rendered_title = r(&it.title);
        let rendered_steps: Vec<String> = if is_done { Vec::new() } else { it.steps.iter().map(|s| r(s)).collect() };

        if !is_done {
            if gui_only && check.state == State::Installed {
                limitations.push(GuiLimitation {
                    key: it.key.clone(),
                    title: rendered_title.clone(),
                    reason: gui_limitation_reason(tool, &it.key),
                    settings_url: url.clone(),
                    manual_steps: rendered_steps.clone(),
                });
            } else if it.key != "installed" {
                missing_requirements.push(it.key.clone());
            } else if check.state == State::Broken {
                missing_requirements.push(format!("broken: {}", r(&check.detail)));
            } else {
                missing_requirements.push("installed".into());
            }
        }

        let display_status = if !is_done && gui_only && check.state == State::Installed {
            "limitation"
        } else {
            it.status
        };
        item_views.push(ReadinessItemSummary {
            key: it.key,
            title: rendered_title,
            status: display_status.into(),
            gui_only,
            settings_url: url,
            steps: rendered_steps,
        });
    }

    let status = match check.state {
        State::Missing => "not_installed",
        State::Broken => "partial",
        State::Installed => {
            if !missing_requirements.is_empty() {
                "needs_setup"
            } else if !limitations.is_empty() {
                "needs_manual_gui_setup"
            } else {
                "ready"
            }
        }
    };

    ToolReadiness {
        status,
        ready: status == "ready",
        missing_requirements,
        limitations,
        items: item_views,
    }
}

/// Classifies unchecked hardware/GUI/hands-on `scan` items that cannot be executed headlessly over SSH.
pub fn scan_item_limitation(item: &ScanItem) -> Option<GuiLimitation> {
    if item.status != ScanStatus::NotChecked {
        return None;
    }
    let lang = i18n::lang();
    let r = |s: &str| i18n::render(s, lang);
    let (reason, url) = match item.id.as_str() {
        "icloud" => (
            "Requires inspecting Apple Account sign-in state in System Settings GUI.",
            Some("x-apple.systempreferences:com.apple.systempreferences.AppleIDSettings"),
        ),
        "erase" => (
            "Erase All Content and Settings and Setup Assistant activation require physical/GUI interaction.",
            Some("x-apple.systempreferences:com.apple.Transfer-Reset-Settings.extension"),
        ),
        "parts" => (
            "Parts & Service history is only exposed inside System Settings > General > About GUI.",
            Some("x-apple.systempreferences:com.apple.SystemProfiler.AboutExtension"),
        ),
        "coverage" => (
            "Apple warranty lookup requires interactive verification in a web browser.",
            Some("https://checkcoverage.apple.com/"),
        ),
        "recovery" | "diagnostics" => (
            "Requires rebooting the Mac into macOS Recovery / Apple Diagnostics locally.",
            None,
        ),
        "dep_server" => (
            "Apple DEP enrollment query requires administrator privileges (re-run `scan --admin` with sudo credentials, or use Advanced Check in GUI).",
            None,
        ),
        "firmware" => (
            "Intel firmware password check requires administrator privileges (`scan --admin`) or booting with Option held.",
            None,
        ),
        "exterior" => (
            "Requires physical inspection of the Mac enclosure, screws, ports, and case serial.",
            None,
        ),
        "speakers" | "keyboard" | "trackpad" | "forceclick" | "screen" | "mic" | "camera" | "touchid" => (
            "Interactive hardware / audio / display / biometric test requires local GUI and physical presence.",
            if item.id == "touchid" {
                Some("x-apple.systempreferences:com.apple.Touch-ID-Settings.extension")
            } else {
                None
            },
        ),
        id if id.starts_with("port_") => (
            "Physical port verification requires plugging a cable or device into this port locally.",
            None,
        ),
        "cpu" | "gpu" | "fan" | "memory" | "speed" => return None,
        _ => return None,
    };
    let note = r(&item.note);
    let manual_steps = if note.is_empty() { Vec::new() } else { vec![note] };
    Some(GuiLimitation {
        key: item.id.clone(),
        title: r(&item.title),
        reason: reason.into(),
        settings_url: url.map(String::from),
        manual_steps,
    })
}

/// The checklist of one tool. `file` holds what the user has confirmed on this Mac.
pub fn report(tool: &Tool, file: &Path) -> Value {
    let check = tools::check_all(std::slice::from_ref(tool)).remove(0);
    let items = items(tool, &check, file);
    let left = items.iter().filter(|i| !done(i.status)).count();
    json!({
        "id": tool.id, "name": tool.name, "ready": left == 0,
        "summary": if left == 0 { t("Ready to use") } else { tr!("Not ready yet: {0} left", left) },
        "items": items.into_iter().map(|i| {
            let done = done(i.status);
            json!({
                "key": i.key, "title": i.title, "status": i.status,
                "label": t(match i.status { "ok" => k!("Checked"), "confirmed" => k!("Confirmed by you"), "missing" => k!("Missing"), _ => k!("You need to confirm") }),
                "steps": if done { Vec::new() } else { i.steps },
                // A finished item keeps only the way back.
                "actions": i.actions.into_iter().filter(|a| !done || a["id"] == "unconfirm").collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
    })
}

/// A script Terminal opens: no automation permission is needed, and the user sees what runs.
fn in_terminal(name: &str, command: &str) -> bool {
    let file = support_dir().join(format!("{name}.command"));
    let _ = file.parent().map(std::fs::create_dir_all);
    // The folders are set here too, so the script does not depend on which profile this shell reads.
    std::fs::write(&file, format!("#!/bin/zsh -l\nexport PATH=\"{}:$PATH\"\n{command}\n", tools::path_env()))
        .and_then(|()| std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755))).is_ok()
        && sys::run("/usr/bin/open", &["-a", "Terminal", &file.display().to_string()], 20).is_some_and(|o| o.ok)
}

/// Runs one button of the checklist.
pub fn act(tool: &Tool, key: &str, id: &str, file: &Path) {
    match id {
        "open_app" => {
            if let Some(app) = tools::installed_app(tool) {
                let _ = sys::run("/usr/bin/open", &[&app.display().to_string()], 20);
                let permission = match key { "accessibility" => Some("accessibility"), "screen_recording" => Some("screenshots"), _ => None };
                // Orca's own setup screen for its helper; it needs the app to be up.
                if let (Some(_), Some(permission), Some(cli)) = (&tool.helper, permission, &tool.app_cli) {
                    let cli = app.join(cli).display().to_string();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(6));
                        let _ = sys::run(&cli, &["computer", "permissions", "--id", permission], 60);
                    });
                }
            }
        }
        "fix_path" => {
            tools::register_command(tool);
        }
        "confirm" => set_confirmed(file, &tool.id, key, true),
        "unconfirm" => set_confirmed(file, &tool.id, key, false),
        "terminal:login" => {
            if let Some(cli) = &tool.cli {
                in_terminal(&format!("{cli}-sign-in"), cli);
            }
        }
        "terminal:colima" => {
            in_terminal("colima-start", "colima start");
        }
        other => {
            if let Some(mut url) = other.strip_prefix("settings:").and_then(settings_url).map(String::from) {
                // Notifications can open on the app itself.
                if key == "notifications" {
                    let bundle = tools::installed_app(tool).and_then(|a| plist::Value::from_file(a.join("Contents/Info.plist")).ok())
                        .and_then(|v| v.as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(String::from));
                    if let Some(bundle) = bundle {
                        url = format!("{url}?id={bundle}");
                    }
                }
                let _ = sys::run("/usr/bin/open", &[&url], 10);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cua_is_believed_only_when_its_own_daemon_answers() {
        let own = r#"{"accessibility":true,"screen_recording":false,"source":{"attribution":"driver-daemon"}}"#;
        assert_eq!(cua_permission(own, "accessibility"), Some(true));
        assert_eq!(cua_permission(own, "screen_recording"), Some(false));
        assert_eq!(cua_permission(&own.replace("driver-daemon", "caller"), "accessibility"), None);
        assert_eq!(cua_permission("not json", "accessibility"), None);
    }

    #[test]
    fn every_permission_has_a_page_and_confirmations_can_be_undone_and_cleared() {
        for tool in tools::packs().into_iter().flat_map(|p| p.tools) {
            for need in &tool.needs {
                assert!(["login", "running", "colima"].contains(&need.as_str()) || settings_url(need).is_some(), "{}: {need}", tool.id);
            }
        }
        let file = std::env::temp_dir().join(format!("kt-said-{}.json", std::process::id()));
        set_confirmed(&file, "a", "login", true);
        set_confirmed(&file, "a", "camera", true);
        set_confirmed(&file, "b", "camera", true);
        set_confirmed(&file, "a", "login", false);
        assert_eq!(confirmed(&file).into_iter().collect::<Vec<_>>(), ["a:camera", "b:camera"]);
        clear_confirmed_for_tool(&file, "a");
        assert_eq!(confirmed(&file).into_iter().collect::<Vec<_>>(), ["b:camera"]);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_built_in_vietnamese_keyboard_is_noticed() {
        let prefs = |mode: &str| {
            let mut s = plist::Dictionary::new();
            s.insert("Input Mode".into(), mode.into());
            let mut d = plist::Dictionary::new();
            d.insert("AppleEnabledInputSources".into(), plist::Value::Array(vec![plist::Value::Dictionary(s)]));
            plist::Value::Dictionary(d)
        };
        assert_eq!(has_vietnamese_keyboard(&prefs("com.apple.inputmethod.VietnameseSimpleTelex")), Some(true));
        assert_eq!(has_vietnamese_keyboard(&prefs("com.apple.inputmethod.Japanese")), Some(false));
    }
}
