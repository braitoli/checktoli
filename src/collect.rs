//! Thu thập dữ liệu (chỉ đọc) và đánh giá. Phần đánh giá nhận `Raw` nên test được bằng dữ liệu giả.
use crate::iokit::{self, Smart};
use crate::models::{self, Caps, Detected};
use crate::l10n;
use crate::model::{item, Item, Status, Status::*};
use crate::sys;
use crate::i18n::t;
use crate::{k, tr};
use serde::Deserialize;
use serde_json::Value;

/// Thông tin người mua nhập theo tin rao và vỏ hộp. Tất cả đều có thể để trống.
#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Expect {
    pub serial: String,
    /// Tháng sản xuất "MM/YYYY" nếu người mua đọc được
    pub made: String,
    pub chip: String,
    /// GB
    pub ram: String,
    /// GB
    pub ssd: String,
    /// "1" = nghiệm thu máy mới mua: số giờ chạy, dữ liệu đã ghi, chu kỳ pin phải gần như bằng không
    pub new_mac: String,
}

#[derive(Default)]
pub struct Battery {
    pub cycles: Option<i64>,
    pub max_capacity: Option<i64>,
    pub condition: Option<String>,
}

#[derive(Default, Clone)]
pub struct Raw {
    pub hardware: Option<Value>,
    pub power: Option<Vec<Value>>,
    pub disk_bytes: Option<u64>,
    pub smart_status: Option<String>,
    pub smart: Option<Smart>,
    pub ibridge: Option<Value>,
    /// Kết quả `profiles status -type enrollment`
    pub enrollment: Option<String>,
    pub hosts: Option<String>,
    /// Tên file panic; `None` = không đọc được thư mục log
    pub panics: Option<Vec<String>>,
    /// Số báo cáo crash của hệ thống (không tính Jetsam, .diag)
    pub crashes: Option<usize>,
    /// (ngày thiết lập macOS, số ngày đã qua)
    pub setup: Option<(String, u64)>,
    pub os_version: Option<String>,
    /// Số giờ chạy do bộ điều khiển pin đếm
    pub battery_hours: Option<u64>,
    /// Hôm nay, số ngày từ 1/1/1970
    pub today: Option<i64>,
    /// Số ngày từ mục cũ nhất trong lịch sử cài đặt
    pub first_install_days: Option<u64>,
    pub wifi: Option<Vec<Value>>,
    pub bluetooth: Option<Vec<Value>>,
    pub caps: Caps,
    /// Tổng số ổ trong và có ổ quay (HDD) hay không
    pub disks: usize,
    pub spinning: bool,
    /// Kết quả `csrutil status`
    pub sip: Option<String>,
    /// Kết quả `spctl --status`
    pub gatekeeper: Option<String>,
    /// Kết quả `nvram -p`
    pub nvram: Option<String>,
    /// Kết quả `launchctl print-disabled system`
    pub disabled_services: Option<String>,
    /// Installed configuration profiles by name; `None` = could not be read
    pub profiles: Option<Vec<String>>,
    /// Tên plist trong /Library/LaunchDaemons và /Library/LaunchAgents; `None` = không đọc được
    pub launch_items: Option<Vec<String>>,
    pub battery_ratio: Option<i64>,
}

/// Ổ vật lý trong máy (iMac Fusion có hai).
fn internal_disks() -> Vec<plist::Dictionary> {
    let list = sys::plist_out("/usr/sbin/diskutil", &["list", "-plist", "internal", "physical"]).and_then(|p| p.into_dictionary());
    let names: Vec<String> = list
        .and_then(|d| d.get("WholeDisks").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_string().map(String::from))
        .collect();
    names.iter().filter_map(|n| sys::plist_out("/usr/sbin/diskutil", &["info", "-plist", n])?.into_dictionary()).collect()
}

pub fn collect(touch_id: bool, step: &dyn Fn(&str)) -> Raw {
    step(&t("Identifying the Mac"));
    let hardware = sys::profiler("SPHardwareDataType").and_then(|v| v.into_iter().next());
    let mut ibridge = sys::profiler("SPiBridgeDataType").and_then(|v| v.into_iter().next());
    if let Some(b) = ibridge.as_mut() {
        l10n::ibridge(b);
    }
    let tb = sys::profiler("SPThunderboltDataType").unwrap_or_default();
    let tb_ports = tb.iter().filter(|b| b.get("receptacle_1_tag").is_some()).count();
    let get = |k: &str| hardware.as_ref().and_then(|h| h[k].as_str()).unwrap_or_default();
    let generation = models::marketing_name(get("machine_model"), get("chip_type").starts_with("Apple"));
    let caps = models::caps(&Detected { hardware: hardware.as_ref(), ibridge: ibridge.as_ref(), touch_id, tb_ports, generation });
    step(&t("Storage"));
    let disks = internal_disks();
    let size = |d: &plist::Dictionary| d.get("TotalSize").and_then(|v| v.as_unsigned_integer()).unwrap_or(0);
    let status = |d: &plist::Dictionary| d.get("SMARTStatus").and_then(|v| v.as_string()).map(String::from);
    let spinning = disks.iter().any(|d| d.get("SolidState").and_then(|v| v.as_boolean()) == Some(false));
    let smart_status = disks.iter().find_map(|d| status(d).filter(|s| s == "Failing")).or_else(|| disks.first().and_then(status));
    let total: u64 = disks.iter().map(size).sum();
    let smart = iokit::nvme_smart();
    step(&t("Battery and power"));
    let mut power = sys::profiler("SPPowerDataType");
    if let Some(p) = power.as_mut() {
        l10n::power(p);
    }
    let (battery_hours, battery_ratio) = (battery_hours(), battery_ratio());
    step(&t("Locks and security"));
    let enrollment = sys::stdout("/usr/bin/profiles", &["status", "-type", "enrollment"], 20);
    let hosts = std::fs::read_to_string("/etc/hosts").ok();
    let sip = sys::stdout("/usr/bin/csrutil", &["status"], 10);
    // `spctl` trả mã lỗi khi Gatekeeper tắt nên không đòi lệnh thành công.
    let gatekeeper = sys::run("/usr/sbin/spctl", &["--status"], 10).map(|o| o.stdout);
    let nvram = sys::stdout("/usr/sbin/nvram", &["-p"], 10);
    let disabled_services = sys::stdout("/bin/launchctl", &["print-disabled", "system"], 10);
    let launch_items = launch_items();
    // Unlike `profiles list`, this needs no administrator password.
    let profiles = sys::profiler("SPConfigurationProfileDataType").map(|v| profile_names(&v));
    step(&t("Error and install history"));
    let panics = system_reports(is_panic);
    let crashes = system_reports(is_crash).map(|v| v.len());
    let setup = setup_date();
    let os_version = sys::stdout("/usr/bin/sw_vers", &["-productVersion"], 10).map(|s| s.trim().into());
    let first_install_days = first_install_days();
    step(&t("Wi-Fi and Bluetooth"));
    let wifi = sys::profiler("SPAirPortDataType");
    let bluetooth = sys::profiler("SPBluetoothDataType");
    Raw {
        hardware,
        power,
        disk_bytes: (total > 0).then_some(total),
        smart_status,
        smart,
        ibridge,
        enrollment,
        hosts,
        panics,
        crashes,
        setup,
        os_version,
        battery_hours,
        today: unix_now().map(|s| (s / 86400) as i64),
        first_install_days,
        wifi,
        bluetooth,
        caps,
        disks: disks.len(),
        spinning,
        sip,
        gatekeeper,
        nvram,
        disabled_services,
        launch_items,
        profiles,
        battery_ratio,
    }
}

/// Profile names from `system_profiler`: sections holding `_items`.
fn profile_names(sections: &[Value]) -> Vec<String> {
    sections.iter().flat_map(|s| match s["_items"].as_array() {
        Some(items) => items.iter().filter_map(|i| i["_name"].as_str().map(String::from)).collect(),
        None => s["_name"].as_str().map(String::from).into_iter().collect::<Vec<_>>(),
    }).collect()
}

/// Dịch vụ nền cài thêm (không phải của macOS): công cụ quản trị và công cụ che MDM đều nằm ở đây.
fn launch_items() -> Option<Vec<String>> {
    let mut names = Vec::new();
    for dir in ["/Library/LaunchDaemons", "/Library/LaunchAgents"] {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(n) = n.strip_suffix(".plist") {
                names.push(n.to_string());
            }
        }
    }
    names.sort();
    names.dedup();
    Some(names)
}

/// Dung lượng tối đa theo bộ điều khiển pin, dùng khi macOS không báo phần trăm (Mac Intel).
fn battery_ratio() -> Option<i64> {
    let list = sys::plist_out("/usr/sbin/ioreg", &["-a", "-r", "-c", "AppleSmartBattery"])?.into_array()?;
    let d = list.first()?.as_dictionary()?;
    let n = |k: &str| d.get(k).and_then(|v| v.as_signed_integer());
    ratio(n("AppleRawMaxCapacity").or_else(|| n("MaxCapacity")), n("DesignCapacity"))
}

/// Trên Apple Silicon `MaxCapacity` là phần trăm (100), không phải mAh: bỏ qua.
fn ratio(max: Option<i64>, design: Option<i64>) -> Option<i64> {
    match (max, design) {
        (Some(m), Some(d)) if m > 200 && d > 200 => Some((m * 100 + d / 2) / d),
        _ => None,
    }
}

/// Tên file báo cáo lỗi của hệ thống (không đụng tới thư mục người dùng).
fn system_reports(keep: fn(&str) -> bool) -> Option<Vec<String>> {
    let base = "/Library/Logs/DiagnosticReports";
    let mut names = Vec::new();
    for dir in [base.to_string(), format!("{base}/Retired")] {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) if dir.ends_with("Retired") => continue,
            Err(_) => return None,
        };
        names.extend(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| keep(n)));
    }
    Some(names)
}

pub fn is_panic(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".panic") || n.starts_with("panic-") || n.starts_with("panic_") || n.starts_with("kernel_") || n.ends_with(".gpurestart")
}

pub fn is_crash(name: &str) -> bool {
    let n = name.to_lowercase();
    (n.ends_with(".ips") || n.ends_with(".crash")) && !is_panic(name) && !n.starts_with("jetsam")
}

fn setup_date() -> Option<(String, u64)> {
    let m = std::fs::metadata("/private/var/db/.AppleSetupDone").ok()?.modified().ok()?;
    let secs = m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let date = sys::stdout("/bin/date", &["-r", &secs.to_string(), "+%Y-%m-%d"], 5)?;
    Some((date.trim().into(), m.elapsed().ok()?.as_secs() / 86400))
}

fn unix_now() -> Option<u64> {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// `TotalOperatingTime` nằm ở nút con của pin, vị trí tùy đời macOS nên tìm đệ quy.
fn battery_hours() -> Option<u64> {
    fn find(v: &plist::Value) -> Option<u64> {
        match v {
            plist::Value::Dictionary(d) => d.get("TotalOperatingTime").and_then(|x| x.as_unsigned_integer()).or_else(|| d.values().find_map(find)),
            plist::Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    find(&sys::plist_out("/usr/sbin/ioreg", &["-a", "-r", "-c", "AppleSmartBattery", "-l"])?).filter(|h| *h > 0)
}

fn first_install_days() -> Option<u64> {
    let list = sys::profiler("SPInstallHistoryDataType")?;
    // "2026-07-05T06:45:11Z"
    let first = list.iter().filter_map(|x| x["install_date"].as_str()).min()?;
    let part = |r: std::ops::Range<usize>| first.get(r)?.parse::<i64>().ok();
    let day = crate::reset::days_from_civil(part(0..4)?, part(5..7)?, part(8..10)?);
    u64::try_from((unix_now()? / 86400) as i64 - day).ok()
}

fn s<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    path.split('/').try_fold(v, |v, k| v.get(k))?.as_str()
}

fn section<'a>(v: &'a Option<Vec<Value>>, name: &str) -> Option<&'a Value> {
    v.as_ref()?.iter().find(|x| x["_name"] == name)
}

/// Dung lượng SSD danh nghĩa (GB) gần nhất.
pub fn nominal_gb(bytes: u64) -> u64 {
    let gb = bytes as f64 / 1e9;
    [64, 128, 256, 512, 1000, 2000, 3000, 4000, 8000, 16000]
        .into_iter()
        .min_by(|a, b| (*a as f64 - gb).abs().total_cmp(&(*b as f64 - gb).abs()))
        .unwrap()
}

pub fn evaluate(raw: &Raw, exp: &Expect) -> Vec<Item> {
    let mut v = Vec::new();
    identity(&mut v, raw, exp);
    locks(&mut v, raw);
    security(&mut v, raw);
    battery(&mut v, raw);
    ssd(&mut v, raw);
    if exp.new_mac == "1" {
        brand_new(&mut v, raw);
    }
    history(&mut v, raw);
    crate::reset::evaluate(&mut v, raw, exp);
    radios(&mut v, raw);
    v
}

/// Máy mới nguyên hộp chỉ chạy thử ở nhà máy: vượt các mức rộng tay này thì hỏi lại nơi bán.
fn brand_new(v: &mut [Item], raw: &Raw) {
    let used = |id: &str, v: &mut [Item]| {
        if let Some(i) = v.iter_mut().find(|i| i.id == id && i.status != Fail) {
            i.status = Warn;
            i.note = t("Unusually high for a new Mac: it may have been used, displayed or returned.");
        }
    };
    if let Some(m) = &raw.smart {
        if m.power_on_hours > 50 {
            used("usage", v);
        }
        if m.tb_written > 1.0 {
            used("tbw", v);
        }
    }
    if battery_values(&raw.power).cycles.is_some_and(|c| c > 10) {
        used("cycles", v);
    }
}

/// Thị trường bán theo chữ đứng trước "/A" của Model Number (vd "MU9D3CH/A"). Mã lạ thì nói là không rõ.
pub fn market(model_number: &str) -> Option<(&str, String)> {
    const MARKETS: &[(&str, &str)] = &[
        ("VN", k!("Vietnam")), ("SA", k!("Southeast Asia (indicative)")), ("LL", k!("United States")), ("CH", k!("Mainland China")),
        ("ZP", k!("Hong Kong / Macao")), ("ZA", k!("Singapore")), ("KH", k!("South Korea")), ("TA", k!("Taiwan")), ("TH", k!("Thailand")),
        ("HN", k!("India")), ("PP", k!("Philippines")), ("ID", k!("Indonesia")), ("AB", k!("Middle East")), ("BZ", k!("Brazil")), ("ZD", k!("Europe")),
        ("ZE", k!("Europe")), ("FN", k!("France")), ("RU", k!("Russia")), ("TU", k!("Turkey")), ("JA", k!("Japan")), ("J", k!("Japan")), ("X", k!("Australia / New Zealand")),
        ("B", k!("United Kingdom")), ("D", k!("Germany")), ("F", k!("France")), ("C", k!("Canada")), ("E", k!("Mexico")), ("T", k!("Italy")), ("Y", k!("Spain")),
    ];
    let part = model_number.split_once('/')?.0;
    let end = |n: usize| part.len().checked_sub(n).and_then(|i| part.get(i..));
    // Mã bán lẻ chuẩn dài 5 ký tự rồi tới mã nước. Mã đặt cấu hình riêng (Z...) dài khác: dò đuôi đã biết.
    let code = if part.starts_with('Z') && part.len() > 7 {
        MARKETS.iter().find_map(|(c, _)| end(c.len()).filter(|e| e == c))?
    } else {
        part.get(5..).filter(|c| !c.is_empty())?
    };
    Some((code, MARKETS.iter().find(|(c, _)| *c == code).map_or_else(|| t("unknown market"), |m| t(m.1))))
}

fn first_number(s: &str) -> Option<u64> {
    s.split(|c: char| !c.is_ascii_digit()).find(|w| !w.is_empty())?.parse().ok()
}

/// Dòng chip: "M3 Pro" (đúng cả hậu tố) hoặc "i5", "Xeon"... của Intel. Không thấy thì None.
fn chip_family(s: &str) -> Option<String> {
    let s = s.to_lowercase();
    let words: Vec<&str> = s.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    for (i, w) in words.iter().enumerate() {
        if w.len() == 2 && w.starts_with('m') && w.as_bytes()[1].is_ascii_digit() {
            let suffix = words.get(i + 1).filter(|x| matches!(**x, "pro" | "max" | "ultra"));
            return Some(suffix.map_or(w.to_string(), |x| format!("{w} {x}")));
        }
        if matches!(*w, "i3" | "i5" | "i7" | "i9" | "xeon") {
            return Some(w.to_string());
        }
    }
    None
}

fn chip_matches(machine: &str, want: &str) -> Option<bool> {
    let want = chip_family(want)?;
    Some(chip_family(machine) == Some(want))
}

fn identity(v: &mut Vec<Item>, raw: &Raw, exp: &Expect) {
    #[allow(non_snake_case)]
    let G = &format!("1. {}", t("Identification"));
    let hw = |k: &str| raw.hardware.as_ref().and_then(|h| s(h, k)).map(str::to_string);
    // Ô tin rao để trống: chỉ hiện số đọc được, không chấm. `ok` trả None khi không hiểu ô nhập.
    let check = |v: &mut Vec<Item>, id: &str, title: String, val: Option<String>, want: &str, ok: &dyn Fn(&str, &str) -> Option<bool>| {
        let want = want.trim();
        v.push(match val {
            Some(x) if want.is_empty() => item(G, id, title, Info, x, t("Compare with the listing and the receipt.")),
            Some(x) => match ok(&x, want) {
                Some(true) => item(G, id, title, Pass, x, t("Matches what you entered.")).crit(),
                Some(false) => item(G, id, title, Fail, x, tr!("The listing says: {0}. Does not match.", want)).crit(),
                None => item(G, id, title, NotChecked, x, tr!("Could not understand \"{0}\": choose Edit listing details and enter it again.", want)),
            },
            None => item(G, id, title, NotChecked, t("could not be read"), "").crit(),
        });
    };
    let model = hw("machine_name").map(|n| format!("{n} ({})", hw("machine_model").unwrap_or_default()));
    check(v, "model", t("Model line"), model, "", &|_, _| Some(true));
    let chip = hw("chip_type").or_else(|| {
        hw("cpu_type").map(|c| match hw("current_processor_speed") {
            Some(speed) => format!("{c} {speed}"),
            None => c,
        })
    });
    check(v, "chip", "Chip".into(), chip, &exp.chip, &chip_matches);
    check(v, "ram", "RAM".into(), hw("physical_memory"), &exp.ram, &|x, want| Some(first_number(x)? == first_number(want)?));
    check(v, "ssd_size", t("Internal drive size"), raw.disk_bytes.map(|b| format!("{} GB", nominal_gb(b))), &exp.ssd, &|x, want| {
        let n = first_number(want)?;
        let gb = if want.to_lowercase().contains('t') { n * 1000 } else { n };
        // Người bán ghi 500 hay 512 đều là một cỡ ổ.
        (32..=64000).contains(&gb).then(|| first_number(x) == Some(nominal_gb(gb * 1_000_000_000)))
    });
    let serial = hw("serial_number");
    let want = exp.serial.trim().to_uppercase();
    v.push(match (&serial, want.is_empty()) {
        (Some(x), false) if x.to_uppercase() == want => item(G, "serial", t("Serial number"), Pass, x.clone(), t("Matches the serial you entered.")).crit(),
        (Some(x), false) => item(G, "serial", t("Serial number"), Fail, x.clone(), tr!("DIFFERS from the serial on the box / listing ({0}).", want)).crit(),
        (Some(x), true) => item(G, "serial", t("Serial number"), Info, x.clone(), t("Enter the serial from the box or the bottom of the Mac to compare.")),
        (None, _) => item(G, "serial", t("Serial number"), NotChecked, t("could not be read"), "").crit(),
    });
    if let Some(m) = hw("model_number") {
        let (st, note) = match m.chars().next() {
            Some('F') => (Warn, t("Starts with F: a refurbished Mac. It should cost less than a retail unit.")),
            Some('N') => (Warn, t("Starts with N: a warranty replacement unit. Ask where it came from.")),
            Some('M') => (Info, t("Starts with M: a retail unit.")),
            _ => (Info, t("For reference.")),
        };
        let sold = market(&m).map(|(code, name)| tr!("{0} · code {1}/A: {2}", m, code, name)).unwrap_or_else(|| m.clone());
        v.push(item(G, "part_number", t("Configuration code (Model Number)"), st, sold, note));
    }
}

fn locks(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("2. {}", t("Locks"));
    let hw = raw.hardware.as_ref();
    let known_old = raw.hardware.is_some() && !raw.caps.secure_chip() && !raw.caps.family.is_empty();
    v.push(match hw.and_then(|h| s(h, "activation_lock_status")) {
        Some("activation_lock_disabled") => item(G, "activation_lock", "Activation Lock", Pass, t("Off"), ""),
        Some("activation_lock_enabled") => item(G, "activation_lock", "Activation Lock", Fail, t("ON"),
            t("The seller must turn off Find My and sign out of iCloud, then run this again. Do not pay while it is locked.")),
        None if known_old => item(G, "activation_lock", "Activation Lock", Na, t("this model has no T2 chip"), t("Still make sure the seller has signed out of iCloud and turned off Find My.")),
        other => item(G, "activation_lock", "Activation Lock", NotChecked, other.map_or_else(|| t("could not be read"), str::to_string), ""),
    }
    .crit());
    let line = |key: &str| {
        raw.enrollment.as_deref()?.lines().find_map(|l| l.trim().strip_prefix(key)).map(|x| x.trim().to_string())
    };
    v.push(match (line("Enrolled via DEP:"), line("MDM enrollment:")) {
        (Some(d), Some(m)) if d.starts_with("No") && m.starts_with("No") => item(G, "mdm", t("Remote management MDM/DEP (on this Mac)"), Pass, "DEP: No, MDM: No",
            t("This only reflects what is installed now. Only erasing and re-activating proves the serial belongs to no organization.")),
        (Some(d), Some(m)) => item(G, "mdm", t("Remote management MDM/DEP (on this Mac)"), Fail, format!("DEP: {d}, MDM: {m}"), t("An organization manages this Mac. Do not buy.")),
        _ => item(G, "mdm", t("Remote management MDM/DEP (on this Mac)"), NotChecked, t("could not be read"), ""),
    }
    .crit());
    v.push(match raw.hosts.as_deref() {
        Some(h) => {
            let bad: Vec<&str> = h.lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .filter(|l| ["albert.apple.com", "iprofiles.apple.com", "mdmenrollment.apple.com", "deviceenrollment.apple.com", "gdmf.apple.com"].iter().any(|d| l.contains(d)))
                .collect();
            if bad.is_empty() {
                item(G, "hosts", t("/etc/hosts blocking Apple servers"), Pass, t("Not blocked"), "")
            } else {
                item(G, "hosts", t("/etc/hosts blocking Apple servers"), Fail, bad.join(" | "), t("A trick used to hide MDM/activation locks. Do not buy."))
            }
        }
        None => item(G, "hosts", t("/etc/hosts blocking Apple servers"), NotChecked, t("could not be read"), ""),
    }
    .crit());
    let title = &t("macOS MDM enrollment services disabled");
    v.push(match raw.disabled_services.as_deref().filter(|s| s.contains("disabled services")) {
        Some(out) => {
            let off = blocked_mdm_services(out);
            if off.is_empty() {
                item(G, "mdm_block", title, Pass, t("No"), "")
            } else {
                item(G, "mdm_block", title, Warn, off.join(", "), t("macOS does not disable these by default: MDM bypass tricks do. Erase the Mac, re-activate it online and check again."))
            }
        }
        None => item(G, "mdm_block", title, NotChecked, t("could not be read"), ""),
    });
    let title = &t("Configuration profiles");
    v.push(match &raw.profiles {
        Some(p) if p.is_empty() => item(G, "config_profiles", title, Pass, t("none"), ""),
        Some(p) => item(G, "config_profiles", title, Warn, p.join(", "), t("A used Mac should have no configuration profiles. Ask the seller to remove them, or erase the Mac and check again.")),
        None => item(G, "config_profiles", title, NotChecked, t("could not be read"), ""),
    });
    let title = &t("Added background services");
    v.push(match &raw.launch_items {
        Some(l) if l.is_empty() => item(G, "third_party", title, Info, t("none"), ""),
        Some(l) => item(G, "third_party", title, Info, format!("{}: {}", l.len(), l.join(", ")),
            t("Usually normal software. Ask the seller about names tied to device management (jamf, mosyle, kandji, intune...).")),
        None => item(G, "third_party", title, NotChecked, t("could not be read"), ""),
    });
}

/// Chỉ tính đúng các dịch vụ đăng ký thiết bị; `mdmclient.daemon.runatboot` bị tắt sẵn trên mọi máy.
fn blocked_mdm_services(out: &str) -> Vec<String> {
    const WATCH: [&str; 4] = ["com.apple.ManagedClient", "com.apple.ManagedClient.enroll", "com.apple.ManagedClient.cloudconfigurationd", "com.apple.ManagedClient.startup"];
    out.lines()
        .filter_map(|l| l.trim().split_once("=>"))
        .filter(|(_, state)| matches!(state.trim(), "disabled" | "true"))
        .map(|(name, _)| name.trim().trim_matches('"'))
        .filter(|name| WATCH.contains(name))
        .map(String::from)
        .collect()
}

fn security(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("3. {}", t("Security, parts, condition"));
    let get = |k: &str| raw.ibridge.as_ref().and_then(|b| s(b, k));
    let no_chip = !raw.caps.secure_chip() && !raw.caps.family.is_empty();
    // `csrutil` luôn trả tiếng Anh và có cả trên máy không có chip T2 nên được ưu tiên cho SIP.
    let csrutil = raw.sip.as_deref().and_then(|x| {
        if x.contains("status: enabled.") { Some("Enabled") } else if x.contains("status: disabled") { Some("Disabled") } else { None }
    });
    // Chỉ chấm theo giá trị biết rõ: chữ lạ là CHƯA KIỂM, không tự thành cảnh báo hay lỗi.
    let mut add = |id: &str, title: String, value: Option<&str>, keys: &[&str], bad: Status, note: String| {
        v.push(match value {
            Some(x) if x.trim() == keys[0] => item(G, id, &title, Pass, l10n::word(x), ""),
            Some(x) if keys.contains(&x.trim()) => item(G, id, &title, bad, l10n::word(x), &note),
            Some(x) => item(G, id, &title, NotChecked, x, t("Unrecognized value from macOS: see System Information > Controller.")),
            None if no_chip && id != "sip" => item(G, id, &title, Na, t("this Mac has no T2 chip"), ""),
            None => item(G, id, &title, NotChecked, t("could not be read"), ""),
        });
    };
    add("secure_boot", "Secure Boot".into(), get("ibridge_secure_boot"), l10n::SECURE_BOOT, Warn, t("Startup security has been lowered (third-party kernels or a modified system)."));
    add("sip", "System Integrity Protection".into(), csrutil.or(get("ibridge_sb_sip")), l10n::ENABLED, Warn, t("SIP is off: the Mac has been tampered with."));
    add("ssv", "Signed System Volume".into(), get("ibridge_sb_ssv"), l10n::ENABLED, Warn, t("The system volume is no longer signed."));
    add("kext", t("All kernel extensions allowed"), get("ibridge_sb_other_kext"), l10n::NO_YES, Warn, t("Third-party extensions have been allowed."));
    add("dev_mdm", t("Boot-level MDM permission"), get("ibridge_sb_device_mdm"), l10n::NO_YES, Fail, t("A sign the Mac belongs to an organization (ADE)."));

    let title = "Gatekeeper";
    v.push(match raw.gatekeeper.as_deref().map(str::trim) {
        Some("assessments enabled") => item(G, "gatekeeper", title, Pass, t("On"), ""),
        Some("assessments disabled") => item(G, "gatekeeper", title, Warn, t("Turned off"), t("The Mac was changed to run software of unknown origin.")),
        _ => item(G, "gatekeeper", title, NotChecked, t("could not be read"), ""),
    });
    let title = &t("Boot arguments (NVRAM boot-args)");
    v.push(match raw.nvram.as_deref() {
        Some(all) => match all.lines().find_map(|l| l.strip_prefix("boot-args\t")).map(str::trim).filter(|a| !a.is_empty()) {
            None => item(G, "boot_args", title, Pass, t("not set"), ""),
            Some(a) if ["amfi", "cs_enforcement_disable", "kext-dev-mode"].iter().any(|k| a.contains(k)) => {
                item(G, "boot_args", title, Warn, a, t("This argument disables a macOS protection: the Mac has been tampered with."))
            }
            Some(a) => item(G, "boot_args", title, Info, a, t("A normal Mac usually does not set this.")),
        },
        None => item(G, "boot_args", title, NotChecked, t("could not be read"), ""),
    });
}

pub fn battery_values(power: &Option<Vec<Value>>) -> Battery {
    let h = section(power, "spbattery_information").and_then(|b| b.get("sppower_battery_health_info"));
    Battery {
        cycles: h.and_then(|h| h["sppower_battery_cycle_count"].as_i64()),
        // "91%" hoặc "91 %" tùy ngôn ngữ.
        max_capacity: h.and_then(|h| s(h, "sppower_battery_health_maximum_capacity")).and_then(first_number).map(|n| n as i64),
        condition: h.and_then(|h| s(h, "sppower_battery_health")).map(String::from),
    }
}

fn battery(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("4. {}", t("Battery and charger"));
    let mut b = battery_values(&raw.power);
    // Chỉ coi là "không có pin" khi chắc đây là máy để bàn.
    if !raw.caps.laptop && !raw.caps.family.is_empty() && b.cycles.is_none() {
        v.push(item(G, "battery", t("Battery"), Na, tr!("{0} has no battery", raw.caps.family), ""));
        return;
    }
    let computed = b.max_capacity.is_none() && raw.battery_ratio.is_some();
    b.max_capacity = b.max_capacity.or(raw.battery_ratio);
    v.push(match b.cycles {
        Some(c) => {
            let st = if c > 1000 { Fail } else if c > 300 { Warn } else { Pass };
            item(G, "cycles", t("Charge cycles"), st, c.to_string(), t("Designed for 1000 cycles. Above 300: ask for a lower price."))
        }
        None => item(G, "cycles", t("Charge cycles"), NotChecked, t("could not be read"), ""),
    }
    .crit());
    v.push(match b.max_capacity {
        Some(p) => {
            let st = if p < 80 { Fail } else if p < 90 { Warn } else { Pass };
            let how = if computed { format!(" {}", t("Computed from the battery controller, may be off by a few percent.")) } else { String::new() };
            item(G, "capacity", t("Battery maximum capacity"), st, format!("{p}%"), format!("{}{how}", t("Below 80% the battery needs replacing.")))
        }
        None => item(G, "capacity", t("Battery maximum capacity"), NotChecked, t("could not be read"), ""),
    }
    .crit());
    v.push(match b.condition.as_deref() {
        Some(c @ ("Good" | "Normal")) => item(G, "condition", t("Battery condition"), Pass, l10n::word(c), ""),
        Some(c @ ("Fair" | "Replace Soon")) => item(G, "condition", t("Battery condition"), Warn, l10n::word(c), t("The battery has degraded.")),
        Some(c) if l10n::BATTERY.contains(&c) => item(G, "condition", t("Battery condition"), Fail, l10n::word(c), t("macOS recommends servicing the battery.")),
        Some(c) => item(G, "condition", t("Battery condition"), NotChecked, c, t("Unrecognized value from macOS: see Settings > Battery > Battery Health.")),
        None => item(G, "condition", t("Battery condition"), NotChecked, t("could not be read"), ""),
    });
    let chg = section(&raw.power, "sppower_ac_charger_information");
    v.push(match chg.and_then(|c| s(c, "sppower_battery_charger_connected")) {
        Some("TRUE") => {
            let w: u32 = chg.and_then(|c| s(c, "sppower_ac_charger_watts")).and_then(|x| x.parse().ok()).unwrap_or(0);
            let st = if w == 0 { NotChecked } else { Info };
            item(G, "charger", t("Connected charger"), st, format!("{w} W"), t("Compare with the wattage shipped with this model. Inspect the logo, cable and plug yourself."))
        }
        _ => item(G, "charger", t("Connected charger"), NotChecked, t("no charger connected"), t("Plug in the included charger, then scan again.")),
    });
}

fn ssd(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("5. {}", t("SSD"));
    v.push(match raw.smart_status.as_deref() {
        Some("Verified") => item(G, "smart_status", "SMART (macOS)", Pass, l10n::word("Verified"), ""),
        Some("Failing") => item(G, "smart_status", "SMART (macOS)", Fail, l10n::word("Failing"), t("The drive is about to fail.")),
        Some("Not Supported") => item(G, "smart_status", "SMART (macOS)", Na, t("this drive does not report SMART"), ""),
        other => item(G, "smart_status", "SMART (macOS)", NotChecked, other.map_or_else(|| t("could not be read"), str::to_string), ""),
    }
    .crit());
    if raw.spinning {
        v.push(item(G, "hdd", t("Spinning hard drive (HDD)"), Warn, tr!("has a spinning drive, {0} internal drives", raw.disks),
            t("Old spinning drives fail easily and are slow. Also run Disk Utility > First Aid.")));
    }
    let Some(m) = &raw.smart else {
        // Apple Silicon và T2 luôn dùng NVMe: không đọc được là thiếu dữ liệu. Ổ SATA thì không có log này.
        let it = item(G, "wear", t("SSD wear"), NotChecked, t("could not read the NVMe SMART log"), t("SATA and spinning drives do not have this log."));
        v.push(if raw.caps.secure_chip() || raw.caps.family.is_empty() { it.crit() } else { it });
        return;
    };
    let spare_bad = m.spare < m.spare_threshold;
    v.push(item(G, "wear", t("SSD wear (percentage used)"),
        if m.percent_used >= 80 { Fail } else if m.percent_used >= 20 { Warn } else { Pass },
        tr!("{0}% of rated life used", m.percent_used), t("20% or more on a Mac only a few years old means very heavy use.")).crit());
    v.push(item(G, "critical_warning", t("SSD warning flags"),
        if m.critical_warning != 0 || spare_bad { Fail } else { Pass },
        tr!("flags {0}, spare {1}% (threshold {2}%)", format!("0x{:02x}", m.critical_warning), m.spare, m.spare_threshold), ""));
    v.push(item(G, "media_errors", t("SSD data errors"), if m.media_errors > 0 { Fail } else { Pass },
        m.media_errors.to_string(), t("Media and data integrity errors.")));
    // Ngưỡng theo dung lượng: 100 TB cho mỗi 256 GB.
    let heavy = 100.0 * raw.disk_bytes.map_or(1.0, |b| nominal_gb(b) as f64 / 256.0).max(0.5);
    v.push(item(G, "tbw", t("Total data written"), if m.tb_written > heavy { Warn } else { Pass },
        tr!("{0} TB written, {1} TB read", format!("{:.1}", m.tb_written), format!("{:.1}", m.tb_read)), tr!("Warns above {0} TB written for a drive of this size.", format!("{heavy:.0}"))));
    v.push(item(G, "usage", t("Usage time"), Info, tr!("{0} hours on, {1} power cycles", m.power_on_hours, m.power_cycles),
        t("Few hours compared with the Mac's age is normal: the SSD does not count sleep.")));
    if let Some(deg) = m.temp_c {
        v.push(item(G, "ssd_temp", t("SSD temperature"), Info, format!("{deg}°C"), t("Measured during the scan, with almost no load.")));
    }
    // Máy để bàn không có pin: rút điện hay cúp điện lần nào cũng được đếm, nên con số cao không nói lên gì.
    let desktop = !raw.caps.laptop && !raw.caps.family.is_empty();
    let (st, note) = if desktop {
        (Info, k!("Desktops have no battery, so every power cut or unplug is counted: for reference only."))
    } else {
        (if m.unsafe_shutdowns > 50 { Warn } else { Info }, k!("Includes power loss, holding the power button and freezes, which cannot be told apart. Above 50: ask the seller."))
    };
    v.push(item(format!("6. {}", t("Error history")), "shutdowns", t("Unsafe shutdowns (counted by the SSD)"), st, tr!("{0} times", m.unsafe_shutdowns), t(note)));
}

fn history(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("6. {}", t("Error history"));
    let young = raw.setup.as_ref().is_none_or(|(_, days)| *days < 14);
    let since = raw.setup.as_ref().map(|(d, n)| tr!("macOS was set up on {0} ({1} days ago)", d, n)).unwrap_or_else(|| t("macOS setup date unknown"));
    v.push(match &raw.panics {
        None => item(G, "panics", t("Kernel panic / GPU restart"), NotChecked, t("this account cannot read system logs"),
            t("Run the app from an administrator account, or use the advanced check button.")),
        Some(p) if !p.is_empty() => item(G, "panics", t("Kernel panic / GPU restart"), if p.len() >= 3 { Fail } else { Warn },
            tr!("{0} files: {1}", p.len(), p.iter().take(5).cloned().collect::<Vec<_>>().join(", ")), since.clone()),
        Some(_) if young => item(G, "panics", t("Kernel panic / GPU restart"), NotChecked, t("history too short"),
            tr!("{0}. Freshly erased, so an empty log proves nothing.", since)),
        Some(_) => item(G, "panics", t("Kernel panic / GPU restart"), Pass, t("No panic files found"), tr!("{0}. macOS only keeps recent logs.", since)),
    });
    let note = &t("System crash reports are only counted for reference. Logs cannot prove hardware faults that do not cause a panic: rely on Apple Diagnostics and the stress test.");
    v.push(match raw.crashes {
        Some(n) => item(G, "crashes", t("System crash reports"), Info, tr!("{0} files", n), note),
        None => item(G, "crashes", t("System crash reports"), NotChecked, t("could not be read"), note),
    });
}

fn radios(v: &mut Vec<Item>, raw: &Raw) {
    #[allow(non_snake_case)]
    let G = &format!("7. {}", t("Connectivity"));
    let iface = raw.wifi.as_ref().and_then(|w| w.first()).and_then(|w| w["spairport_airport_interfaces"].as_array())
        .and_then(|a| a.iter().find(|i| i.get("spairport_wireless_card_type").is_some()));
    v.push(match iface {
        Some(i) => {
            // Chỉ đếm số mạng nhìn thấy, không lưu tên mạng.
            let near = i["spairport_airport_other_local_wireless_networks"].as_array().map_or(0, |a| a.len())
                + i.get("spairport_current_network_information").is_some() as usize;
            if near > 0 {
                item(G, "wifi", "Wi-Fi", Pass, tr!("sees {0} networks", near), "")
            } else {
                item(G, "wifi", "Wi-Fi", NotChecked, t("Wi-Fi card present but no networks seen"), t("Turn Wi-Fi on and scan again; still 0 networks means an antenna fault."))
            }
        }
        None if raw.wifi.is_some() => item(G, "wifi", "Wi-Fi", Fail, t("no Wi-Fi card found"), ""),
        None => item(G, "wifi", "Wi-Fi", NotChecked, t("could not be read"), ""),
    });
    let bt = raw.bluetooth.as_ref().and_then(|b| b.first()).and_then(|b| b.get("controller_properties"));
    v.push(match bt.and_then(|c| s(c, "controller_state")) {
        Some("attrib_on") => item(G, "bluetooth", "Bluetooth", Pass, t("Enabled"), t("Try pairing a headset or a mouse.")),
        Some(_) => item(G, "bluetooth", "Bluetooth", NotChecked, t("off"), t("Turn Bluetooth on and scan again.")),
        None => item(G, "bluetooth", "Bluetooth", NotChecked, t("could not be read"), ""),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{verdict, Verdict};
    use serde_json::json;

    fn status(v: &[Item], id: &str) -> Status {
        v.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("thiếu {id}")).status
    }

    fn mini() -> (Raw, Expect) {
        let raw = Raw {
            hardware: Some(json!({"machine_name":"Mac mini","machine_model":"Mac16,10","chip_type":"Apple M4","physical_memory":"16 GB",
                "serial_number":"ABC123","activation_lock_status":"activation_lock_disabled"})),
            disk_bytes: Some(251_000_193_024),
            smart_status: Some("Verified".into()),
            smart: Some(iokit::parse_smart(&{ let mut d = [0u8; 512]; d[3] = 100; d[4] = 99; d })),
            enrollment: Some("Enrolled via DEP: No\nMDM enrollment: No\n".into()),
            hosts: Some("127.0.0.1 localhost\n# 0.0.0.0 iprofiles.apple.com\n".into()),
            panics: Some(vec![]),
            profiles: Some(vec![]),
            setup: Some(("01/01/2026".into(), 300)),
            ..Default::default()
        };
        let mut raw = raw;
        raw.caps = crate::models::tests::of("Mac mini", "Mac16,10", Some("Apple M4"), None);
        (raw, Expect { serial: "abc123".into(), chip: "M4".into(), ram: "16".into(), ssd: "256".into(), ..Default::default() })
    }

    #[test]
    fn clean_mini() {
        let (raw, exp) = mini();
        let v = evaluate(&raw, &exp);
        assert_eq!(status(&v, "battery"), Na);
        for id in ["chip", "ram", "ssd_size", "serial", "activation_lock", "mdm", "hosts", "wear", "panics"] {
            assert_eq!(status(&v, id), Pass, "{id}");
        }
        assert_eq!(verdict(&v).0, Verdict::Buy);
    }

    #[test]
    fn healthy_desktop_is_not_warned_for_power_cuts_and_unknown_words_never_fail() {
        let (mut raw, exp) = mini();
        let mut d = [0u8; 512];
        (d[3], d[4], d[144]) = (100, 99, 70);
        raw.smart = Some(iokit::parse_smart(&d));
        raw.ibridge = Some(json!({"ibridge_secure_boot": "?", "ibridge_sb_device_mdm": "?", "ibridge_sb_sip": "?"}));
        raw.sip = Some("System Integrity Protection status: enabled.\n".into());
        let v = evaluate(&raw, &exp);
        assert_eq!(status(&v, "shutdowns"), Info);
        assert_eq!(status(&v, "secure_boot"), NotChecked);
        assert_eq!(status(&v, "dev_mdm"), NotChecked);
        assert_eq!(status(&v, "sip"), Pass);
        assert!(v.iter().all(|i| !matches!(i.status, Warn | Fail)));
        raw.caps = crate::models::tests::of("MacBook Air", "Mac15,12", Some("Apple M3"), None);
        assert_eq!(status(&evaluate(&raw, &exp), "shutdowns"), Warn);
    }

    #[test]
    fn new_mac_mode_flags_used_hardware_and_market_code_is_read() {
        let (mut raw, mut exp) = mini();
        let mut d = [0u8; 512];
        (d[3], d[4]) = (100, 99);
        d[128..136].copy_from_slice(&280u64.to_le_bytes());
        raw.smart = Some(iokit::parse_smart(&d));
        assert_eq!(status(&evaluate(&raw, &exp), "usage"), Info);
        exp.new_mac = "1".into();
        let v = evaluate(&raw, &exp);
        assert_eq!((status(&v, "usage"), status(&v, "tbw")), (Warn, Pass));
        assert_eq!(market("MU9D3CH/A"), Some(("CH", t("Mainland China"))));
        assert_eq!(market("Z1234J/A").map(|m| m.0), Some("J"));
        assert_eq!(market("MU9D3QQ/A").map(|m| m.1), Some(t("unknown market")));
        assert_eq!(market("MU9D3"), None);
        assert_eq!(market("MU9D3JA/A"), Some(("JA", t("Japan"))));
        assert_eq!(market("MGN63SA/A").map(|m| m.0), Some("SA"));
        assert_eq!(market("MNW83X/A").map(|m| m.1), Some(t("Australia / New Zealand")));
        assert_eq!(market("Z1JK0004XLL/A").map(|m| m.0), Some("LL"));
    }

    #[test]
    fn tampering_signals() {
        let (mut raw, exp) = mini();
        let v = evaluate(&raw, &exp);
        for id in ["mdm_block", "gatekeeper", "boot_args"] {
            assert_eq!(status(&v, id), NotChecked, "{id}");
        }
        let stock = "disabled services = {\n\t\"com.apple.mdmclient.daemon.runatboot\" => disabled\n\t\"com.apple.ManagedClient.enroll\" => enabled\n}";
        raw.disabled_services = Some(stock.into());
        raw.gatekeeper = Some("assessments enabled\n".into());
        raw.nvram = Some("auto-boot\ttrue\n".into());
        let v = evaluate(&raw, &exp);
        for id in ["mdm_block", "gatekeeper", "boot_args"] {
            assert_eq!(status(&v, id), Pass, "{id}");
        }
        raw.disabled_services = Some(stock.replace("enroll\" => enabled", "enroll\" => disabled"));
        raw.gatekeeper = Some("assessments disabled\n".into());
        raw.nvram = Some("boot-args\tamfi_get_out_of_my_way=1\n".into());
        let v = evaluate(&raw, &exp);
        for id in ["mdm_block", "gatekeeper", "boot_args"] {
            assert_eq!(status(&v, id), Warn, "{id}");
        }
    }

    #[test]
    fn locked_managed_blocked() {
        let (mut raw, exp) = mini();
        raw.hardware.as_mut().unwrap()["activation_lock_status"] = json!("activation_lock_enabled");
        raw.enrollment = Some("Enrolled via DEP: Yes\nMDM enrollment: Yes (User Approved)\n".into());
        raw.hosts = Some("0.0.0.0 deviceenrollment.apple.com".into());
        let v = evaluate(&raw, &exp);
        for id in ["activation_lock", "mdm", "hosts"] {
            assert_eq!(status(&v, id), Fail, "{id}");
        }
        assert_eq!(verdict(&v).0, Verdict::DoNotBuy);
    }

    #[test]
    fn nothing_readable_never_passes() {
        let v = evaluate(&Raw::default(), &Expect::default());
        assert!(v.iter().all(|i| i.status != Pass), "{:?}", v.iter().filter(|i| i.status == Pass).collect::<Vec<_>>());
        assert_eq!(verdict(&v).0, Verdict::Incomplete);
    }

    #[test]
    fn worn_air() {
        let (mut raw, _) = mini();
        raw.power = Some(vec![json!({"_name":"spbattery_information","sppower_battery_health_info":
            {"sppower_battery_cycle_count":1200,"sppower_battery_health":"Service Recommended","sppower_battery_health_maximum_capacity":"78%"}})]);
        raw.caps = crate::models::tests::of("MacBook Air", "Mac15,12", Some("Apple M3"), None);
        let v = evaluate(&raw, &Expect { chip: "Apple M3".into(), ..Default::default() });
        for id in ["cycles", "capacity", "condition", "chip"] {
            assert_eq!(status(&v, id), Fail, "{id}");
        }
        assert_eq!(status(&v, "serial"), Info);
        assert_eq!(status(&v, "charger"), NotChecked);
    }

    #[test]
    fn blank_listing_never_fails_and_intel_without_t2_is_not_blocked_by_missing_hardware() {
        let (raw, _) = mini();
        let v = evaluate(&raw, &Expect::default());
        for id in ["chip", "ram", "ssd_size", "serial"] {
            assert_eq!(status(&v, id), Info, "{id}");
        }
        let old = evaluate(&crate::fixtures::raw("intel").unwrap(), &Expect::default());
        for id in ["activation_lock", "secure_boot"] {
            assert_eq!(status(&old, id), Na, "{id}");
        }
        assert!(!old.iter().find(|i| i.id == "wear").unwrap().critical);
        // Chip "M3" không được khớp máy "M3 Pro".
        let mut pro = mini().0;
        pro.hardware.as_mut().unwrap()["chip_type"] = json!("Apple M4 Pro");
        assert_eq!(status(&evaluate(&pro, &Expect { chip: "M4".into(), ..Default::default() }), "chip"), Fail);
        assert_eq!(ratio(Some(4200), Some(5000)), Some(84));
        assert_eq!(ratio(Some(100), Some(4563)), None);
    }

    #[test]
    fn listing_text_never_causes_false_failure() {
        let intel = "Quad-Core Intel Core i5 2.4 GHz";
        for want in ["i5", "Intel i5", "i5-8259U", "Core i5 2.4GHz"] {
            assert_eq!(chip_matches(intel, want), Some(true), "{want}");
        }
        assert_eq!(chip_matches(intel, "i7"), Some(false));
        assert_eq!(chip_matches("Apple M4 Pro", "m4 pro"), Some(true));
        assert_eq!(chip_matches("Apple M4 Pro", "M4"), Some(false));
        assert_eq!(chip_matches(intel, "2.4GHz"), None);
        let (raw, mut exp) = mini();
        for (ssd, ram) in [("256GB SSD", "16Gb"), ("250", "16 GB RAM")] {
            (exp.ssd, exp.ram) = (ssd.into(), ram.into());
            let v = evaluate(&raw, &exp);
            assert_eq!((status(&v, "ssd_size"), status(&v, "ram")), (Pass, Pass), "{ssd} {ram}");
        }
        (exp.ssd, exp.ram, exp.chip) = ("lớn".into(), "nhiều".into(), "xịn".into());
        let v = evaluate(&raw, &exp);
        for id in ["ssd_size", "ram", "chip"] {
            assert_eq!(status(&v, id), NotChecked, "{id}");
        }
    }

    #[test]
    fn logs_unreadable_or_fresh_install() {
        let (mut raw, exp) = mini();
        raw.panics = None;
        assert_eq!(status(&evaluate(&raw, &exp), "panics"), NotChecked);
        raw.panics = Some(vec![]);
        raw.setup = Some(("hôm qua".into(), 1));
        assert_eq!(status(&evaluate(&raw, &exp), "panics"), NotChecked);
        assert!(is_panic("panic-full-2026-01-01.ips") && is_panic("Kernel_x.panic"));
        assert!(!is_panic("JetsamEvent-1.ips") && !is_panic("git_1.diag"));
        assert!(is_crash("Finder-2026.ips") && !is_crash("JetsamEvent-1.ips") && !is_crash("panic-full-1.ips"));
    }
}
