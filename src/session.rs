//! Một phiên kiểm một máy: danh sách mục, trạng thái lưu trên USB và báo cáo HTML.
use crate::collect::{self, Expect};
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
    let mut add = |g: &str, id: &str, title: &str, how: &str| v.push(item(g, id, title, NotChecked, "", how));
    let g = "2. Khóa máy";
    add(g, "icloud", "Đã đăng xuất iCloud", "Cài đặt hệ thống (Tùy chọn Hệ thống): phải hiện nút đăng nhập Tài khoản Apple / Apple ID. Không xem tên tài khoản.");
    add(g, "erase", "Xóa máy + kích hoạt lại, không hỏi khóa/MDM", if c.secure_chip() || unknown {
        "LÀM SAU CÙNG (xóa mất log). Cài đặt hệ thống > Cài đặt chung > Chuyển hoặc đặt lại > Xóa tất cả nội dung và cài đặt; kích hoạt qua Wi-Fi: không hiện Remote Management, không đòi tài khoản chủ cũ."
    } else {
        "LÀM SAU CÙNG (xóa mất log). Máy không có chip T2: khởi động giữ Command-R, dùng Disk Utility xóa ổ rồi cài lại macOS; lúc thiết lập không được hiện Remote Management."
    });
    add(g, "dep_server", "Hỏi máy chủ Apple: serial có thuộc tổ chức nào (cần mật khẩu admin, cần mạng)", "Bấm \"Kiểm tra nâng cao\".");
    add("1. Nhận dạng", "coverage", "Bảo hành / AppleCare", "Mở checkcoverage.apple.com, nhập serial: xem đúng đời máy và còn hạn đến khi nào.");
    let g = "3. Bảo mật, linh kiện, ngoại hình";
    add(g, "parts", "Lịch sử linh kiện và sửa chữa (Parts & Service)",
        "macOS 26 trở lên: Cài đặt > Cài đặt chung > Giới thiệu > Parts & Service. Mục này CHỈ hiện khi máy phát hiện đã sửa. Không có mục = đạt; \"Used\"/\"Unverified\" = cảnh báo; \"Unknown\" = lỗi. macOS cũ hơn: để CHƯA KIỂM.");
    add(g, "exterior", "Ngoại hình, ốc, vết cạy, vào nước", "Móp, cong, ốc tòe đầu, rỉ sét trong cổng, serial trên vỏ khớp serial trong máy.");
    add(g, "recovery", "Khóa Recovery / mật khẩu firmware", if c.apple_silicon || unknown {
        "Tắt máy, giữ nút nguồn đến khi thấy Options, chọn Options. Không được đòi mật khẩu Recovery hay tài khoản lạ (hỏi mật khẩu của chính người bán là bình thường)."
    } else {
        "Tắt máy, bật lại và giữ phím Option: thấy ổ khóa đòi mật khẩu firmware là phải bắt người bán gỡ. Thử cả Command-R vào Recovery."
    });
    add("6. Lịch sử lỗi", "diagnostics", "Apple Diagnostics", if c.apple_silicon || unknown {
        "Tắt máy. Giữ nút nguồn đến khi thấy Options, thả ra, giữ Command-D. ADP000 = không lỗi. Mã khác: tra support.apple.com/102334."
    } else {
        "Tắt máy, bật lại và giữ phím D (không được thì Option-D, cần mạng). ADP000 = không lỗi. Mã khác: tra support.apple.com/102334."
    });
    let g = "7. Kết nối";
    let family = c.family.as_str();
    let mut ports: Vec<(String, String)> = (1..=c.tb_ports.max(2)).map(|n| (format!("port_tb{n}"), format!("Cổng USB-C / Thunderbolt {n}"))).collect();
    let mut extra = |id: &str, title: &str| ports.push((id.into(), title.into()));
    let model = c.model_id.as_str();
    // Hai cổng USB-C mặt trước không phải Thunderbolt nên không nằm trong số cổng đếm được.
    if FRONT_USBC.contains(&model) {
        extra("port_usbc_front1", "Cổng USB-C mặt trước 1");
        extra("port_usbc_front2", "Cổng USB-C mặt trước 2");
    }
    let desktop = !laptop;
    // Đời máy khác nhau: cổng nào máy không có thì người kiểm bấm "Không có cổng này".
    if desktop || family == "MacBook Pro" || !c.apple_silicon {
        extra("port_usba", "Cổng USB-A");
        extra("port_hdmi", "HDMI");
        extra("port_sd", "Khe thẻ SD");
    }
    if desktop {
        extra("port_eth", "Ethernet (LAN)");
    }
    if laptop {
        extra("port_magsafe", "Cổng sạc MagSafe");
    }
    extra("port_jack", "Giắc tai nghe 3,5 mm");
    for (id, title) in &ports {
        add(g, id, title, "Bấm \"Thử\" rồi mới cắm thiết bị vào đúng cổng này.");
    }
    if !c.apple_silicon && !unknown {
        add("2. Khóa máy", "firmware", "Mật khẩu firmware (Intel)", "Bấm \"Kiểm tra nâng cao\", hoặc giữ phím Option lúc bật máy.");
    }
    let g = "8. Tải nặng";
    add(g, "cpu", "CPU dưới tải", "Chạy bài tải nặng.");
    add(g, "gpu", "GPU dưới tải", "Chạy bài tải nặng.");
    add(g, "fan", "Quạt", "Chạy bài tải nặng.");
    add(g, "memory", "Kiểm tra RAM", "Chạy bài tải nặng.");
    add("5. Ổ SSD", "speed", "Tốc độ ổ trong", "Chạy bài tải nặng.");
    let g = "9. Kiểm bằng tay";
    add(g, "speakers", "Loa", "Nghe trái, phải, quét tần số: không rè.");
    add(g, "keyboard", "Bàn phím (từng phím)", "Bấm mọi phím cho tới khi sáng hết.");
    add(g, "trackpad", "Bàn di chuột", "Rê phủ kín lưới, bấm, bấm phải.");
    add(g, "forceclick", "Force click", "Bấm mạnh trên vùng thử. Đời không có Force Touch: bấm \"Máy không có\".");
    if c.builtin_display || unknown {
        add(g, "screen", "Màn hình (điểm chết, hở sáng, đều màu)", "Xem từng màu toàn màn hình trong phòng tối.");
    } else {
        add(g, "screen", "Cổng xuất hình (màu trên màn gắn ngoài)", "Cắm màn hình và xem các màu.");
    }
    add(g, "mic", "Micro", "Ghi 3 giây rồi nghe lại.");
    add(g, "camera", "Camera", "Xem hình trực tiếp.");
    add(g, "touchid", "Touch ID", "Đặt ngón tay đã đăng ký (người bán, hoặc đăng ký sau khi xóa máy). Đời máy có Touch ID mà không nhận là lỗi.");

    let mut absent: Vec<(&str, &str)> = Vec::new();
    if !unknown {
        if !c.fans {
            absent.push(("fan", "đời máy này không có quạt"));
        }
        for (id, models) in [("port_usba", NO_USBA), ("port_sd", NO_SD)] {
            if models.contains(&c.model_id.as_str()) {
                absent.push((id, "đời máy này không có cổng này"));
            }
        }
        if c.family == "iMac" {
            absent.push(("port_hdmi", "iMac không có cổng HDMI"));
        }
        if !c.laptop {
            for id in ["keyboard", "trackpad", "forceclick"] {
                absent.push((id, "máy để bàn, không gắn liền"));
            }
        }
        if !c.mic {
            absent.push(("mic", "máy không có micro trong"));
        }
        if !c.camera {
            absent.push(("camera", "máy không có camera trong"));
        }
        // Không cảm biến nhận được và máy không có chip bảo mật thì không thể có Touch ID.
        if !c.laptop {
            // macOS báo "có Touch ID" cả trên Mac để bàn không gắn bàn phím nào có cảm biến.
            absent.push(("touchid", "máy để bàn, Touch ID chỉ có trên bàn phím rời"));
        } else if !c.touch_id && !c.apple_silicon && !c.t2 && !c.t1 {
            absent.push(("touchid", "máy không có Touch ID"));
        }
    }
    for i in v.iter_mut() {
        if let Some((_, why)) = absent.iter().find(|(id, _)| *id == i.id) {
            (i.status, i.value, i.note) = (Na, why.to_string(), String::new());
        }
        i.critical = matches!(i.id.as_str(), "icloud" | "erase" | "memory" | "cpu" | "screen" | "exterior" | "keyboard");
    }
    v
}

/// Giao diện dựa vào chữ "người kiểm" để hiện nút bỏ chấm.
const BY_HAND_NA: &str = "người kiểm xác nhận máy không có";

/// Mục phụ thuộc trạng thái hiện tại: không bao giờ lấy lại từ lần chạy trước.
const ALWAYS_FRESH: &[&str] = &[
    "activation_lock", "mdm", "hosts", "mdm_block", "third_party", "model", "chip", "ram", "ssd_size", "serial",
    "secure_boot", "sip", "ssv", "kext", "dev_mdm", "gatekeeper", "boot_args", "condition", "ssd_temp",
];

/// Ghép kết quả mới với lần trước: mục lần này chưa kiểm thì giữ kết quả cũ.
pub fn merge(new: Vec<Item>, old: &[Item]) -> Vec<Item> {
    let mut out: Vec<Item> = new
        .into_iter()
        .map(|mut n| {
            // Xóa máy đổi mốc này: giữ lại mốc đã thấy ở lần kiểm trước.
            if n.id == "x_erase" {
                if let Some(o) = old.iter().find(|o| o.id == n.id && o.value != n.value) {
                    let before = o.note.split(" Lần kiểm trước: ").nth(1).map_or(o.value.clone(), str::to_string);
                    n.note = format!("{} Lần kiểm trước: {before}", n.note);
                }
            }
            if n.status != NotChecked || ALWAYS_FRESH.contains(&n.id.as_str()) {
                return n;
            }
            match old.iter().find(|o| o.id == n.id && o.status != NotChecked) {
                Some(o) => {
                    let mut o = o.clone();
                    if !o.note.contains("(lần chạy trước)") {
                        o.note = format!("(lần chạy trước) {}", o.note);
                    }
                    o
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
    std::fs::read(s.state_path(dir)).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok()).map(|s| s.expect).unwrap_or_default()
}

impl Session {
    pub fn new(expect: Expect, dir: &Path, touch_id: bool, step: &dyn Fn(&str)) -> Session {
        Session::from_raw(collect::collect(touch_id, step), expect, dir)
    }

    pub fn from_raw(raw: collect::Raw, expect: Expect, dir: &Path) -> Session {
        let hw = |k: &str| raw.hardware.as_ref().and_then(|h| h[k].as_str()).map(String::from);
        let serial_read = hw("serial_number").unwrap_or_else(|| "khong-ro".into());
        let machine = if raw.hardware.is_some() {
            let g = |k: &str| hw(k).unwrap_or_else(|| "?".into());
            let chip = hw("chip_type").unwrap_or_else(|| g("cpu_type"));
            let name = if raw.caps.generation.is_empty() { format!("{} (không nhận ra đời máy)", g("machine_name")) } else { raw.caps.generation.clone() };
            format!("{name} · {chip} · {} RAM · {} · macOS {}", g("physical_memory"), g("machine_model"), raw.os_version.clone().unwrap_or_default())
        } else {
            "không đọc được".into()
        };
        let mut s = Session { expect, serial_read, machine, checked_at: sys::now(), items: Vec::new(), caps: raw.caps.clone() };
        let old: Option<Session> = std::fs::read(s.state_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let mut items = collect::evaluate(&raw, &s.expect);
        let extra: Vec<Item> = pending_items(&s.caps).into_iter().filter(|p| !items.iter().any(|i| i.id == p.id)).collect();
        items.extend(extra);
        s.items = merge(items, old.map(|o| o.items).unwrap_or_default().as_slice());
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
        // Mục bắt buộc không được gạt đi bằng "máy không có".
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id && !(i.critical && status == Status::Na)) {
            i.status = status;
            i.value = if status == Status::Na { BY_HAND_NA.to_string() } else { value.to_string() };
            i.note = i.note.trim_start_matches("(lần chạy trước) ").to_string();
        }
    }

    fn stem(&self) -> String {
        let clean: String = self.serial_read.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let family: String = self.caps.family.replace("mini", "Mini").chars().filter(char::is_ascii_alphanumeric).collect();
        format!("{}-{clean}", if family.is_empty() { "Mac" } else { &family })
    }

    fn state_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.json", self.stem()))
    }

    /// Ghi trạng thái và báo cáo HTML; trả đường dẫn báo cáo.
    pub fn save(&self, dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(self.state_path(dir), serde_json::to_vec_pretty(self)?)?;
        let path = dir.join(format!("{}.html", self.stem()));
        std::fs::write(&path, self.html())?;
        Ok(path)
    }

    pub fn html(&self) -> String {
        let (v, reasons) = verdict(&self.items);
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let cls = |s: Status| match s { Pass => "p", Warn => "w", Fail => "f", NotChecked => "n", Info => "i", Na => "a" };
        let count = |s: Status| self.items.iter().filter(|i| i.status == s).count();
        let mut rows = String::new();
        let mut group = "";
        for i in &self.items {
            if i.group != group {
                group = &i.group;
                rows += &format!("<tr><th colspan=3>{}</th></tr>", esc(group));
            }
            rows += &format!(
                "<tr><td class=s><b class={}>{}</b></td><td>{}{}</td><td>{}<small>{}</small></td></tr>",
                cls(i.status), i.status.label(), esc(&i.title), if i.critical { " *" } else { "" }, esc(&i.value), esc(&i.note)
            );
        }
        let color = match v {
            crate::model::Verdict::Buy => "#1a7f37",
            crate::model::Verdict::DoNotBuy => "#b42318",
            _ => "#b54708",
        };
        format!(
            r#"<!doctype html><html lang=vi><meta charset=utf-8><title>Kiểm tra {stem}</title><style>
body{{font:13px/1.45 -apple-system,sans-serif;max-width:900px;margin:24px auto;padding:0 16px;color:#1f2328}}
.v{{border:3px solid {color};border-radius:10px;padding:12px 16px}} .v h2{{color:{color};margin:0 0 6px}}
table{{border-collapse:collapse;width:100%;margin-top:14px}} td,th{{border-bottom:1px solid #d0d7de;padding:5px 8px;text-align:left;vertical-align:top}}
th{{background:#f6f8fa}} td.s{{white-space:nowrap}} small{{display:block;color:#656d76}}
b.p{{color:#1a7f37}} b.w{{color:#b54708}} b.f{{color:#b42318}} b.n{{color:#57606a;border:1px dashed #8c959f;padding:0 4px}} b.a{{color:#8c959f}} b.i{{color:#0969da}}
@media print{{body{{margin:0}} tr{{break-inside:avoid}} *{{-webkit-print-color-adjust:exact}}}}
</style><h1>{heading}</h1>
<p>{machine}<br>Serial: <b>{serial}</b> · Kiểm lúc {at}</p>
<div class=v><h2>{verdict}</h2><ul>{reasons}</ul>
<p>Đạt {p} · Cảnh báo {w} · Lỗi {f} · Chưa kiểm {n}</p></div>
<table>{rows}</table>
<p><small>* Mục bắt buộc: còn chưa kiểm thì không được kết luận "MUA ĐƯỢC". "CHƯA KIỂM" không có nghĩa là đạt.
Phần mềm không phát hiện được: linh kiện thay đã được Apple hiệu chỉnh, hư hỏng do nước chưa gây lỗi, máy có nguồn gốc gian lận nhưng chưa khóa, và lỗi chỉ xuất hiện sau nhiều giờ.</small></p></html>"#,
            heading = if self.expect.new_mac == "1" { "Biên bản nghiệm thu Mac mới" } else { "Báo cáo kiểm tra Mac cũ" },
            stem = esc(&self.stem()), machine = esc(&self.machine), serial = esc(&self.serial_read), at = esc(&self.checked_at),
            verdict = v.label_for(self.expect.new_mac == "1"),
            reasons = reasons.iter().map(|r| format!("<li>{}</li>", esc(r))).collect::<String>(),
            p = count(Pass), w = count(Warn), f = count(Fail), n = count(NotChecked),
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
        assert!(m[0].note.contains("Lần kiểm trước: 05/07/2026"));
        let again = merge(vec![after("29/12/2026 (0 ngày trước)")], &m);
        assert!(again[0].note.contains("Lần kiểm trước: 05/07/2026"));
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
        assert_eq!((t.status, t.value.as_str()), (Status::Na, BY_HAND_NA));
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
        let prefill = saved_expect(&dir, &raw().caps, "GIALAP-AIR");
        assert_eq!((prefill.serial.as_str(), prefill.ram.as_str(), prefill.made.as_str()), ("SAI", "8", "03/2024"));
        let again = Session::from_raw(raw(), prefill, &dir);
        for id in ["serial", "ram"] {
            assert_eq!(status(&again.items, id), Status::Fail, "{id}");
        }
        Session::from_raw(raw(), Expect::default(), &dir).save(&dir).unwrap();
        assert!(saved_expect(&dir, &raw().caps, "GIALAP-AIR").ram.is_empty());
        assert_eq!(status(&Session::from_raw(raw(), Expect::default(), &dir).items, "ram"), Status::Info);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn html_escapes_and_shows_unchecked() {
        let h = session(pending_items(&Caps::default())).html();
        assert!(h.contains("&lt;m&gt;") && h.contains("CHƯA KIỂM") && !h.contains("class=p>"));
    }
}
