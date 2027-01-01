//! Default settings for a freshly set up Mac: tap to click (laptops) and the Dock, plus full
//! rollback of every setting Checktoli modifies (Dock plist restore and trackpad prior-state revert).
//! The Dock is backed up before it is changed; apps are never removed, only their Dock icons.
use crate::i18n;
use crate::sys;
use crate::tr;
use plist::{Dictionary, Value};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const TRACKPAD_FILE: &str = "trackpad-prior.json";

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackpadEntry {
    pub current_host: bool,
    pub domain: String,
    pub key: String,
    pub kind: String,
    /// `None` when the preference key did not exist before Checktoli changed it.
    pub prior: Option<String>,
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

fn timestamp() -> String {
    sys::stdout("/bin/date", &["+%Y%m%d-%H%M%S"], 5).unwrap_or_default().trim().to_string()
}

fn archive_consumed(backups: &Path, file: &Path) {
    let dir = backups.join("Restored");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    if let Some(dest) = (0..).map(|n| {
        dir.join(if n == 0 { format!("{stem}{ext}") } else { format!("{stem}-{n}{ext}") })
    }).find(|p| !p.exists()) {
        let _ = fs::rename(file, dest);
    }
}

/// Active un-restored Dock backups saved by Checktoli, sorted oldest-first (pre-Checktoli baseline first).
pub fn dock_backup_files(backups: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(backups).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("dock-") && n.ends_with(".plist"))
        })
        .collect();
    files.sort();
    files
}

pub fn has_dock_backup(backups: &Path) -> bool {
    !dock_backup_files(backups).is_empty()
}

pub fn validate_dock_plist(file: &Path) -> Result<Dictionary, String> {
    let dict = Value::from_file(file).ok().and_then(Value::into_dictionary)
        .ok_or_else(|| i18n::t("the saved Dock backup is damaged and cannot be restored"))?;
    if dict.get("persistent-apps").and_then(Value::as_array).is_none() {
        return Err(i18n::t("the saved Dock backup is damaged and cannot be restored"));
    }
    Ok(dict)
}

/// Backs the Dock up to `backups`, then writes the new icons and restarts the Dock.
pub fn apply_dock(backups: &Path, apps: &[DockApp]) -> Result<DockChange, String> {
    let mut dock = read_dock()?;
    let original = dock.clone();
    let (removed, added) = edit_dock(&mut dock, apps)?;
    if removed.is_empty() && added.is_empty() {
        return Ok(DockChange { removed, added, backup: None });
    }
    fs::create_dir_all(backups).map_err(|e| tr!("Cannot write to {0}: {1}", backups.display(), e))?;
    let stamp = timestamp();
    // Never overwrite an earlier backup: the first one is the Dock as the Mac had it.
    let backup = (0..).map(|n| backups.join(if n == 0 { format!("dock-{stamp}.plist") } else { format!("dock-{stamp}-{n}.plist") }))
        .find(|p| !p.exists()).ok_or_else(String::new)?;
    Value::Dictionary(original).to_file_xml(&backup).map_err(|e| tr!("Cannot write to {0}: {1}", backup.display(), e))?;
    let new = backups.join(".dock-new.plist");
    Value::Dictionary(dock).to_file_xml(&new).map_err(|e| tr!("Cannot write to {0}: {1}", new.display(), e))?;
    let ok = sys::run("/usr/bin/defaults", &["import", "com.apple.dock", &new.display().to_string()], 30).is_some_and(|o| o.ok);
    let _ = fs::remove_file(new);
    if !ok {
        return Err(i18n::t("could not save the Dock settings"));
    }
    let _ = sys::run("/usr/bin/killall", &["Dock"], 15);
    Ok(DockChange { removed, added, backup: Some(backup) })
}

/// Restores the pre-Checktoli Dock from the earliest saved backup plist and restarts Dock.
pub fn restore_dock(backups: &Path) -> Result<PathBuf, String> {
    let files = dock_backup_files(backups);
    let first = files.first().ok_or_else(|| i18n::t("no saved Dock backup was found"))?.clone();
    validate_dock_plist(&first)?;
    let ok = sys::run("/usr/bin/defaults", &["import", "com.apple.dock", &first.display().to_string()], 30).is_some_and(|o| o.ok);
    if !ok {
        return Err(i18n::t("could not restore the Dock settings"));
    }
    let _ = sys::run("/usr/bin/killall", &["Dock"], 15);
    for f in &files {
        archive_consumed(backups, f);
    }
    Ok(first)
}

/// Both trackpads (built in and Bluetooth) and the login window setting.
const TAP_KEYS: &[(bool, &str, &str, &str)] = &[
    (false, "com.apple.AppleMultitouchTrackpad", "Clicking", "bool"),
    (false, "com.apple.driver.AppleBluetoothMultitouch.trackpad", "Clicking", "bool"),
    (true, "NSGlobalDomain", "com.apple.mouse.tapBehavior", "int"),
    (false, "NSGlobalDomain", "com.apple.mouse.tapBehavior", "int"),
];

const TAP_WRITE: &[&[&str]] = &[
    &["write", "com.apple.AppleMultitouchTrackpad", "Clicking", "-bool", "true"],
    &["write", "com.apple.driver.AppleBluetoothMultitouch.trackpad", "Clicking", "-bool", "true"],
    &["-currentHost", "write", "NSGlobalDomain", "com.apple.mouse.tapBehavior", "-int", "1"],
    &["write", "NSGlobalDomain", "com.apple.mouse.tapBehavior", "-int", "1"],
];

pub fn has_trackpad_backup(backups: &Path) -> bool {
    backups.join(TRACKPAD_FILE).is_file()
}

fn read_trackpad_prior() -> Vec<TrackpadEntry> {
    TAP_KEYS.iter().map(|&(current_host, domain, key, kind)| {
        let mut args = Vec::new();
        if current_host {
            args.push("-currentHost");
        }
        args.extend(["read", domain, key]);
        let prior = sys::stdout("/usr/bin/defaults", &args, 10).map(|s| s.trim().to_string());
        TrackpadEntry { current_host, domain: domain.into(), key: key.into(), kind: kind.into(), prior }
    }).collect()
}

pub fn save_trackpad_snapshot(backups: &Path, entries: &[TrackpadEntry]) -> Result<(), String> {
    fs::create_dir_all(backups).map_err(|e| tr!("Cannot write to {0}: {1}", backups.display(), e))?;
    let bytes = serde_json::to_vec_pretty(entries).map_err(|e| e.to_string())?;
    let tmp = backups.join(".trackpad-prior.tmp");
    fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, backups.join(TRACKPAD_FILE)))
        .map_err(|e| tr!("Cannot write to {0}: {1}", backups.display(), e))
}

pub struct TrackpadRestoreCmd {
    pub is_delete: bool,
    pub args: Vec<String>,
    pub read_args: Vec<String>,
}

/// Builds `defaults` commands for each saved trackpad entry.
pub fn trackpad_restore_commands(entries: &[TrackpadEntry]) -> Result<Vec<TrackpadRestoreCmd>, String> {
    if entries.is_empty() {
        return Err(i18n::t("the saved trackpad backup is damaged"));
    }
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let prefix = |verb: &str| {
            let mut v = Vec::new();
            if e.current_host {
                v.push("-currentHost".to_string());
            }
            v.extend([verb.to_string(), e.domain.clone(), e.key.clone()]);
            v
        };
        let read_args = prefix("read");
        match &e.prior {
            None => out.push(TrackpadRestoreCmd { is_delete: true, args: prefix("delete"), read_args }),
            Some(raw) if e.kind == "bool" => {
                let val = match raw.trim() {
                    "1" | "true" | "TRUE" | "YES" | "yes" => "true",
                    "0" | "false" | "FALSE" | "NO" | "no" => "false",
                    _ => return Err(i18n::t("the saved trackpad backup is damaged")),
                };
                let mut w = prefix("write");
                w.extend(["-bool".to_string(), val.to_string()]);
                out.push(TrackpadRestoreCmd { is_delete: false, args: w, read_args });
            }
            Some(raw) if e.kind == "int" => {
                let n: i64 = raw.trim().parse().map_err(|_| i18n::t("the saved trackpad backup is damaged"))?;
                let mut w = prefix("write");
                w.extend(["-int".to_string(), n.to_string()]);
                out.push(TrackpadRestoreCmd { is_delete: false, args: w, read_args });
            }
            _ => return Err(i18n::t("the saved trackpad backup is damaged")),
        }
    }
    Ok(out)
}

pub fn tap_to_click_on() -> bool {
    let read = |args: &[&str]| sys::stdout("/usr/bin/defaults", args, 10).is_some_and(|v| v.trim() == "1");
    read(&["read", "com.apple.AppleMultitouchTrackpad", "Clicking"]) && read(&["-currentHost", "read", "NSGlobalDomain", "com.apple.mouse.tapBehavior"])
}

pub fn enable_tap_to_click(backups: &Path) -> bool {
    // Capture the Mac's original pre-Checktoli state once before writing anything.
    if !has_trackpad_backup(backups) && save_trackpad_snapshot(backups, &read_trackpad_prior()).is_err() {
        return false;
    }
    let wrote = TAP_WRITE.iter().all(|args| sys::run("/usr/bin/defaults", args, 15).is_some_and(|o| o.ok));
    // Applies it now instead of at the next login.
    let _ = sys::run("/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings", &["-u"], 20);
    wrote && tap_to_click_on()
}

pub fn revert_tap_to_click(backups: &Path) -> Result<(), String> {
    let file = backups.join(TRACKPAD_FILE);
    if !file.is_file() {
        return Err(i18n::t("no saved trackpad setting was found"));
    }
    let entries: Vec<TrackpadEntry> = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| i18n::t("the saved trackpad backup is damaged"))?;
    let commands = trackpad_restore_commands(&entries)?;
    for cmd in commands {
        let arg_refs: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
        let ran = sys::run("/usr/bin/defaults", &arg_refs, 15);
        if cmd.is_delete {
            let read_refs: Vec<&str> = cmd.read_args.iter().map(String::as_str).collect();
            // Deleting an already-absent key exits non-zero in `defaults`, so verify actual absence.
            if sys::run("/usr/bin/defaults", &read_refs, 10).is_some_and(|o| o.ok) {
                return Err(i18n::t("could not revert the trackpad setting"));
            }
        } else if !ran.is_some_and(|o| o.ok) {
            return Err(i18n::t("could not revert the trackpad setting"));
        }
    }
    let _ = sys::run("/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings", &["-u"], 20);
    archive_consumed(backups, &file);
    Ok(())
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

    #[test]
    fn dock_backup_discovery_and_plist_validation_reject_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("kt-dock-bk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(!has_dock_backup(&dir));

        let mut valid = Dictionary::new();
        valid.insert("persistent-apps".into(), Value::Array(vec![entry("com.apple.Safari", "file:///Applications/Safari.app/")]));
        let f1 = dir.join("dock-20270101-100000.plist");
        let f2 = dir.join("dock-20270101-101000.plist");
        Value::Dictionary(valid).to_file_xml(&f1).unwrap();
        fs::write(&f2, "corrupt plist").unwrap();

        let found = dock_backup_files(&dir);
        assert_eq!(found, vec![f1.clone(), f2.clone()]);
        assert!(validate_dock_plist(&f1).is_ok());
        assert!(validate_dock_plist(&f2).is_err());
        archive_consumed(&dir, &f1);
        archive_consumed(&dir, &f2);
        assert!(!has_dock_backup(&dir));
        assert!(dir.join("Restored/dock-20270101-100000.plist").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trackpad_snapshot_roundtrips_and_restores_both_set_and_unset_keys() {
        let dir = std::env::temp_dir().join(format!("kt-tp-bk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let entries = vec![
            TrackpadEntry { current_host: false, domain: "com.apple.AppleMultitouchTrackpad".into(), key: "Clicking".into(), kind: "bool".into(), prior: Some("0".into()) },
            TrackpadEntry { current_host: true, domain: "NSGlobalDomain".into(), key: "com.apple.mouse.tapBehavior".into(), kind: "int".into(), prior: None },
        ];
        save_trackpad_snapshot(&dir, &entries).unwrap();
        assert!(has_trackpad_backup(&dir));
        let loaded: Vec<TrackpadEntry> = serde_json::from_slice(&fs::read(dir.join(TRACKPAD_FILE)).unwrap()).unwrap();
        assert_eq!(loaded, entries);
        let cmds = trackpad_restore_commands(&loaded).unwrap();
        assert!(!cmds[0].is_delete);
        assert_eq!(cmds[0].args, vec!["write", "com.apple.AppleMultitouchTrackpad", "Clicking", "-bool", "false"]);
        assert!(cmds[1].is_delete);
        assert_eq!(cmds[1].args, vec!["-currentHost", "delete", "NSGlobalDomain", "com.apple.mouse.tapBehavior"]);

        // Corrupted value is rejected before touching `defaults`.
        let bad = vec![TrackpadEntry { current_host: false, domain: "d".into(), key: "k".into(), kind: "int".into(), prior: Some("not-an-int".into()) }];
        assert!(trackpad_restore_commands(&bad).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
