//! Một phiên kiểm một máy: danh sách mục, trạng thái lưu trên USB và báo cáo HTML.
use crate::collect::{self, Expect};
use crate::i18n::{self, t};
use crate::{k, l10n, tr};
use crate::model::{item, verdict, Item, Status, Status::*};
use crate::models::Caps;
use crate::sys;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default)]
pub struct Session {
    pub expect: Expect,
    pub serial_read: String,
    pub machine: String,
    pub checked_at: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub caps: Caps,
}

const FRONT_USBC: &[&str] = &["Mac16,10", "Mac16,11", "Mac13,1", "Mac14,13", "Mac16,9"];
const IMAC_SILICON: [&str; 6] = ["iMac21,1", "iMac21,2", "Mac15,4", "Mac15,5", "Mac16,2", "Mac16,3"];
const NO_USBA: &[&str] = &["Mac16,10", "Mac16,11", IMAC_SILICON[0], IMAC_SILICON[1], IMAC_SILICON[2], IMAC_SILICON[3], IMAC_SILICON[4], IMAC_SILICON[5]];
const NO_SD: &[&str] = &[
    "Macmini8,1", "Macmini9,1", "Mac14,3", "Mac14,12", "Mac16,10", "Mac16,11", "MacPro7,1", "Mac14,8",
    IMAC_SILICON[0], IMAC_SILICON[1], IMAC_SILICON[2], IMAC_SILICON[3], IMAC_SILICON[4], IMAC_SILICON[5],
];

/// Mục cần người làm (hoặc bài tải nặng): luôn có mặt. Bộ phận đời máy không có thì
/// là KHÔNG ÁP DỤNG; còn lại mặc định CHƯA KIỂM. Chưa nhận ra máy thì coi là có đủ.
pub fn pending_items(c: &Caps) -> Vec<Item> {
    let unknown = c.family.is_empty();
    let laptop = c.laptop || unknown;
    let mut v = Vec::new();
    let mut add = |g: &str, id: &str, title: String, how: String| v.push(item(g, id, title, NotChecked, "", how));
    let g = &format!("2. {}", t("Locks"));
    add(g, "icloud", t("Signed out of iCloud"), t("System Settings (System Preferences): it must show the Apple Account / Apple ID sign-in button. Do not look at account names."));
    add(g, "erase", t("Erase + re-activate without any lock or MDM prompt"), if c.secure_chip() || unknown {
        t("DO THIS LAST (erasing removes the logs). System Settings > General > Transfer or Reset > Erase All Content and Settings; activate over Wi-Fi: no Remote Management screen and no previous owner's account requested.")
    } else {
        t("DO THIS LAST (erasing removes the logs). Without a T2 chip: hold Command-R at startup, erase the drive in Disk Utility and reinstall macOS; setup must not show Remote Management.")
    });
    add(g, "dep_server", t("Ask Apple's server whether an organization owns this serial (admin password and network needed)"), t("Choose \"Advanced check\"."));
    add(&format!("1. {}", t("Identification")), "coverage", t("Warranty / AppleCare"), t("Open checkcoverage.apple.com and enter the serial: confirm the model and when coverage ends."));
    let g = &format!("3. {}", t("Security, parts, condition"));
    add(g, "parts", t("Parts and service history (Parts & Service)"),
        t("macOS 26 or later: System Settings > General > About > Parts & Service. The section ONLY appears when the Mac detects a repair. No section = pass; \"Used\"/\"Unverified\" = warning; \"Unknown\" = fail. Older macOS: leave it NOT CHECKED."));
    add(g, "exterior", t("Exterior, screws, pry marks, liquid damage"), t("Dents, bends, stripped screws, corrosion in ports; the serial on the case matches the one in the system."));
    add(g, "recovery", t("Recovery lock / firmware password"), if c.apple_silicon || unknown {
        t("Shut down, hold the power button until Options appears, choose Options. It must not ask for a Recovery password or an unknown account (asking for the seller's own password is normal).")
    } else {
        t("Shut down, start again holding Option: a padlock asking for a firmware password means the seller must remove it. Also try Command-R into Recovery.")
    });
    add(&format!("6. {}", t("Error history")), "diagnostics", "Apple Diagnostics".into(), if c.apple_silicon || unknown {
        t("Shut down. Hold the power button until Options appears, release it, then hold Command-D. ADP000 = no issues. Other codes: see support.apple.com/102334.")
    } else {
        t("Shut down, start again holding D (if that fails, Option-D, needs network). ADP000 = no issues. Other codes: see support.apple.com/102334.")
    });
    let g = &format!("7. {}", t("Connectivity"));
    let family = c.family.as_str();
    let mut ports: Vec<(String, String)> = (1..=c.tb_ports.max(2)).map(|n| (format!("port_tb{n}"), tr!("USB-C / Thunderbolt port {0}", n))).collect();
    let mut extra = |id: &str, title: String| ports.push((id.into(), title));
    let model = c.model_id.as_str();
    // Hai cổng USB-C mặt trước không phải Thunderbolt nên không nằm trong số cổng đếm được.
    if FRONT_USBC.contains(&model) {
        extra("port_usbc_front1", t("Front USB-C port 1"));
        extra("port_usbc_front2", t("Front USB-C port 2"));
    }
    let desktop = !laptop;
    // Đời máy khác nhau: cổng nào máy không có thì người kiểm bấm "Không có cổng này".
    if desktop || family == "MacBook Pro" || !c.apple_silicon {
        extra("port_usba", t("USB-A port"));
        extra("port_hdmi", "HDMI".into());
        extra("port_sd", t("SD card slot"));
    }
    if desktop {
        extra("port_eth", t("Ethernet (LAN)"));
    }
    if laptop {
        extra("port_magsafe", t("MagSafe charging port"));
    }
    extra("port_jack", t("3.5 mm headphone jack"));
    for (id, title) in &ports {
        add(g, id, title.clone(), t("Choose \"Test\", then plug a device into this port."));
    }
    if !c.apple_silicon && !unknown {
        add(&format!("2. {}", t("Locks")), "firmware", t("Firmware password (Intel)"), t("Choose \"Advanced check\", or hold Option while starting up."));
    }
    let g = &format!("8. {}", t("Stress test"));
    add(g, "cpu", t("CPU under load"), t("Run the stress test."));
    add(g, "gpu", t("GPU under load"), t("Run the stress test."));
    add(g, "fan", t("Fan"), t("Run the stress test."));
    add(g, "memory", t("Memory test"), t("Run the stress test."));
    add(&format!("5. {}", t("SSD")), "speed", t("Internal drive speed"), t("Run the stress test."));
    let g = &format!("9. {}", t("Hands-on checks"));
    add(g, "speakers", t("Speakers"), t("Listen left, right and a frequency sweep: no buzzing."));
    add(g, "keyboard", t("Keyboard (every key)"), t("Press every key until all of them light up."));
    add(g, "trackpad", t("Trackpad"), t("Cover the whole grid, click and right-click."));
    add(g, "forceclick", t("Force click"), t("Press firmly on the test area. Models without Force Touch: choose \"Not on this Mac\"."));
    if c.builtin_display || unknown {
        add(g, "screen", t("Display (dead pixels, light bleed, uniformity)"), t("View each color full screen in a dark room."));
    } else {
        add(g, "screen", t("Video output (colors on an external display)"), t("Connect a display and view the colors."));
    }
    add(g, "mic", t("Microphone"), t("Record 3 seconds, then play it back."));
    add(g, "camera", t("Camera"), t("View the live picture."));
    add(g, "touchid", "Touch ID".into(), t("Use an enrolled finger (the seller's, or enroll after erasing). A model with Touch ID that does not read it is faulty."));

    let mut absent: Vec<(&str, &str)> = Vec::new();
    if !unknown {
        if !c.fans {
            absent.push(("fan", k!("this model has no fan")));
        }
        for (id, models) in [("port_usba", NO_USBA), ("port_sd", NO_SD)] {
            if models.contains(&c.model_id.as_str()) {
                absent.push((id, k!("this model does not have this port")));
            }
        }
        if c.family == "iMac" {
            absent.push(("port_hdmi", k!("iMac has no HDMI port")));
        }
        if !c.laptop {
            for id in ["keyboard", "trackpad", "forceclick"] {
                absent.push((id, k!("desktop Mac, not built in")));
            }
        }
        if !c.mic {
            absent.push(("mic", k!("no built-in microphone")));
        }
        if !c.camera {
            absent.push(("camera", k!("no built-in camera")));
        }
        // Không cảm biến nhận được và máy không có chip bảo mật thì không thể có Touch ID.
        if !c.laptop {
            // macOS báo "có Touch ID" cả trên Mac để bàn không gắn bàn phím nào có cảm biến.
            absent.push(("touchid", k!("desktop Mac, Touch ID only exists on separate keyboards")));
        } else if !c.touch_id && !c.apple_silicon && !c.t2 && !c.t1 {
            absent.push(("touchid", k!("this Mac has no Touch ID")));
        }
    }
    for i in v.iter_mut() {
        if let Some((_, why)) = absent.iter().find(|(id, _)| *id == i.id) {
            (i.status, i.value, i.note) = (Na, t(why), String::new());
        }
        i.critical = matches!(i.id.as_str(), "icloud" | "memory" | "cpu" | "screen" | "exterior" | "keyboard");
    }
    v
}

/// The screen offers "clear" for items marked this way.
pub const BY_HAND_NA: &str = k!("inspector confirmed this Mac does not have it");

/// Mục phụ thuộc trạng thái hiện tại: không bao giờ lấy lại từ lần chạy trước.
const ALWAYS_FRESH: &[&str] = &[
    "activation_lock", "mdm", "hosts", "mdm_block", "mdm_prelim", "config_profiles", "third_party", "model", "chip", "ram", "ssd_size", "serial",
    "secure_boot", "sip", "ssv", "kext", "dev_mdm", "gatekeeper", "boot_args", "condition", "ssd_temp",
];

/// Names that mark a device-management agent among the added background services.
const MDM_AGENTS: [&str; 10] = ["jamf", "mosyle", "kandji", "intune", "addigy", "hexnode", "simplemdm", "jumpcloud", "meraki", "airwatch"];

/// One result for everything that can be checked for MDM and bypass tricks before the Mac is erased.
/// Built from the other items, so it is redone whenever one of them changes.
pub fn preliminary_mdm(items: &mut Vec<Item>) {
    const PARTS: [&str; 7] = ["mdm", "hosts", "mdm_block", "config_profiles", "boot_args", "dev_mdm", "dep_server"];
    // Without these the check cannot pass; the others only count against it.
    const NEEDED: [&str; 5] = ["mdm", "hosts", "mdm_block", "config_profiles", "boot_args"];
    items.retain(|i| i.id != "mdm_prelim");
    let Some(at) = items.iter().position(|i| i.id == "mdm") else { return };
    let group = items[at].group.clone();
    let agent = |i: &Item| i.id == "third_party" && MDM_AGENTS.iter().any(|a| i.value.to_lowercase().contains(a));
    let titles = |f: &dyn Fn(&Item) -> bool| items.iter().filter(|i| f(i)).map(|i| i.title.clone()).collect::<Vec<_>>().join("; ");
    let failed = titles(&|i| PARTS.contains(&i.id.as_str()) && i.status == Fail);
    let warned = titles(&|i| (PARTS.contains(&i.id.as_str()) && i.status == Warn) || agent(i));
    let unread = titles(&|i| NEEDED.contains(&i.id.as_str()) && i.status == NotChecked);
    let complete = NEEDED.iter().all(|id| items.iter().any(|i| i.id == *id));
    let (status, value) = if !failed.is_empty() {
        (Fail, tr!("Failed: {0}", failed))
    } else if !warned.is_empty() {
        (Warn, tr!("Look at: {0}", warned))
    } else if !unread.is_empty() || !complete {
        (NotChecked, tr!("Incomplete: {0}", unread))
    } else {
        (Pass, t("Passed: no MDM or bypass signs found"))
    };
    let start = items.iter().position(|i| i.group == group).unwrap_or(at);
    items.insert(start, item(group, "mdm_prelim", t("Preliminary MDM / bypass check"), status, value, ""));
}

/// What to do next on a used Mac whose preliminary check passed. Advice, not a finding.
pub fn advisory(items: &[Item], new_mac: bool) -> Option<String> {
    let is = |id: &str| items.iter().any(|i| i.id == id && i.status == Pass);
    (!new_mac && is("mdm_prelim") && !is("erase"))
        .then(|| t("Preliminary MDM check passed, but to be 100% sure against offline Setup-Assistant bypass on a used Mac, erase & reactivate over your own Wi-Fi/4G before paying."))
}

/// The leading date of an "erased on" value, if it has one.
fn date_of(value: &str) -> Option<String> {
    i18n::render(value, "en").split_whitespace().next().filter(|w| w.starts_with(|c: char| c.is_ascii_digit())).map(String::from)
}

/// Ghép kết quả mới với lần trước: mục lần này chưa kiểm thì giữ kết quả cũ.
pub fn merge(new: Vec<Item>, old: &[Item]) -> Vec<Item> {
    let mut out: Vec<Item> = new
        .into_iter()
        .map(|mut n| {
            // Erasing the Mac moves this date: keep the one seen by the earlier check.
            if n.id == "x_erase" {
                if let Some(o) = old.iter().find(|o| o.id == n.id) {
                    // Only the date counts: "(N days ago)" grows on every later check.
                    let now = date_of(&n.value);
                    if let Some(before) = [&o.prev, &o.value].into_iter().filter_map(|v| date_of(v)).find(|d| Some(d) != now.as_ref()) {
                        n.note = format!("{} {}", n.note, tr!("Previous check: {0}", before));
                        n.prev = before;
                    }
                }
            }
            if n.status != NotChecked || ALWAYS_FRESH.contains(&n.id.as_str()) {
                return n;
            }
            match old.iter().find(|o| o.id == n.id && o.status != NotChecked) {
                Some(o) => {
                    let note = if o.note.is_empty() { n.note } else { o.note.clone() };
                    Item { note, old: true, group: n.group, title: n.title, critical: n.critical, ..o.clone() }
                }
                None => n,
            }
        })
        .collect();
    out.sort_by(|a, b| a.group.cmp(&b.group));
    out
}

/// Thông tin tin rao đã nhập lần trước cho đúng máy này. Màn hình đầu điền sẵn để người kiểm
/// nhìn thấy: giữ nguyên thì dùng tiếp (lỗi lệch cấu hình không tự mất sau khi mở lại), xóa thì mất thật.
pub fn saved_expect(dir: &Path, caps: &Caps, serial: &str) -> Expect {
    let s = Session { serial_read: serial.into(), caps: caps.clone(), ..Default::default() };
    s.load_saved(dir).map(|s| s.expect).unwrap_or_default()
}

impl Session {
    pub fn new(expect: Expect, dir: &Path, touch_id: bool, step: &dyn Fn(&str)) -> Session {
        Session::from_raw(collect::collect(touch_id, step), expect, dir)
    }

    pub fn from_raw(raw: collect::Raw, expect: Expect, dir: &Path) -> Session {
        let hw = |k: &str| raw.hardware.as_ref().and_then(|h| h[k].as_str()).map(String::from);
        let serial_read = hw("serial_number").unwrap_or_else(|| "unknown".into());
        let machine = if raw.hardware.is_some() {
            let g = |k: &str| hw(k).unwrap_or_else(|| "?".into());
            let chip = hw("chip_type").unwrap_or_else(|| g("cpu_type"));
            let name = if raw.caps.generation.is_empty() { tr!("{0} (unrecognized model)", g("machine_name")) } else { raw.caps.generation.clone() };
            format!("{name} · {chip} · {} RAM · {} · macOS {}", g("physical_memory"), g("machine_model"), raw.os_version.clone().unwrap_or_default())
        } else {
            t("could not be read")
        };
        let mut s = Session { expect, serial_read, machine, checked_at: sys::now(), items: Vec::new(), caps: raw.caps.clone() };
        let old = s.load_saved(dir);
        let mut items = collect::evaluate(&raw, &s.expect);
        let extra: Vec<Item> = pending_items(&s.caps).into_iter().filter(|p| !items.iter().any(|i| i.id == p.id)).collect();
        items.extend(extra);
        s.items = merge(items, old.map(|o| o.items).unwrap_or_default().as_slice());
        preliminary_mdm(&mut s.items);
        s
    }

    pub fn put(&mut self, new: Item) {
        match self.items.iter_mut().find(|i| i.id == new.id) {
            Some(i) => {
                let critical = i.critical || new.critical;
                *i = Item { critical, ..new };
            }
            None => self.items.push(new),
        }
        self.items.sort_by(|a, b| a.group.cmp(&b.group));
    }

    /// Người kiểm chấm một mục.
    pub fn mark(&mut self, id: &str, status: Status, value: &str) {
        // Mục bắt buộc không được gạt đi bằng "máy không có". Erasing is optional, but every Mac can be erased.
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id && !((i.critical || i.id == "erase") && status == Status::Na)) {
            i.status = status;
            i.value = if status == Status::Na { t(BY_HAND_NA) } else { value.to_string() };
            i.old = false;
        }
    }

    fn stem(&self) -> String {
        let clean: String = self.serial_read.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let family: String = self.caps.family.replace("mini", "Mini").chars().filter(char::is_ascii_alphanumeric).collect();
        format!("{}-{clean}", if family.is_empty() { "Mac" } else { &family })
    }

    /// Working state: language-neutral, so reports can be re-issued in any language.
    fn state_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.state.json", self.stem()))
    }

    /// The last saved state; falls back to the plain `.json` written by v0.3 and older.
    fn load_saved(&self, dir: &Path) -> Option<Session> {
        let read = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok());
        read(self.state_path(dir)).or_else(|| {
            let mut s = read(dir.join(format!("{}.json", self.stem())))?;
            l10n::legacy_items(&mut s.items);
            Some(s)
        })
    }

    /// Writes the state plus HTML, Markdown and JSON reports in the current language; returns the HTML path.
    pub fn save(&self, dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(self.state_path(dir), serde_json::to_vec_pretty(self)?)?;
        let lang = i18n::lang();
        let file = |ext: &str| dir.join(format!("{}.{ext}", self.stem()));
        std::fs::write(file("json"), serde_json::to_vec_pretty(&self.export(lang)?)?)?;
        std::fs::write(file("md"), self.markdown(lang))?;
        std::fs::write(file("html"), self.html(lang))?;
        Ok(file("html"))
    }

    fn export(&self, lang: &str) -> std::io::Result<serde_json::Value> {
        let (v, reasons) = verdict(&self.items);
        let mut json = serde_json::to_value(self)?;
        json["language"] = lang.into();
        json["verdict"] = v.label_for(self.new_mac()).into();
        json["reasons"] = reasons.into();
        json["advisory"] = advisory(&self.items, self.new_mac()).into();
        i18n::render_json(&mut json, lang);
        Ok(json)
    }

    fn new_mac(&self) -> bool {
        self.expect.new_mac == "1"
    }

    fn heading(&self) -> String {
        t(if self.new_mac() { k!("New Mac acceptance report") } else { k!("Used Mac inspection report") })
    }

    fn summary_line(&self) -> String {
        let count = |s: Status| self.items.iter().filter(|i| i.status == s).count();
        tr!("Passed {0} · Warnings {1} · Failed {2} · Not checked {3}", count(Pass), count(Warn), count(Fail), count(NotChecked))
    }

    fn footnotes(&self) -> String {
        format!(
            "{} {}",
            tr!("* Required item: while one is not checked, the result cannot be \"{0}\". \"Not checked\" does not mean passed.", crate::model::Verdict::Buy.label_for(self.new_mac())),
            t("Software cannot detect: replaced parts that Apple has calibrated, liquid damage that has not failed yet, fraudulently obtained Macs that are not locked, and faults that only appear after many hours."),
        )
    }

    /// Note as shown: results carried over from an earlier run say so.
    pub fn note_of(i: &Item) -> String {
        if i.old { tr!("(previous run) {0}", i.note) } else { i.note.clone() }
    }

    pub fn markdown(&self, lang: &str) -> String {
        let (v, reasons) = verdict(&self.items);
        // Pipes and newlines would break a table row.
        let md = |s: &str| i18n::render(s, lang).replace('\\', "\\\\").replace('|', "\\|").replace('<', "&lt;").replace(['\r', '\n'], " ");
        let mut out = format!(
            "# {}\n\n{}  \n{}: **{}** · {}\n\n## {}\n\n",
            md(&self.heading()), md(&self.machine), md(&t("Serial")), md(&self.serial_read), md(&tr!("Checked at {0}", self.checked_at)), md(&v.label_for(self.new_mac())),
        );
        for r in &reasons {
            out += &format!("- {}\n", md(r));
        }
        if let Some(a) = advisory(&self.items, self.new_mac()) {
            out += &format!("\n> ⚠️ {}\n", md(&a));
        }
        out += &format!("\n{}\n", md(&self.summary_line()));
        let mut group = "";
        for i in &self.items {
            if i.group != group {
                group = &i.group;
                out += &format!("\n## {}\n\n| {} | {} | {} |\n|---|---|---|\n", md(group), md(&t("Status")), md(&t("Item")), md(&t("Result")));
            }
            let note = Session::note_of(i);
            let detail = [i.value.as_str(), note.as_str()].iter().filter(|s| !s.is_empty()).map(|s| md(s)).collect::<Vec<_>>().join(" — ");
            out += &format!("| {} | {}{} | {detail} |\n", md(&i.status.label()), md(&i.title), if i.critical { " \\*" } else { "" });
        }
        out + &format!("\n{}\n", md(&self.footnotes()))
    }

    pub fn html(&self, lang: &str) -> String {
        let (v, reasons) = verdict(&self.items);
        // Translate first, then escape.
        let r = |s: &str| i18n::render(s, lang).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let cls = |s: Status| match s { Pass => "p", Warn => "w", Fail => "f", NotChecked => "n", Info => "i", Na => "a" };
        let mut rows = String::new();
        let mut group = "";
        for i in &self.items {
            if i.group != group {
                group = &i.group;
                rows += &format!("<tr><th colspan=3>{}</th></tr>", r(group));
            }
            rows += &format!(
                "<tr><td class=s><b class={}>{}</b></td><td>{}{}</td><td>{}<small>{}</small></td></tr>",
                cls(i.status), r(&i.status.label()), r(&i.title), if i.critical { " *" } else { "" }, r(&i.value), r(&Session::note_of(i))
            );
        }
        let color = match v {
            crate::model::Verdict::Buy => "#1a7f37",
            crate::model::Verdict::DoNotBuy => "#b42318",
            _ => "#b54708",
        };
        format!(
            r#"<!doctype html><html lang={lang}><meta charset=utf-8><title>Checktoli {stem}</title><style>
body{{font:13px/1.45 -apple-system,sans-serif;max-width:900px;margin:24px auto;padding:0 16px;color:#1f2328}}
.v{{border:3px solid {color};border-radius:10px;padding:12px 16px}} .v h2{{color:{color};margin:0 0 6px}}
table{{border-collapse:collapse;width:100%;margin-top:14px}} td,th{{border-bottom:1px solid #d0d7de;padding:5px 8px;text-align:left;vertical-align:top}}
.adv{{border:2px solid #b54708;background:#fff8e6;border-radius:8px;padding:10px 14px}}
th{{background:#f6f8fa}} td.s{{white-space:nowrap}} small{{display:block;color:#656d76}}
b.p{{color:#1a7f37}} b.w{{color:#b54708}} b.f{{color:#b42318}} b.n{{color:#57606a;border:1px dashed #8c959f;padding:0 4px}} b.a{{color:#8c959f}} b.i{{color:#0969da}}
@media print{{body{{margin:0}} tr{{break-inside:avoid}} *{{-webkit-print-color-adjust:exact}}}}
</style><h1>{heading}</h1>
<p>{machine}<br>{serial_word}: <b>{serial}</b> · {at}</p>
<div class=v><h2>{verdict}</h2><ul>{reasons}</ul>
<p>{summary}</p></div>
{advice}
<table>{rows}</table>
<p><small>{footnotes}</small></p></html>"#,
            heading = r(&self.heading()),
            stem = r(&self.stem()), machine = r(&self.machine), serial_word = r(&t("Serial")), serial = r(&self.serial_read), at = r(&tr!("Checked at {0}", self.checked_at)),
            verdict = r(&v.label_for(self.new_mac())),
            reasons = reasons.iter().map(|x| format!("<li>{}</li>", r(x))).collect::<String>(),
            advice = advisory(&self.items, self.new_mac()).map(|a| format!("<p class=adv>⚠️ {}</p>", r(&a))).unwrap_or_default(),
            summary = r(&self.summary_line()), footnotes = r(&self.footnotes()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Verdict;

    fn session(items: Vec<Item>) -> Session {
        Session { items, serial_read: "X".into(), machine: "<m>".into(), ..Default::default() }
    }

    #[test]
    fn preliminary_mdm_result_and_advice() {
        let scan = |change: &dyn Fn(&mut collect::Raw)| {
            let mut raw = crate::fixtures::raw("air").unwrap();
            change(&mut raw);
            Session::from_raw(raw, Expect::default(), Path::new("/nonexistent")).items
        };
        let of = |v: &[Item], id: &str| v.iter().find(|i| i.id == id).unwrap().status;
        let mut clean = scan(&|_| {});
        assert_eq!(of(&clean, "mdm_prelim"), Pass);
        let text = advisory(&clean, false).unwrap();
        assert!(i18n::render(&text, "en").contains("erase & reactivate over your own Wi-Fi/4G before paying"));
        assert!(advisory(&clean, true).is_none());
        clean.iter_mut().find(|i| i.id == "erase").unwrap().status = Pass;
        assert!(advisory(&clean, false).is_none());

        let bad = scan(&|r| r.hosts = Some("0.0.0.0 iprofiles.apple.com".into()));
        assert_eq!(of(&bad, "mdm_prelim"), Fail);
        assert!(advisory(&bad, false).is_none());
        // The summary must not repeat the finding in the verdict.
        assert!(!verdict(&bad).1.iter().any(|r| i18n::render(r, "en").contains("Preliminary")));

        assert_eq!(of(&scan(&|r| r.profiles = Some(vec!["Corp".into()])), "mdm_prelim"), Warn);
        assert_eq!(of(&scan(&|r| r.launch_items = Some(vec!["com.jamf.management.daemon".into()])), "mdm_prelim"), Warn);
        assert_eq!(of(&scan(&|r| r.profiles = None), "mdm_prelim"), NotChecked);
    }

    #[test]
    fn a_used_mac_can_be_ok_to_buy_before_it_is_erased() {
        let mut items = Session::from_raw(crate::fixtures::raw("air").unwrap(), Expect::default(), Path::new("/nonexistent")).items;
        for i in items.iter_mut().filter(|i| i.critical && i.status == NotChecked) {
            i.status = Pass;
        }
        assert_eq!(verdict(&items).0, Verdict::Buy);
        assert!(advisory(&items, false).is_some());
        items.iter_mut().find(|i| i.id == "erase").unwrap().status = Fail;
        assert_eq!(verdict(&items).0, Verdict::DoNotBuy);
    }

    #[test]
    fn merge_keeps_manual_but_never_locks() {
        let old = vec![item("a", "screen", "", Pass, "ok", ""), item("a", "activation_lock", "", Pass, "Tắt", "")];
        let new = vec![item("a", "screen", "", NotChecked, "", ""), item("a", "activation_lock", "", NotChecked, "", "")];
        let m = merge(new, &old);
        assert_eq!(m[0].status, Pass);
        assert_eq!(m[1].status, NotChecked);
    }

    #[test]
    fn erase_date_from_before_the_wipe_is_kept() {
        let before = item("g", "x_erase", "", Info, "05/07/2026 (176 ngày trước)", "a.");
        let after = |v: &str| item("g", "x_erase", "", Info, v, "b.");
        let m = merge(vec![after("28/12/2026 (0 ngày trước)")], &[before]);
        assert!(crate::i18n::render(&m[0].note, "en").contains("Previous check: 05/07/2026"));
        let again = merge(vec![after("29/12/2026 (0 ngày trước)")], &m);
        assert!(crate::i18n::render(&again[0].note, "en").contains("Previous check: 05/07/2026"));
        // The same date on a later day is not a change.
        let same = merge(vec![after("28/12/2026 (1 ngày trước)")], &[item("g", "x_erase", "", Info, "28/12/2026 (0 ngày trước)", "a.")]);
        assert_eq!((same[0].note.as_str(), same[0].prev.as_str()), ("b.", ""));
    }

    #[test]
    fn state_from_v010_still_loads() {
        let old = r#"{"expect":{"kind":"air","serial":""},"serial_read":"X","machine":"m","checked_at":"t",
            "items":[{"id":"screen","group":"g","title":"t","status":"pass","value":"v","note":"","critical":true}]}"#;
        let s: Session = serde_json::from_str(old).unwrap();
        assert_eq!(s.items[0].status, Pass);
    }

    fn status(v: &[Item], id: &str) -> Status {
        v.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("thiếu {id}")).status
    }

    #[test]
    fn every_model_family_blocks_buy_until_checked_and_marks_absent_parts() {
        use crate::fixtures;
        for name in fixtures::NAMES {
            let raw = fixtures::raw(name).unwrap();
            let items = pending_items(&raw.caps);
            assert!(items.iter().all(|i| matches!(i.status, NotChecked | Status::Na)), "{name}");
            assert_eq!(verdict(&items).0, Verdict::Incomplete, "{name}");
        }
        let of = |n: &str| pending_items(&fixtures::raw(n).unwrap().caps);
        for id in ["keyboard", "trackpad", "camera", "mic", "touchid"] {
            assert_eq!(status(&of("mini"), id), Status::Na, "{id}");
            assert_eq!(status(&of("air"), id), NotChecked, "{id}");
        }
        assert_eq!(status(&of("air"), "fan"), Status::Na);
        assert_eq!(status(&of("mini"), "fan"), NotChecked);
        assert_eq!(status(&of("imac"), "camera"), NotChecked);
        assert_eq!(status(&of("intel"), "touchid"), Status::Na);
    }

    /// Máy nào cũng phải ra báo cáo; số giả lập "khỏe" thì không được tự dưng có LỖI.
    #[test]
    fn healthy_fixtures_have_no_failures() {
        use crate::fixtures;
        for name in fixtures::NAMES {
            let s = Session::from_raw(fixtures::raw(name).unwrap(), Expect::default(), Path::new("/nonexistent"));
            let bad: Vec<_> = s.items.iter().filter(|i| i.status == Status::Fail).collect();
            assert!(bad.is_empty(), "{name}: {bad:?}");
            assert_eq!(verdict(&s.items).0, Verdict::Incomplete, "{name}");
        }
    }

    #[test]
    fn mac_mini_m4_has_no_phantom_hardware() {
        // macOS báo có Touch ID trên Mac mini dù máy không có cảm biến.
        let mut c = crate::fixtures::raw("mini").unwrap().caps;
        c.touch_id = true;
        let v = pending_items(&c);
        for id in ["touchid", "keyboard", "trackpad", "camera", "mic", "port_usba", "port_sd"] {
            assert_eq!(status(&v, id), Status::Na, "{id}");
        }
        for id in ["port_hdmi", "port_eth", "port_usbc_front1", "port_usbc_front2", "port_jack"] {
            assert_eq!(status(&v, id), NotChecked, "{id}");
        }
        let studio = pending_items(&crate::fixtures::raw("studio").unwrap().caps);
        for id in ["port_usba", "port_sd", "port_hdmi"] {
            assert_eq!(status(&studio, id), NotChecked, "{id}");
        }
    }

    /// Báo cáo của bản 0.2.2 trên máy tiếng Việt không được kéo kết quả sai sang lần quét mới.
    #[test]
    fn old_false_failures_are_not_carried_over() {
        let old = vec![item("g", "dev_mdm", "", Status::Fail, "Không", ""), item("g", "condition", "", Status::Fail, "Bình thường", "")];
        let new = vec![item("g", "dev_mdm", "", NotChecked, "", ""), item("g", "condition", "", NotChecked, "", "")];
        assert!(merge(new, &old).iter().all(|i| i.status == NotChecked));
    }

    #[test]
    fn critical_items_cannot_be_waved_away() {
        let mut s = session(pending_items(&Caps::default()));
        for id in ["icloud", "erase", "exterior", "screen", "keyboard"] {
            s.mark(id, Status::Na, "0/64 phím");
            assert_eq!(status(&s.items, id), NotChecked, "{id}");
        }
        s.mark("trackpad", Status::Na, "0/112 ô");
        let t = s.items.iter().find(|i| i.id == "trackpad").unwrap();
        assert_eq!((t.status, t.value.as_str()), (Status::Na, crate::i18n::t(BY_HAND_NA).as_str()));
    }

    #[test]
    fn firmware_result_survives_rescan() {
        let intel = crate::fixtures::raw("intel").unwrap().caps;
        let mut before = session(pending_items(&intel));
        before.mark("firmware", Status::Fail, "Yes");
        let after = merge(pending_items(&intel), &before.items);
        assert_eq!(status(&after, "firmware"), Status::Fail);
    }

    #[test]
    fn mismatch_survives_reopening_and_cleared_fields_stay_cleared() {
        let dir = std::env::temp_dir().join(format!("kt-test-{}", std::process::id()));
        let raw = || crate::fixtures::raw("air").unwrap();
        let typed = Expect { serial: "SAI".into(), ram: "8".into(), made: "03/2024".into(), ..Default::default() };
        Session::from_raw(raw(), typed, &dir).save(&dir).unwrap();
        let prefill = saved_expect(&dir, &raw().caps, "SAMPLE-AIR");
        assert_eq!((prefill.serial.as_str(), prefill.ram.as_str(), prefill.made.as_str()), ("SAI", "8", "03/2024"));
        let again = Session::from_raw(raw(), prefill, &dir);
        for id in ["serial", "ram"] {
            assert_eq!(status(&again.items, id), Status::Fail, "{id}");
        }
        Session::from_raw(raw(), Expect::default(), &dir).save(&dir).unwrap();
        assert!(saved_expect(&dir, &raw().caps, "SAMPLE-AIR").ram.is_empty());
        assert_eq!(status(&Session::from_raw(raw(), Expect::default(), &dir).items, "ram"), Status::Info);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_escape_translate_and_show_unchecked() {
        let s = session(pending_items(&Caps::default()));
        let h = s.html("en");
        assert!(h.contains("&lt;m&gt;") && h.contains("NOT CHECKED") && !h.contains("class=p>") && !h.contains('\x01'));
        assert!(s.html("vi").contains("CHƯA KIỂM") && s.html("vi").contains("<html lang=vi>"));
        let md = s.markdown("en");
        assert!(md.contains("| NOT CHECKED |") && md.contains("&lt;m>") && !md.contains('\x01'), "{md}");
    }

    #[test]
    fn a_v031_state_file_loads_and_is_translated() {
        let dir = std::env::temp_dir().join(format!("kt-legacy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"expect":{"ram":"8"},"serial_read":"SAMPLE-MINI","machine":"m","checked_at":"28/12/2026 10:00","items":[
            {"id":"screen","group":"9. Kiểm bằng tay","title":"Cổng xuất hình","status":"pass","value":"Đã xem đủ 6 màu","note":"(lần chạy trước) Cắm màn hình và xem các màu.","critical":true},
            {"id":"port_hdmi","group":"7. Kết nối","title":"HDMI","status":"na","value":"người kiểm xác nhận máy không có","note":"","critical":false},
            {"id":"x_erase","group":"6b","title":"t","status":"info","value":"05/07/2026 (1 ngày trước)","note":"a. Lần kiểm trước: 01/01/2026","critical":false}]}"#;
        std::fs::write(dir.join("MacMini-SAMPLE-MINI.json"), old).unwrap();
        let raw = crate::fixtures::raw("mini").unwrap();
        assert_eq!(saved_expect(&dir, &raw.caps, "SAMPLE-MINI").ram, "8");
        let s = Session::from_raw(raw, Expect::default(), &dir);
        let find = |id: &str| s.items.iter().find(|i| i.id == id).unwrap();
        let screen = find("screen");
        assert_eq!((screen.status, screen.old), (Status::Pass, true));
        assert_eq!(i18n::render(&screen.title, "en"), "Video output (colors on an external display)");
        assert_eq!(i18n::render(&Session::note_of(screen), "en"), "(previous run) Connect a display and view the colors.");
        assert_eq!(find("port_hdmi").value, t(BY_HAND_NA));
        assert_eq!(i18n::render(&screen.value, "en"), "Viewed all 6 colors");
        assert!(i18n::render(&find("x_erase").note, "en").contains("Previous check: 2026-01-01"));
        s.save(&dir).unwrap();
        assert!(dir.join("MacMini-SAMPLE-MINI.state.json").is_file() && dir.join("MacMini-SAMPLE-MINI.md").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
