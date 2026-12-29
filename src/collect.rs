//! Thu thập dữ liệu (chỉ đọc) và đánh giá. Phần đánh giá nhận `Raw` nên test được bằng dữ liệu giả.
use crate::iokit::{self, Smart};
use crate::models::{self, Caps, Detected};
use crate::l10n;
use crate::model::{item, Item, Status, Status::*};
use crate::sys;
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
    step("Nhận dạng máy");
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
    step("Ổ lưu trữ");
    let disks = internal_disks();
    let size = |d: &plist::Dictionary| d.get("TotalSize").and_then(|v| v.as_unsigned_integer()).unwrap_or(0);
    let status = |d: &plist::Dictionary| d.get("SMARTStatus").and_then(|v| v.as_string()).map(String::from);
    let spinning = disks.iter().any(|d| d.get("SolidState").and_then(|v| v.as_boolean()) == Some(false));
    let smart_status = disks.iter().find_map(|d| status(d).filter(|s| s == "Failing")).or_else(|| disks.first().and_then(status));
    let total: u64 = disks.iter().map(size).sum();
    let smart = iokit::nvme_smart();
    step("Pin và nguồn");
    let mut power = sys::profiler("SPPowerDataType");
    if let Some(p) = power.as_mut() {
        l10n::power(p);
    }
    let (battery_hours, battery_ratio) = (battery_hours(), battery_ratio());
    step("Khóa máy và bảo mật");
    let enrollment = sys::stdout("/usr/bin/profiles", &["status", "-type", "enrollment"], 20);
    let hosts = std::fs::read_to_string("/etc/hosts").ok();
    let sip = sys::stdout("/usr/bin/csrutil", &["status"], 10);
    // `spctl` trả mã lỗi khi Gatekeeper tắt nên không đòi lệnh thành công.
    let gatekeeper = sys::run("/usr/sbin/spctl", &["--status"], 10).map(|o| o.stdout);
    let nvram = sys::stdout("/usr/sbin/nvram", &["-p"], 10);
    let disabled_services = sys::stdout("/bin/launchctl", &["print-disabled", "system"], 10);
    let launch_items = launch_items();
    step("Lịch sử lỗi và cài đặt");
    let panics = system_reports(is_panic);
    let crashes = system_reports(is_crash).map(|v| v.len());
    let setup = setup_date();
    let os_version = sys::stdout("/usr/bin/sw_vers", &["-productVersion"], 10).map(|s| s.trim().into());
    let first_install_days = first_install_days();
    step("Wi-Fi và Bluetooth");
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
        battery_ratio,
    }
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
    let date = sys::stdout("/bin/date", &["-r", &secs.to_string(), "+%d/%m/%Y"], 5)?;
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
            i.note = "Cao bất thường với máy mới: máy có thể đã dùng, trưng bày hoặc đổi trả.".into();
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
pub fn market(model_number: &str) -> Option<(&str, &'static str)> {
    const MARKETS: &[(&str, &str)] = &[
        ("VN", "Việt Nam"), ("SA", "Đông Nam Á (tham khảo)"), ("LL", "Mỹ"), ("CH", "Trung Quốc đại lục"),
        ("ZP", "Hồng Kông / Ma Cao"), ("ZA", "Singapore"), ("KH", "Hàn Quốc"), ("TA", "Đài Loan"), ("TH", "Thái Lan"),
        ("HN", "Ấn Độ"), ("PP", "Philippines"), ("ID", "Indonesia"), ("AB", "Trung Đông"), ("BZ", "Brazil"), ("ZD", "Châu Âu"),
        ("ZE", "Châu Âu"), ("FN", "Pháp"), ("RU", "Nga"), ("TU", "Thổ Nhĩ Kỳ"), ("JA", "Nhật Bản"), ("J", "Nhật Bản"), ("X", "Úc / New Zealand"),
        ("B", "Anh"), ("D", "Đức"), ("F", "Pháp"), ("C", "Canada"), ("E", "Mexico"), ("T", "Ý"), ("Y", "Tây Ban Nha"),
    ];
    let part = model_number.split_once('/')?.0;
    let end = |n: usize| part.len().checked_sub(n).and_then(|i| part.get(i..));
    // Mã bán lẻ chuẩn dài 5 ký tự rồi tới mã nước. Mã đặt cấu hình riêng (Z...) dài khác: dò đuôi đã biết.
    let code = if part.starts_with('Z') && part.len() > 7 {
        MARKETS.iter().find_map(|(c, _)| end(c.len()).filter(|e| e == c))?
    } else {
        part.get(5..).filter(|c| !c.is_empty())?
    };
    Some((code, MARKETS.iter().find(|(c, _)| *c == code).map_or("không rõ thị trường", |m| m.1)))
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
    const G: &str = "1. Nhận dạng";
    let hw = |k: &str| raw.hardware.as_ref().and_then(|h| s(h, k)).map(str::to_string);
    // Ô tin rao để trống: chỉ hiện số đọc được, không chấm. `ok` trả None khi không hiểu ô nhập.
    let check = |v: &mut Vec<Item>, id: &str, title: &str, val: Option<String>, want: &str, ok: &dyn Fn(&str, &str) -> Option<bool>| {
        let want = want.trim();
        v.push(match val {
            Some(x) if want.is_empty() => item(G, id, title, Info, x, "Đối chiếu với tin rao và hóa đơn."),
            Some(x) => match ok(&x, want) {
                Some(true) => item(G, id, title, Pass, x, "Khớp thông tin đã nhập.").crit(),
                Some(false) => item(G, id, title, Fail, x, format!("Tin rao ghi: {want}. Không khớp.")).crit(),
                None => item(G, id, title, NotChecked, x, format!("Không hiểu \"{want}\": bấm Sửa thông tin tin rao rồi nhập lại.")),
            },
            None => item(G, id, title, NotChecked, "không đọc được", "").crit(),
        });
    };
    let model = hw("machine_name").map(|n| format!("{n} ({})", hw("machine_model").unwrap_or_default()));
    check(v, "model", "Dòng máy", model, "", &|_, _| Some(true));
    let chip = hw("chip_type").or_else(|| {
        hw("cpu_type").map(|c| match hw("current_processor_speed") {
            Some(speed) => format!("{c} {speed}"),
            None => c,
        })
    });
    check(v, "chip", "Chip", chip, &exp.chip, &chip_matches);
    check(v, "ram", "RAM", hw("physical_memory"), &exp.ram, &|x, want| Some(first_number(x)? == first_number(want)?));
    check(v, "ssd_size", "Dung lượng ổ trong", raw.disk_bytes.map(|b| format!("{} GB", nominal_gb(b))), &exp.ssd, &|x, want| {
        let n = first_number(want)?;
        let gb = if want.to_lowercase().contains('t') { n * 1000 } else { n };
        // Người bán ghi 500 hay 512 đều là một cỡ ổ.
        (32..=64000).contains(&gb).then(|| first_number(x) == Some(nominal_gb(gb * 1_000_000_000)))
    });
    let serial = hw("serial_number");
    let want = exp.serial.trim().to_uppercase();
    v.push(match (&serial, want.is_empty()) {
        (Some(x), false) if x.to_uppercase() == want => item(G, "serial", "Số serial", Pass, x.clone(), "Khớp serial đã nhập.").crit(),
        (Some(x), false) => item(G, "serial", "Số serial", Fail, x.clone(), format!("KHÁC serial trên hộp / tin rao ({want}).")).crit(),
        (Some(x), true) => item(G, "serial", "Số serial", Info, x.clone(), "Chưa nhập serial trên hộp hoặc đáy máy để đối chiếu."),
        (None, _) => item(G, "serial", "Số serial", NotChecked, "không đọc được", "").crit(),
    });
    if let Some(m) = hw("model_number") {
        let (st, note) = match m.chars().next() {
            Some('F') => (Warn, "Bắt đầu bằng F: máy tân trang (refurbished). Giá phải thấp hơn máy bán lẻ."),
            Some('N') => (Warn, "Bắt đầu bằng N: máy đổi bảo hành (replacement). Hỏi rõ nguồn gốc."),
            Some('M') => (Info, "Bắt đầu bằng M: máy bán lẻ."),
            _ => (Info, "Tham khảo."),
        };
        let sold = market(&m).map(|(code, name)| format!("{m} · mã {code}/A: {name}")).unwrap_or_else(|| m.clone());
        v.push(item(G, "part_number", "Mã cấu hình (Model Number)", st, sold, note));
    }
}

fn locks(v: &mut Vec<Item>, raw: &Raw) {
    const G: &str = "2. Khóa máy";
    let hw = raw.hardware.as_ref();
    let known_old = raw.hardware.is_some() && !raw.caps.secure_chip() && !raw.caps.family.is_empty();
    v.push(match hw.and_then(|h| s(h, "activation_lock_status")) {
        Some("activation_lock_disabled") => item(G, "activation_lock", "Activation Lock", Pass, "Tắt", ""),
        Some("activation_lock_enabled") => item(G, "activation_lock", "Activation Lock", Fail, "ĐANG BẬT",
            "Người bán phải tắt Tìm (Find My) và đăng xuất iCloud, rồi chạy lại. Không trả tiền khi còn khóa."),
        None if known_old => item(G, "activation_lock", "Activation Lock", Na, "đời máy này không có chip T2", "Vẫn phải xem người bán đã đăng xuất iCloud và tắt Tìm (Find My)."),
        other => item(G, "activation_lock", "Activation Lock", NotChecked, other.unwrap_or("không đọc được"), ""),
    }
    .crit());
    let line = |key: &str| {
        raw.enrollment.as_deref()?.lines().find_map(|l| l.trim().strip_prefix(key)).map(|x| x.trim().to_string())
    };
    v.push(match (line("Enrolled via DEP:"), line("MDM enrollment:")) {
        (Some(d), Some(m)) if d.starts_with("No") && m.starts_with("No") => item(G, "mdm", "Quản trị từ xa MDM/DEP (trên máy)", Pass, "DEP: No, MDM: No",
            "Chỉ phản ánh trạng thái đang cài. Phải xóa máy và kích hoạt lại mới chắc serial không thuộc tổ chức nào."),
        (Some(d), Some(m)) => item(G, "mdm", "Quản trị từ xa MDM/DEP (trên máy)", Fail, format!("DEP: {d}, MDM: {m}"), "Máy đang bị tổ chức quản lý. Không mua."),
        _ => item(G, "mdm", "Quản trị từ xa MDM/DEP (trên máy)", NotChecked, "không đọc được", ""),
    }
    .crit());
    v.push(match raw.hosts.as_deref() {
        Some(h) => {
            let bad: Vec<&str> = h.lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .filter(|l| ["albert.apple.com", "iprofiles.apple.com", "mdmenrollment.apple.com", "deviceenrollment.apple.com", "gdmf.apple.com"].iter().any(|d| l.contains(d)))
                .collect();
            if bad.is_empty() {
                item(G, "hosts", "/etc/hosts chặn máy chủ Apple", Pass, "Không chặn", "")
            } else {
                item(G, "hosts", "/etc/hosts chặn máy chủ Apple", Fail, bad.join(" | "), "Thủ thuật che khóa MDM/kích hoạt. Không mua.")
            }
        }
        None => item(G, "hosts", "/etc/hosts chặn máy chủ Apple", NotChecked, "không đọc được", ""),
    }
    .crit());
    let title = "Dịch vụ đăng ký MDM của macOS bị tắt";
    v.push(match raw.disabled_services.as_deref().filter(|s| s.contains("disabled services")) {
        Some(out) => {
            let off = blocked_mdm_services(out);
            if off.is_empty() {
                item(G, "mdm_block", title, Pass, "Không", "")
            } else {
                item(G, "mdm_block", title, Warn, off.join(", "), "Mặc định macOS không tắt các dịch vụ này: thủ thuật né khóa MDM hay làm vậy. Xóa máy, kích hoạt lại qua mạng rồi kiểm lại.")
            }
        }
        None => item(G, "mdm_block", title, NotChecked, "không đọc được", ""),
    });
    let title = "Dịch vụ nền cài thêm";
    v.push(match &raw.launch_items {
        Some(l) if l.is_empty() => item(G, "third_party", title, Info, "không có", ""),
        Some(l) => item(G, "third_party", title, Info, format!("{}: {}", l.len(), l.join(", ")),
            "Thường là phần mềm bình thường. Tên liên quan quản trị (jamf, mosyle, kandji, intune...) thì hỏi người bán."),
        None => item(G, "third_party", title, NotChecked, "không đọc được", ""),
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
    const G: &str = "3. Bảo mật, linh kiện, ngoại hình";
    let get = |k: &str| raw.ibridge.as_ref().and_then(|b| s(b, k));
    let no_chip = !raw.caps.secure_chip() && !raw.caps.family.is_empty();
    // `csrutil` luôn trả tiếng Anh và có cả trên máy không có chip T2 nên được ưu tiên cho SIP.
    let csrutil = raw.sip.as_deref().and_then(|x| {
        if x.contains("status: enabled.") { Some("Enabled") } else if x.contains("status: disabled") { Some("Disabled") } else { None }
    });
    // Chỉ chấm theo giá trị biết rõ: chữ lạ là CHƯA KIỂM, không tự thành cảnh báo hay lỗi.
    let mut add = |id: &str, title: &str, value: Option<&str>, keys: &[&str], bad: Status, note: &str| {
        v.push(match value {
            Some(x) if x.trim() == keys[0] => item(G, id, title, Pass, x, ""),
            Some(x) if keys.contains(&x.trim()) => item(G, id, title, bad, x, note),
            Some(x) => item(G, id, title, NotChecked, x, "Không hiểu giá trị macOS trả về: xem trong Thông tin hệ thống > Controller."),
            None if no_chip && id != "sip" => item(G, id, title, Na, "máy không có chip T2", ""),
            None => item(G, id, title, NotChecked, "không đọc được", ""),
        });
    };
    add("secure_boot", "Secure Boot", get("ibridge_secure_boot"), l10n::SECURE_BOOT, Warn, "Đã hạ mức bảo mật khởi động (cài kernel ngoài hoặc hệ điều hành đã sửa).");
    add("sip", "System Integrity Protection", csrutil.or(get("ibridge_sb_sip")), l10n::ENABLED, Warn, "SIP bị tắt: máy đã bị can thiệp.");
    add("ssv", "Signed System Volume", get("ibridge_sb_ssv"), l10n::ENABLED, Warn, "Ổ hệ thống không còn được ký.");
    add("kext", "Cho phép mọi kernel extension", get("ibridge_sb_other_kext"), l10n::NO_YES, Warn, "Đã cho phép phần mở rộng ngoài.");
    add("dev_mdm", "MDM được cấp quyền ở mức khởi động", get("ibridge_sb_device_mdm"), l10n::NO_YES, Fail, "Dấu hiệu máy thuộc tổ chức (ADE).");

    let title = "Gatekeeper";
    v.push(match raw.gatekeeper.as_deref().map(str::trim) {
        Some("assessments enabled") => item(G, "gatekeeper", title, Pass, "Đang bật", ""),
        Some("assessments disabled") => item(G, "gatekeeper", title, Warn, "Đã tắt", "Máy đã bị chỉnh để chạy phần mềm không rõ nguồn gốc."),
        _ => item(G, "gatekeeper", title, NotChecked, "không đọc được", ""),
    });
    let title = "Tham số khởi động (NVRAM boot-args)";
    v.push(match raw.nvram.as_deref() {
        Some(all) => match all.lines().find_map(|l| l.strip_prefix("boot-args\t")).map(str::trim).filter(|a| !a.is_empty()) {
            None => item(G, "boot_args", title, Pass, "không đặt", ""),
            Some(a) if ["amfi", "cs_enforcement_disable", "kext-dev-mode"].iter().any(|k| a.contains(k)) => {
                item(G, "boot_args", title, Warn, a, "Tham số tắt lớp bảo vệ của macOS: máy đã bị can thiệp.")
            }
            Some(a) => item(G, "boot_args", title, Info, a, "Máy bình thường thường không đặt tham số này."),
        },
        None => item(G, "boot_args", title, NotChecked, "không đọc được", ""),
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
    const G: &str = "4. Pin và sạc";
    let mut b = battery_values(&raw.power);
    // Chỉ coi là "không có pin" khi chắc đây là máy để bàn.
    if !raw.caps.laptop && !raw.caps.family.is_empty() && b.cycles.is_none() {
        v.push(item(G, "battery", "Pin", Na, format!("{} không có pin", raw.caps.family), ""));
        return;
    }
    let computed = b.max_capacity.is_none() && raw.battery_ratio.is_some();
    b.max_capacity = b.max_capacity.or(raw.battery_ratio);
    v.push(match b.cycles {
        Some(c) => {
            let st = if c > 1000 { Fail } else if c > 300 { Warn } else { Pass };
            item(G, "cycles", "Số chu kỳ sạc", st, c.to_string(), "Thiết kế 1000 chu kỳ. Trên 300: nên trừ giá.")
        }
        None => item(G, "cycles", "Số chu kỳ sạc", NotChecked, "không đọc được", ""),
    }
    .crit());
    v.push(match b.max_capacity {
        Some(p) => {
            let st = if p < 80 { Fail } else if p < 90 { Warn } else { Pass };
            let how = if computed { " Tính từ số của bộ điều khiển pin, có thể lệch vài phần trăm." } else { "" };
            item(G, "capacity", "Dung lượng pin tối đa", st, format!("{p}%"), format!("Dưới 80% là pin cần thay.{how}"))
        }
        None => item(G, "capacity", "Dung lượng pin tối đa", NotChecked, "không đọc được", ""),
    }
    .crit());
    v.push(match b.condition.as_deref() {
        Some(c @ ("Good" | "Normal")) => item(G, "condition", "Tình trạng pin", Pass, c, ""),
        Some(c @ ("Fair" | "Replace Soon")) => item(G, "condition", "Tình trạng pin", Warn, c, "Pin đã xuống cấp."),
        Some(c) if l10n::BATTERY.contains(&c) => item(G, "condition", "Tình trạng pin", Fail, c, "macOS đề nghị bảo dưỡng pin."),
        Some(c) => item(G, "condition", "Tình trạng pin", NotChecked, c, "Không hiểu giá trị macOS trả về: xem Cài đặt > Pin > Tình trạng pin."),
        None => item(G, "condition", "Tình trạng pin", NotChecked, "không đọc được", ""),
    });
    let chg = section(&raw.power, "sppower_ac_charger_information");
    v.push(match chg.and_then(|c| s(c, "sppower_battery_charger_connected")) {
        Some("TRUE") => {
            let w: u32 = chg.and_then(|c| s(c, "sppower_ac_charger_watts")).and_then(|x| x.parse().ok()).unwrap_or(0);
            let st = if w == 0 { NotChecked } else { Info };
            item(G, "charger", "Bộ sạc đang cắm", st, format!("{w} W"), "So với công suất bộ sạc kèm đời máy này. Xem tận mắt logo, cáp và ổ cắm.")
        }
        _ => item(G, "charger", "Bộ sạc đang cắm", NotChecked, "chưa cắm sạc", "Cắm sạc đi kèm rồi bấm quét lại."),
    });
}

fn ssd(v: &mut Vec<Item>, raw: &Raw) {
    const G: &str = "5. Ổ SSD";
    v.push(match raw.smart_status.as_deref() {
        Some("Verified") => item(G, "smart_status", "SMART (macOS)", Pass, "Verified", ""),
        Some("Failing") => item(G, "smart_status", "SMART (macOS)", Fail, "Failing", "Ổ sắp hỏng."),
        Some("Not Supported") => item(G, "smart_status", "SMART (macOS)", Na, "ổ này không báo SMART", ""),
        other => item(G, "smart_status", "SMART (macOS)", NotChecked, other.unwrap_or("không đọc được"), ""),
    }
    .crit());
    if raw.spinning {
        v.push(item(G, "hdd", "Ổ cứng quay (HDD)", Warn, format!("máy có ổ quay, {} ổ trong", raw.disks),
            "Ổ quay cũ dễ hỏng và chậm. Kiểm thêm bằng Disk Utility > First Aid."));
    }
    let Some(m) = &raw.smart else {
        // Apple Silicon và T2 luôn dùng NVMe: không đọc được là thiếu dữ liệu. Ổ SATA thì không có log này.
        let it = item(G, "wear", "Độ mòn SSD", NotChecked, "không đọc được SMART log NVMe", "Ổ SATA và ổ quay không có log này.");
        v.push(if raw.caps.secure_chip() || raw.caps.family.is_empty() { it.crit() } else { it });
        return;
    };
    let spare_bad = m.spare < m.spare_threshold;
    v.push(item(G, "wear", "Độ mòn SSD (percentage used)",
        if m.percent_used >= 80 { Fail } else if m.percent_used >= 20 { Warn } else { Pass },
        format!("{}% tuổi thọ đã dùng", m.percent_used), "Từ 20% trở lên trên máy mới vài năm là dùng rất nặng.").crit());
    v.push(item(G, "critical_warning", "Cờ cảnh báo của SSD",
        if m.critical_warning != 0 || spare_bad { Fail } else { Pass },
        format!("cờ 0x{:02x}, dự phòng {}% (ngưỡng {}%)", m.critical_warning, m.spare, m.spare_threshold), ""));
    v.push(item(G, "media_errors", "Lỗi dữ liệu trên SSD", if m.media_errors > 0 { Fail } else { Pass },
        m.media_errors.to_string(), "Media and data integrity errors."));
    // Ngưỡng theo dung lượng: 100 TB cho mỗi 256 GB.
    let heavy = 100.0 * raw.disk_bytes.map_or(1.0, |b| nominal_gb(b) as f64 / 256.0).max(0.5);
    v.push(item(G, "tbw", "Tổng dữ liệu đã ghi", if m.tb_written > heavy { Warn } else { Pass },
        format!("{:.1} TB ghi, {:.1} TB đọc", m.tb_written, m.tb_read), format!("Cảnh báo khi ghi trên {heavy:.0} TB với dung lượng ổ này.")));
    v.push(item(G, "usage", "Thời gian sử dụng", Info, format!("{} giờ bật, {} lần bật nguồn", m.power_on_hours, m.power_cycles),
        "Giờ bật thấp so với tuổi máy là bình thường vì SSD không đếm lúc ngủ."));
    if let Some(t) = m.temp_c {
        v.push(item(G, "ssd_temp", "Nhiệt độ SSD", Info, format!("{t}°C"), "Đo lúc quét, máy đang gần như không tải."));
    }
    // Máy để bàn không có pin: rút điện hay cúp điện lần nào cũng được đếm, nên con số cao không nói lên gì.
    let desktop = !raw.caps.laptop && !raw.caps.family.is_empty();
    let (st, note) = if desktop {
        (Info, "Máy để bàn không có pin nên mỗi lần cúp điện hay rút dây đều được đếm: chỉ để tham khảo.")
    } else {
        (if m.unsafe_shutdowns > 50 { Warn } else { Info }, "Gồm mất điện, giữ nút nguồn, treo máy; không phân biệt được. Trên 50 lần: hỏi người bán.")
    };
    v.push(item("6. Lịch sử lỗi", "shutdowns", "Tắt nguồn đột ngột (SSD đếm)", st, format!("{} lần", m.unsafe_shutdowns), note));
}

fn history(v: &mut Vec<Item>, raw: &Raw) {
    const G: &str = "6. Lịch sử lỗi";
    let young = raw.setup.as_ref().is_none_or(|(_, days)| *days < 14);
    let since = raw.setup.as_ref().map(|(d, n)| format!("macOS thiết lập ngày {d} ({n} ngày trước)")).unwrap_or_else(|| "không rõ ngày thiết lập macOS".into());
    v.push(match &raw.panics {
        None => item(G, "panics", "Kernel panic / GPU restart", NotChecked, "tài khoản này không đọc được log hệ thống",
            "Chạy app bằng tài khoản quản trị (admin), hoặc dùng nút kiểm tra nâng cao."),
        Some(p) if !p.is_empty() => item(G, "panics", "Kernel panic / GPU restart", if p.len() >= 3 { Fail } else { Warn },
            format!("{} file: {}", p.len(), p.iter().take(5).cloned().collect::<Vec<_>>().join(", ")), since.clone()),
        Some(_) if young => item(G, "panics", "Kernel panic / GPU restart", NotChecked, "lịch sử quá ngắn",
            format!("{since}. Máy mới xóa nên log trống không chứng minh được gì.")),
        Some(_) => item(G, "panics", "Kernel panic / GPU restart", Pass, "Không thấy file panic", format!("{since}. macOS chỉ giữ log gần đây.")),
    });
    let note = "Chỉ đếm báo cáo crash của hệ thống để tham khảo. Lỗi phần cứng không gây panic thì log không cho biết chắc: dựa vào Apple Diagnostics và bài tải nặng.";
    v.push(match raw.crashes {
        Some(n) => item(G, "crashes", "Báo cáo crash của hệ thống", Info, format!("{n} file"), note),
        None => item(G, "crashes", "Báo cáo crash của hệ thống", NotChecked, "không đọc được", note),
    });
}

fn radios(v: &mut Vec<Item>, raw: &Raw) {
    const G: &str = "7. Kết nối";
    let iface = raw.wifi.as_ref().and_then(|w| w.first()).and_then(|w| w["spairport_airport_interfaces"].as_array())
        .and_then(|a| a.iter().find(|i| i.get("spairport_wireless_card_type").is_some()));
    v.push(match iface {
        Some(i) => {
            // Chỉ đếm số mạng nhìn thấy, không lưu tên mạng.
            let near = i["spairport_airport_other_local_wireless_networks"].as_array().map_or(0, |a| a.len())
                + i.get("spairport_current_network_information").is_some() as usize;
            if near > 0 {
                item(G, "wifi", "Wi-Fi", Pass, format!("thấy {near} mạng"), "")
            } else {
                item(G, "wifi", "Wi-Fi", NotChecked, "có card Wi-Fi nhưng không thấy mạng nào", "Bật Wi-Fi rồi quét lại; nếu vẫn 0 mạng là lỗi ăng-ten.")
            }
        }
        None if raw.wifi.is_some() => item(G, "wifi", "Wi-Fi", Fail, "không thấy card Wi-Fi", ""),
        None => item(G, "wifi", "Wi-Fi", NotChecked, "không đọc được", ""),
    });
    let bt = raw.bluetooth.as_ref().and_then(|b| b.first()).and_then(|b| b.get("controller_properties"));
    v.push(match bt.and_then(|c| s(c, "controller_state")) {
        Some("attrib_on") => item(G, "bluetooth", "Bluetooth", Pass, "Bật", "Nên ghép thử một tai nghe hoặc chuột."),
        Some(_) => item(G, "bluetooth", "Bluetooth", NotChecked, "đang tắt", "Bật Bluetooth rồi quét lại."),
        None => item(G, "bluetooth", "Bluetooth", NotChecked, "không đọc được", ""),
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
        assert_eq!(market("MU9D3CH/A"), Some(("CH", "Trung Quốc đại lục")));
        assert_eq!(market("Z1234J/A").map(|m| m.0), Some("J"));
        assert_eq!(market("MU9D3QQ/A").map(|m| m.1), Some("không rõ thị trường"));
        assert_eq!(market("MU9D3"), None);
        assert_eq!(market("MU9D3JA/A"), Some(("JA", "Nhật Bản")));
        assert_eq!(market("MGN63SA/A").map(|m| m.0), Some("SA"));
        assert_eq!(market("MNW83X/A").map(|m| m.1), Some("Úc / New Zealand"));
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
