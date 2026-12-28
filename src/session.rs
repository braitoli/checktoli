//! Một phiên kiểm một máy: danh sách mục, trạng thái lưu trên USB và báo cáo HTML.
use crate::collect::{self, Expect};
use crate::model::{item, verdict, Item, Status, Status::*};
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
}

/// Mục cần người làm (hoặc bài tải nặng): luôn có mặt, mặc định CHƯA KIỂM.
pub fn pending_items(kind: &str) -> Vec<Item> {
    let air = kind == "air";
    let mut v = Vec::new();
    let mut add = |g: &str, id: &str, title: &str, how: &str| v.push(item(g, id, title, NotChecked, "", how));
    let g = "2. Khóa máy";
    add(g, "icloud", "Đã đăng xuất iCloud", "Cài đặt hệ thống: đầu thanh bên phải hiện \"Đăng nhập bằng Tài khoản Apple\". Không xem tên tài khoản.");
    add(g, "erase", "Xóa máy + kích hoạt lại, không hỏi khóa/MDM",
        "LÀM SAU CÙNG (xóa mất log). Cài đặt > Cài đặt chung > Chuyển hoặc đặt lại > Xóa tất cả nội dung và cài đặt; kích hoạt qua Wi-Fi: không hiện Remote Management, không đòi tài khoản chủ cũ.");
    add(g, "dep_server", "Hỏi máy chủ Apple: serial có thuộc tổ chức nào (cần mật khẩu admin, cần mạng)", "Bấm nút \"Kiểm tra nâng cao\".");
    let g = "1. Nhận dạng";
    add(g, "coverage", "Bảo hành / AppleCare", "Mở checkcoverage.apple.com, nhập serial: xem đúng đời máy và còn hạn đến khi nào.");
    let g = "3. Bảo mật, linh kiện, ngoại hình";
    add(g, "parts", "Lịch sử linh kiện và sửa chữa (Parts & Service)",
        "macOS 26 trở lên: Cài đặt > Cài đặt chung > Giới thiệu > Parts & Service. Mục này CHỈ hiện khi máy phát hiện đã sửa. Không có mục = đạt; \"Used\"/\"Unverified\" = cảnh báo; \"Unknown\" = lỗi. macOS cũ hơn: để CHƯA KIỂM.");
    add(g, "exterior", "Ngoại hình, ốc, vết cạy, vào nước", "Móp, cong, ốc tòe đầu, rỉ sét trong cổng, serial trên vỏ khớp serial trong máy.");
    add("6. Lịch sử lỗi", "diagnostics", "Apple Diagnostics",
        "Tắt máy. Giữ nút nguồn đến khi thấy Options, thả ra, giữ Command-D. Chọn bài kiểm, ghi mã tham chiếu: ADP000 = không lỗi. Mã khác: tra support.apple.com/102334.");
    add("3. Bảo mật, linh kiện, ngoại hình", "recovery", "Khóa Recovery / khóa khởi động",
        "Tắt máy, giữ nút nguồn đến khi thấy Options, chọn Options. Không được đòi mật khẩu Recovery hay tài khoản lạ (hỏi mật khẩu của chính người bán là bình thường).");
    let g = "7. Kết nối";
    let ports: &[(&str, &str)] = if air {
        &[("port_tb1", "Cổng Thunderbolt/USB-C trái (sau)"), ("port_tb2", "Cổng Thunderbolt/USB-C trái (trước)"), ("port_magsafe", "Cổng sạc MagSafe"), ("port_jack", "Giắc tai nghe 3,5 mm")]
    } else {
        &[("port_front1", "USB-C mặt trước 1"), ("port_front2", "USB-C mặt trước 2"), ("port_tb1", "Thunderbolt sau 1"), ("port_tb2", "Thunderbolt sau 2"),
          ("port_tb3", "Thunderbolt sau 3"), ("port_hdmi", "HDMI"), ("port_eth", "Ethernet (LAN)"), ("port_jack", "Giắc tai nghe 3,5 mm")]
    };
    for (id, title) in ports {
        add(g, id, title, "Bấm \"Thử\" rồi mới cắm thiết bị vào đúng cổng này.");
    }
    let g = "8. Tải nặng";
    add(g, "cpu", "CPU dưới tải", "Chạy bài tải nặng.");
    add(g, "gpu", "GPU dưới tải", "Chạy bài tải nặng.");
    if !air {
        add(g, "fan", "Quạt", "Chạy bài tải nặng.");
    }
    add(g, "memory", "Kiểm tra RAM", "Chạy bài tải nặng.");
    add("5. Ổ SSD", "speed", "Tốc độ SSD", "Chạy bài tải nặng.");
    let g = "9. Kiểm bằng tay";
    add(g, "speakers", "Loa", "Nghe trái, phải, quét tần số: không rè.");
    if air {
        add(g, "keyboard", "Bàn phím (từng phím)", "Bấm mọi phím cho tới khi sáng hết.");
        add(g, "trackpad", "Bàn di chuột", "Rê phủ kín lưới, bấm, bấm phải.");
        add(g, "forceclick", "Force click", "Bấm mạnh trên vùng thử.");
        add(g, "screen", "Màn hình (điểm chết, hở sáng, đều màu)", "Xem từng màu toàn màn hình trong phòng tối.");
        add(g, "mic", "Micro", "Ghi 3 giây rồi nghe lại.");
        add(g, "camera", "Camera", "Xem hình trực tiếp.");
        add(g, "touchid", "Touch ID", "Đặt ngón tay đã đăng ký (người bán, hoặc đăng ký sau khi xóa máy).");
    } else {
        add(g, "screen", "Cổng xuất hình (màu trên màn gắn ngoài)", "Cắm HDMI/USB-C ra màn hình và xem các màu.");
    }
    for i in v.iter_mut() {
        i.critical = matches!(i.id.as_str(), "icloud" | "erase" | "memory" | "cpu" | "screen" | "exterior" | "keyboard");
    }
    v
}

/// Mục phụ thuộc trạng thái hiện tại: không bao giờ lấy lại từ lần chạy trước.
const ALWAYS_FRESH: &[&str] = &["activation_lock", "mdm", "hosts", "model", "chip", "ram", "ssd_size", "serial"];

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

/// Mở lại app (sau khi xóa máy) thì ô tháng sản xuất trống: dùng lại số đã nhập.
fn keep_typed(expect: &mut Expect, old: Option<&Session>) {
    if expect.made.trim().is_empty() {
        if let Some(o) = old {
            expect.made = o.expect.made.clone();
        }
    }
}

impl Session {
    pub fn new(expect: Expect, dir: &Path) -> Session {
        let raw = collect::collect();
        let serial_read = raw.hardware.as_ref().and_then(|h| h["serial_number"].as_str()).unwrap_or("khong-ro").to_string();
        let machine = raw.hardware.as_ref().map(|h| {
            let g = |k: &str| h[k].as_str().unwrap_or("?").to_string();
            format!("{} · {} · {} RAM · {} · macOS {}", g("machine_name"), g("chip_type"), g("physical_memory"), g("machine_model"), raw.os_version.clone().unwrap_or_default())
        }).unwrap_or_else(|| "không đọc được".into());
        // Đọc trạng thái lần trước TRƯỚC khi đánh giá, để tháng sản xuất đã nhập không bị mất.
        let mut s = Session { expect, serial_read, machine, checked_at: sys::now(), items: Vec::new() };
        let old: Option<Session> = std::fs::read(s.state_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok());
        keep_typed(&mut s.expect, old.as_ref());
        let mut items = collect::evaluate(&raw, &s.expect);
        let extra: Vec<Item> = pending_items(&s.expect.kind).into_iter().filter(|p| !items.iter().any(|i| i.id == p.id)).collect();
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
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
            i.status = status;
            i.value = value.to_string();
            i.note = i.note.trim_start_matches("(lần chạy trước) ").to_string();
        }
    }

    fn stem(&self) -> String {
        let clean: String = self.serial_read.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        format!("{}-{clean}", if self.expect.kind == "air" { "MacBookAir" } else { "MacMini" })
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
</style><h1>Báo cáo kiểm tra Mac cũ</h1>
<p>{machine}<br>Serial: <b>{serial}</b> · Kiểm lúc {at}</p>
<div class=v><h2>{verdict}</h2><ul>{reasons}</ul>
<p>Đạt {p} · Cảnh báo {w} · Lỗi {f} · Chưa kiểm {n}</p></div>
<table>{rows}</table>
<p><small>* Mục bắt buộc: còn chưa kiểm thì không được kết luận "MUA ĐƯỢC". "CHƯA KIỂM" không có nghĩa là đạt.
Phần mềm không phát hiện được: linh kiện thay đã được Apple hiệu chỉnh, hư hỏng do nước chưa gây lỗi, máy có nguồn gốc gian lận nhưng chưa khóa, và lỗi chỉ xuất hiện sau nhiều giờ.</small></p></html>"#,
            stem = esc(&self.stem()), machine = esc(&self.machine), serial = esc(&self.serial_read), at = esc(&self.checked_at),
            verdict = v.label(),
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
    fn warning_from_typed_month_survives_reopening_blank() {
        let old = Session { expect: Expect { kind: "mini".into(), made: "12/2024".into(), ..Default::default() }, ..Default::default() };
        let mut reopened = Expect { kind: "mini".into(), ..Default::default() };
        keep_typed(&mut reopened, Some(&old));
        let mut d = [0u8; 512];
        d[128] = 5;
        let raw = collect::Raw { smart: Some(crate::iokit::parse_smart(&d)), today: Some(crate::reset::days_from_civil(2026, 12, 28)), ..Default::default() };
        let mut v = Vec::new();
        crate::reset::evaluate(&mut v, &raw, &reopened);
        assert_eq!(v.iter().find(|i| i.id == "x_ssd_new").unwrap().status, Warn);
    }

    #[test]
    fn state_from_v010_still_loads() {
        let old = r#"{"expect":{"kind":"air","serial":""},"serial_read":"X","machine":"m","checked_at":"t",
            "items":[{"id":"screen","group":"g","title":"t","status":"pass","value":"v","note":"","critical":true}]}"#;
        let s: Session = serde_json::from_str(old).unwrap();
        assert_eq!(s.items[0].status, Pass);
    }

    #[test]
    fn untouched_pending_items_block_buy() {
        for kind in ["mini", "air"] {
            let items = pending_items(kind);
            assert!(items.iter().all(|i| i.status == NotChecked));
            assert_eq!(verdict(&items).0, Verdict::Incomplete);
        }
    }

    #[test]
    fn html_escapes_and_shows_unchecked() {
        let h = session(pending_items("mini")).html();
        assert!(h.contains("&lt;m&gt;") && h.contains("CHƯA KIỂM") && !h.contains("class=p>"));
    }
}
