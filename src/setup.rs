//! Default settings for a freshly set up Mac: tap to click (laptops) and the Dock.
//! The Dock is backed up before it is changed; apps are never removed, only their Dock icons.
use crate::sys;
use crate::tr;
use crate::i18n;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

/// (bundle identifier, app file name) of the icons to take off the Dock.
const REMOVE: &[(&str, &str)] = &[
    ("com.apple.Safari", "Safari.app"), ("com.apple.MobileSMS", "Messages.app"), ("com.facebook.archon", "Messenger.app"),
    ("com.facebook.archon.developerID", "Messenger.app"), ("com.apple.mail", "Mail.app"), ("com.apple.Maps", "Maps.app"),
    ("com.apple.FaceTime", "FaceTime.app"), ("com.apple.mobilephone", "Phone.app"), ("com.apple.AddressBook", "Contacts.app"),
    ("com.apple.iCal", "Calendar.app"), ("com.apple.TV", "TV.app"), ("com.apple.Music", "Music.app"), ("com.apple.games", "Games.app"),
];

/// Apps to put on the Dock when they are installed.
const ADD: &[&str] = &["Orca.app", "ego lite.app", "LarkSuite.app", "LibreOffice.app", "CapCut.app"];

#[derive(Clone)]
pub struct DockApp {
    pub path: PathBuf,
    pub bundle_id: String,
}

impl DockApp {
    pub fn name(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match hex {
            Some(v) => { out.push(v); i += 3; }
            None => { out.push(b[i]); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_url(path: &Path) -> String {
    let mut s = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' => s.push(b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s + "/"
}

/// (bundle identifier, app file name) of one Dock icon.
fn identity(entry: &Value) -> (String, String) {
    let data = entry.as_dictionary().and_then(|d| d.get("tile-data")).and_then(Value::as_dictionary);
    let text = |d: Option<&Dictionary>, k: &str| d.and_then(|d| d.get(k)).and_then(Value::as_string).unwrap_or_default().to_string();
    let url = text(data.and_then(|d| d.get("file-data")).and_then(Value::as_dictionary), "_CFURLString");
    let file = percent_decode(url.trim_end_matches('/').rsplit('/').next().unwrap_or_default());
    (text(data, "bundle-identifier"), file)
}

fn tile(app: &DockApp) -> Value {
    let mut url = Dictionary::new();
    url.insert("_CFURLString".into(), Value::String(file_url(&app.path)));
    url.insert("_CFURLStringType".into(), Value::Integer(15.into()));
    let mut data = Dictionary::new();
    data.insert("file-data".into(), Value::Dictionary(url));
    data.insert("file-label".into(), Value::String(app.name()));
    data.insert("bundle-identifier".into(), Value::String(app.bundle_id.clone()));
    let mut t = Dictionary::new();
    t.insert("tile-data".into(), Value::Dictionary(data));
    t.insert("tile-type".into(), Value::String("file-tile".into()));
    Value::Dictionary(t)
}

/// Changes the Dock preferences in place; returns the names taken off and put on.
/// Running it again changes nothing.
pub fn edit_dock(dock: &mut Dictionary, apps: &[DockApp]) -> Result<(Vec<String>, Vec<String>), String> {
    // Without the list there is nothing to edit, and writing one would wipe the Dock macOS shows.
    let list = dock.get_mut("persistent-apps").and_then(Value::as_array_mut).ok_or_else(|| i18n::t("could not read the Dock settings"))?;
    let mut removed = Vec::new();
    list.retain(|e| {
        let (id, file) = identity(e);
        let hit = REMOVE.iter().find(|(want, name)| if id.is_empty() { file == *name } else { id == *want });
        if let Some((_, name)) = hit {
            removed.push(name.trim_end_matches(".app").to_string());
        }
        hit.is_none()
    });
    let mut added = Vec::new();
    for app in apps {
        let file = app.path.file_name().unwrap_or_default().to_string_lossy();
        if !list.iter().map(identity).any(|(id, f)| id == app.bundle_id || f == file) {
            list.push(tile(app));
            added.push(app.name());
        }
    }
    Ok((removed, added))
}

pub fn dock_apps(dirs: &[PathBuf]) -> Vec<DockApp> {
    ADD.iter().filter_map(|name| {
        let path = dirs.iter().map(|d| d.join(name)).find(|p| p.join("Contents/Info.plist").is_file())?;
        let info = Value::from_file(path.join("Contents/Info.plist")).ok()?;
        let bundle_id = info.as_dictionary()?.get("CFBundleIdentifier")?.as_string()?.to_string();
        Some(DockApp { path, bundle_id })
    }).collect()
}

pub fn read_dock() -> Result<Dictionary, String> {
    sys::plist_out("/usr/bin/defaults", &["export", "com.apple.dock", "-"]).and_then(Value::into_dictionary)
        .ok_or_else(|| i18n::t("could not read the Dock settings"))
}

pub struct DockChange {
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// Where the Dock from before the change was saved; None when nothing changed.
    pub backup: Option<PathBuf>,
}

/// Backs the Dock up to `backups`, then writes the new icons and restarts the Dock.
pub fn apply_dock(backups: &Path, apps: &[DockApp]) -> Result<DockChange, String> {
    let mut dock = read_dock()?;
    let original = dock.clone();
    let (removed, added) = edit_dock(&mut dock, apps)?;
    if removed.is_empty() && added.is_empty() {
        return Ok(DockChange { removed, added, backup: None });
    }
    std::fs::create_dir_all(backups).map_err(|e| tr!("Cannot write to {0}: {1}", backups.display(), e))?;
    let stamp = sys::stdout("/bin/date", &["+%Y%m%d-%H%M%S"], 5).unwrap_or_default().trim().to_string();
    // Never overwrite an earlier backup: the first one is the Dock as the Mac had it.
    let backup = (0..).map(|n| backups.join(if n == 0 { format!("dock-{stamp}.plist") } else { format!("dock-{stamp}-{n}.plist") }))
        .find(|p| !p.exists()).ok_or_else(String::new)?;
    Value::Dictionary(original).to_file_xml(&backup).map_err(|e| tr!("Cannot write to {0}: {1}", backup.display(), e))?;
    let new = backups.join(".dock-new.plist");
    Value::Dictionary(dock).to_file_xml(&new).map_err(|e| tr!("Cannot write to {0}: {1}", new.display(), e))?;
    let ok = sys::run("/usr/bin/defaults", &["import", "com.apple.dock", &new.display().to_string()], 30).is_some_and(|o| o.ok);
    let _ = std::fs::remove_file(new);
    if !ok {
        return Err(i18n::t("could not save the Dock settings"));
    }
    let _ = sys::run("/usr/bin/killall", &["Dock"], 15);
    Ok(DockChange { removed, added, backup: Some(backup) })
}

/// Both trackpads (built in and Bluetooth) and the login window setting.
const TAP: &[&[&str]] = &[
    &["write", "com.apple.AppleMultitouchTrackpad", "Clicking", "-bool", "true"],
    &["write", "com.apple.driver.AppleBluetoothMultitouch.trackpad", "Clicking", "-bool", "true"],
    &["-currentHost", "write", "NSGlobalDomain", "com.apple.mouse.tapBehavior", "-int", "1"],
    &["write", "NSGlobalDomain", "com.apple.mouse.tapBehavior", "-int", "1"],
];

pub fn tap_to_click_on() -> bool {
    let read = |args: &[&str]| sys::stdout("/usr/bin/defaults", args, 10).is_some_and(|v| v.trim() == "1");
    read(&["read", "com.apple.AppleMultitouchTrackpad", "Clicking"]) && read(&["-currentHost", "read", "NSGlobalDomain", "com.apple.mouse.tapBehavior"])
}

pub fn enable_tap_to_click() -> bool {
    let wrote = TAP.iter().all(|args| sys::run("/usr/bin/defaults", args, 15).is_some_and(|o| o.ok));
    // Applies it now instead of at the next login.
    let _ = sys::run("/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings", &["-u"], 20);
    wrote && tap_to_click_on()
}

pub fn is_laptop() -> bool {
    sys::profiler("SPHardwareDataType").and_then(|v| v.into_iter().next())
        .is_some_and(|h| h["machine_name"].as_str().is_some_and(|n| n.starts_with("MacBook")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, url: &str) -> Value {
        let mut t = tile(&DockApp { path: "/x".into(), bundle_id: id.into() });
        let data = t.as_dictionary_mut().unwrap().get_mut("tile-data").unwrap().as_dictionary_mut().unwrap();
        data.get_mut("file-data").unwrap().as_dictionary_mut().unwrap().insert("_CFURLString".into(), Value::String(url.into()));
        t
    }

    #[test]
    fn dock_edit_removes_the_listed_icons_adds_once_and_keeps_the_rest() {
        let mut dock = Dictionary::new();
        dock.insert("persistent-apps".into(), Value::Array(vec![
            entry("com.apple.Safari", "file:///Applications/Safari.app/"),
            entry("", "file:///System/Applications/Mail.app/"),
            entry("com.example.keep", "file:///Applications/Keep.app/"),
            entry("com.citrolabs.ego.lite", "file:///Applications/ego%20lite.app/"),
        ]));
        dock.insert("tilesize".into(), Value::Integer(48.into()));
        let apps = [
            DockApp { path: "/Applications/ego lite.app".into(), bundle_id: "com.citrolabs.ego.lite".into() },
            DockApp { path: "/Applications/Orca.app".into(), bundle_id: "com.stablyai.orca".into() },
        ];
        let (removed, added) = edit_dock(&mut dock, &apps).unwrap();
        assert_eq!((removed, added), (vec!["Safari".to_string(), "Mail".to_string()], vec!["Orca".to_string()]));
        let after = dock.clone();
        assert_eq!(edit_dock(&mut dock, &apps).unwrap(), (vec![], vec![]));
        assert_eq!(dock, after);
        assert_eq!(dock["persistent-apps"].as_array().unwrap().len(), 3);
        assert_eq!(dock["tilesize"], Value::Integer(48.into()));
        assert!(edit_dock(&mut Dictionary::new(), &apps).is_err());
        assert_eq!(file_url(Path::new("/Applications/ego lite.app")), "file:///Applications/ego%20lite.app/");
    }
}
