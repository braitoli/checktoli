//! Số liệu có bị reset hay linh kiện có bị thay không? Đối chiếu chéo các nguồn độc lập.
//! Chỉ CẢNH BÁO khi các con số mâu thuẫn nhau; không thấy mâu thuẫn KHÔNG chứng minh là chưa reset.
use crate::collect::{battery_values, Expect, Raw};
use crate::model::{item, Item, Status::*};

const G: &str = "6b. Số liệu có bị reset hay thay linh kiện?";
/// Máy có thể được sản xuất và chạy thử trước ngày mở bán.
const FACTORY_DAYS: i64 = 150;

/// Chỉ biết năm mở bán nên lấy ngày 1/1 của năm đó: giới hạn rộng hơn, ít cảnh báo sai.
fn release_day(raw: &Raw) -> Option<i64> {
    raw.caps.release_year.map(|y| days_from_civil(y, 1, 1))
}

/// Số ngày từ 1/1/1970 (thuật toán lịch dân dụng của H. Hinnant).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// "MM/YYYY" → ngày đầu tháng.
fn parse_month(s: &str) -> Option<i64> {
    let (m, y) = s.trim().split_once('/')?;
    let (m, y): (i64, i64) = (m.parse().ok()?, y.parse().ok()?);
    ((1..=12).contains(&m) && (2000..2100).contains(&y)).then(|| days_from_civil(y, m, 1))
}

fn x(id: &str, title: &str, warn: Vec<String>, seen: String, limit: &str) -> Item {
    if warn.is_empty() {
        item(G, id, title, Info, "không thấy mâu thuẫn", format!("{seen} {limit}"))
    } else {
        item(G, id, title, Warn, warn.join("; "), format!("{seen} Hỏi người bán; đây là dấu hiệu đáng ngờ, không phải bằng chứng. {limit}"))
    }
}

fn skipped(id: &str, title: &str, why: &str) -> Item {
    item(G, id, title, Info, "KHÔNG THỂ XÁC ĐỊNH", why)
}

pub fn evaluate(v: &mut Vec<Item>, raw: &Raw, exp: &Expect) {
    let laptop = raw.caps.laptop || raw.caps.family.is_empty();
    let ssd = raw.smart.as_ref().map(|s| (s.power_on_hours as f64, s.tb_written));
    let bat = battery_values(&raw.power);
    // Bộ đếm giờ của pin không được Apple công bố đơn vị: tài liệu TI cho chip cùng họ ghi
    // 2 giờ, số mẫu nhiệt độ lại gợi ý 1 giờ. Mỗi cảnh báo phải đúng ở CẢ HAI cách hiểu:
    // dùng cận dưới khi nói "pin chạy quá lâu", cận trên khi nói "pin chạy quá ít".
    let count = if laptop { raw.battery_hours.map(|h| h as f64) } else { None };
    let op = count;
    let op_max = count.map(|c| c * 2.0);
    let na = |id: &str, title: &str| item(G, id, title, Na, format!("{} không có pin", raw.caps.family), "");

    // 1. Không bộ đếm nào được chạy lâu hơn tuổi của dòng máy.
    let title = "Giờ hoạt động so với ngày mở bán dòng máy";
    let max_hours = raw.today.zip(release_day(raw)).map(|(t, r)| ((t - r + FACTORY_DAYS) * 24) as f64);
    v.push(match (max_hours, ssd.is_some() || op.is_some()) {
        (Some(max), true) => {
            let mut w = Vec::new();
            if let Some((h, _)) = ssd.filter(|(h, _)| *h > max) {
                w.push(format!("SSD chạy {h:.0} giờ, nhiều hơn mức tối đa {max:.0} giờ"));
            }
            if let Some(h) = op.filter(|h| *h > max) {
                w.push(format!("pin chạy {h:.0} giờ, nhiều hơn mức tối đa {max:.0} giờ"));
            }
            x("x_age", title, w, format!("Tối đa hợp lý {max:.0} giờ."), "Số thấp hơn nhiều là bình thường.")
        }
        (None, _) => skipped("x_age", title, "Không biết đời máy này mở bán năm nào."),
        _ => skipped("x_age", title, "Không đọc được bộ đếm nào."),
    });

    // 2. Ghi quá nhanh so với số giờ bật là số liệu không thể có thật.
    let title = "Dữ liệu đã ghi so với giờ bật SSD";
    v.push(match ssd {
        Some((h, tb)) => {
            // 5 TB/giờ ≈ 1,4 GB/s liên tục suốt đời ổ.
            let w = if tb > 1.0 && tb > h.max(0.2) * 5.0 { vec![format!("{tb:.1} TB ghi trong {h:.0} giờ")] } else { vec![] };
            x("x_write_rate", title, w, format!("{tb:.1} TB / {h:.0} giờ."), "Chỉ bắt được số bị sửa vô lý.")
        }
        None => skipped("x_write_rate", title, "Không đọc được SMART."),
    });

    // 3. SSD gần như mới trong khi phần còn lại của máy đã dùng nhiều.
    let title = "SSD có mới bất thường so với máy không";
    // Tháng sai định dạng hoặc ở tương lai thì không dùng để cảnh báo.
    let typed = !exp.made.trim().is_empty();
    let made = parse_month(&exp.made).filter(|m| raw.today.is_some_and(|t| *m <= t));
    let used_elsewhere = [
        bat.cycles.filter(|c| laptop && *c > 100).map(|c| format!("pin đã {c} chu kỳ")),
        made.zip(raw.today).filter(|(m, t)| t - m > 270).map(|(m, t)| format!("sản xuất cách đây {} tháng", (t - m) / 30)),
    ];
    let used: Vec<String> = used_elsewhere.into_iter().flatten().collect();
    v.push(match ssd {
        Some((h, tb)) if laptop || made.is_some() => {
            let w = if tb < 1.0 && h < 50.0 && !used.is_empty() {
                vec![format!("SSD mới ghi {tb:.2} TB, {h:.0} giờ nhưng {} (máy tồn kho / gần như chưa dùng, hoặc đã thay SSD hay bo mạch)", used.join(", "))]
            } else {
                vec![]
            };
            x("x_ssd_new", title, w, format!("SSD {tb:.2} TB ghi, {h:.0} giờ."), "Xóa máy không đưa số SSD về 0, nên SSD mới bất thường gợi ý đã thay SSD hoặc bo mạch.")
        }
        Some(_) => skipped("x_ssd_new", title, "Máy không có pin để làm đồng hồ thứ hai. Nhập tháng sản xuất để đối chiếu. SSD thay rồi restore trông giống hệt máy ít dùng."),
        None => skipped("x_ssd_new", title, "Không đọc được SMART."),
    });

    // 4. Pin: đồng hồ riêng của bộ điều khiển pin.
    let title = "Pin có mới hơn SSD không (pin đã thay / bộ đếm bị reset)";
    v.push(if !laptop {
        na("x_battery_ssd", title)
    } else {
        match (op_max, ssd) {
            (Some(b), Some((h, _))) => {
                let w = if h > b * 1.1 + 100.0 { vec![format!("SSD đã bật {h:.0} giờ, pin mới chạy nhiều nhất {b:.0} giờ")] } else { vec![] };
                x("x_battery_ssd", title, w, format!("Pin {:.0}–{b:.0} giờ, SSD {h:.0} giờ.", b / 2.0), "Pin cũ lắp vào máy sẽ không bị phát hiện.")
            }
            _ => skipped("x_battery_ssd", title, "Máy không cho đọc số giờ chạy của pin hoặc SMART."),
        }
    });

    let title = "Chu kỳ sạc có hợp lý không";
    v.push(if !laptop {
        na("x_battery_wear", title)
    } else {
        match bat.cycles {
            Some(c) => {
                let mut w = Vec::new();
                if let Some(h) = op_max.filter(|h| c as f64 * 2.0 > *h) {
                    w.push(format!("{c} chu kỳ trong {h:.0} giờ là quá nhanh"));
                }
                if let Some(p) = bat.max_capacity.filter(|p| c >= 500 && *p >= 100) {
                    w.push(format!("{c} chu kỳ mà dung lượng vẫn {p}%"));
                }
                x("x_battery_wear", title, w, format!("{c} chu kỳ."), "Ít chu kỳ là bình thường nếu máy cắm sạc liên tục.")
            }
            None => skipped("x_battery_wear", title, "Không đọc được số chu kỳ."),
        }
    });

    // 5. Mốc người mua đọc được: tháng sản xuất.
    let title = "Đối chiếu với tháng sản xuất";
    v.push(match (made, raw.today) {
        (Some(m), Some(t)) => {
            let hours = ((t - m + 45) * 24) as f64;
            let mut w = Vec::new();
            if release_day(raw).is_some_and(|r| m < r - FACTORY_DAYS) {
                w.push("tháng sản xuất trước cả khi dòng máy ra mắt (kiểm lại số đã nhập)".into());
            }
            if let Some((h, _)) = ssd.filter(|(h, _)| *h > hours) {
                w.push(format!("SSD chạy {h:.0} giờ, lâu hơn thời gian từ khi sản xuất (SSD/bo mạch cũ hơn)"));
            }
            if let Some(b) = op.filter(|b| *b > hours + 120.0 * 24.0) {
                w.push(format!("pin chạy {b:.0} giờ, lâu hơn thời gian từ khi sản xuất"));
            }
            if let Some(b) = op_max.filter(|b| t - m > 270 && *b < hours * 0.4) {
                w.push(format!("pin mới chạy nhiều nhất {b:.0} giờ, trẻ hơn máy nhiều (pin đã thay?)"));
            }
            x("x_made", title, w, format!("Nhập: {}.", exp.made.trim()), "Sau khi thay bo mạch, ngày này có thể là của bo mới (mới có một người dùng báo, Apple chưa xác nhận).")
        }
        _ if typed => skipped("x_made", title, "Tháng nhập không hợp lệ, nhập lại MM/YYYY (không ở tương lai)."),
        _ => skipped("x_made", title, "Chưa nhập. macOS 27: Cài đặt > Cài đặt chung > Giới thiệu > Chứng nhận quy định (Regulatory Certification), dòng Date of Manufacture."),
    });

    // 6. Lần cài/xóa gần nhất: thông tin, không phải lỗi (xóa máy trước khi bán là bình thường).
    let title = "Lần xóa / cài macOS gần nhất";
    v.push(match &raw.setup {
        Some((date, days)) => {
            let mut note = String::from("Log lỗi và lịch sử cài đặt trước ngày này đã mất. Số của pin và SSD không theo đó mà về 0.");
            if let Some(first) = raw.first_install_days.filter(|f| f.abs_diff(*days) > 3) {
                note = format!("Lịch sử cài đặt bắt đầu cách đây {first} ngày, lệch với ngày thiết lập: mốc này không chắc. {note}");
            }
            if *days < 14 && ssd.is_some_and(|(_, tb)| tb > 1.0) {
                note = format!("Máy vừa được xóa/cài lại nhưng SSD đã dùng nhiều trước đó. {note}");
            }
            item(G, "x_erase", title, Info, format!("{date} ({days} ngày trước)"), note)
        }
        None => skipped("x_erase", title, "Không đọc được ngày thiết lập macOS."),
    });

    // 7. Những điều không phần mềm nào chứng minh được.
    for (id, title, why) in [
        ("u_history", "Lỗi / panic trước lần xóa hoặc DFU restore", "Xóa máy xóa luôn log. Không có nguồn nào còn lại để đọc."),
        ("u_parts", "Thay pin, SSD hoặc bo mạch bằng linh kiện cùng loại", "Bộ đếm đi theo linh kiện: thay bo mạch là đổi cả serial và số SSD. Chỉ có Parts & Service và trang bảo hành gợi ý được."),
        ("u_tamper", "Bộ đếm bị ghi lại bằng dụng cụ chuyên dụng", "Số được sửa cho hợp lý thì không phân biệt được với số thật."),
        ("u_serial", "Ngày sản xuất suy từ serial", "Apple dùng serial ngẫu nhiên từ 2021, không giải mã được ngày sản xuất."),
    ] {
        v.push(skipped(id, title, why));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iokit::parse_smart;
    use crate::model::Status;
    use serde_json::json;

    fn raw(poh: u64, tb: f64, op: Option<u64>, cycles: i64, cap: u32) -> Raw {
        let mut d = [0u8; 512];
        d[48..56].copy_from_slice(&((tb * 1e12 / 512_000.0) as u64).to_le_bytes());
        d[128..136].copy_from_slice(&poh.to_le_bytes());
        Raw {
            smart: Some(parse_smart(&d)),
            power: Some(vec![json!({"_name":"spbattery_information","sppower_battery_health_info":
                {"sppower_battery_cycle_count":cycles,"sppower_battery_health_maximum_capacity":format!("{cap}%")}})]),
            battery_hours: op,
            today: Some(days_from_civil(2026, 12, 28)),
            setup: Some(("05/07/2026".into(), 176)),
            first_install_days: Some(176),
            ..Default::default()
        }
    }

    fn run(r: &Raw, kind: &str, made: &str) -> Vec<Item> {
        let mut r = r.clone();
        let (name, id) = if kind == "air" { ("MacBook Air", "Mac15,12") } else { ("Mac mini", "Mac16,10") };
        r.caps = crate::models::tests::of(name, id, Some("Apple M3"), None);
        let r = &r;
        let mut v = Vec::new();
        evaluate(&mut v, r, &Expect { made: made.into(), ..Default::default() });
        v
    }

    fn warned(v: &[Item]) -> Vec<&str> {
        v.iter().filter(|i| i.status == Status::Warn).map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn calendar() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(parse_month("11/2024"), Some(days_from_civil(2024, 11, 1)));
        assert_eq!(parse_month("2024-11"), None);
    }

    #[test]
    fn honest_machines_do_not_warn() {
        // nặng tay, ít dùng, và máy mới xóa
        for r in [raw(1621, 244.0, Some(9169), 62, 94), raw(300, 4.0, Some(9000), 8, 100)] {
            assert!(warned(&run(&r, "air", "09/2024")).is_empty(), "{:?}", warned(&run(&r, "air", "09/2024")));
            assert!(warned(&run(&r, "mini", "")).is_empty());
        }
        let mut fresh = raw(1500, 30.0, Some(9000), 150, 92);
        fresh.setup = Some(("hôm nay".into(), 0));
        let v = run(&fresh, "air", "");
        assert!(warned(&v).is_empty());
        assert!(v.iter().find(|i| i.id == "x_erase").unwrap().note.contains("vừa được xóa"));
        assert!(v.iter().all(|i| i.status != Status::Pass), "không được coi là đã chứng minh");
    }

    #[test]
    fn contradictions_warn() {
        // pin trẻ hơn SSD (ngưỡng h > b*1.1+100)
        assert_eq!(warned(&run(&raw(3000, 40.0, Some(1000), 40, 100), "air", "")), ["x_battery_ssd"]);
        assert!(warned(&run(&raw(1200, 40.0, Some(1000), 40, 100), "air", "")).is_empty());
        // đúng nếu đơn vị là 2 giờ thì không được cảnh báo
        assert!(warned(&run(&raw(1900, 40.0, Some(1000), 40, 100), "air", "")).is_empty());
        // SSD gần như mới, pin đã dùng nhiều
        assert_eq!(warned(&run(&raw(10, 0.1, Some(5000), 300, 90), "air", "")), ["x_ssd_new"]);
        // máy mới thật: cả hai đều thấp
        assert!(warned(&run(&raw(10, 0.1, Some(200), 3, 100), "air", "")).is_empty());
        // giờ vượt tuổi dòng máy
        assert!(warned(&run(&raw(40_000, 40.0, None, 40, 95), "mini", "")).contains(&"x_age"));
        // ghi vô lý
        assert_eq!(warned(&run(&raw(10, 200.0, None, 40, 95), "mini", "")), ["x_write_rate"]);
        // chu kỳ vô lý
        assert_eq!(warned(&run(&raw(100, 2.0, Some(500), 600, 90), "air", "")), ["x_battery_wear"]);
        assert_eq!(warned(&run(&raw(1000, 20.0, Some(9000), 600, 100), "air", "")), ["x_battery_wear"]);
    }

    #[test]
    fn manufacture_month() {
        assert_eq!(warned(&run(&raw(20_000, 40.0, None, 0, 100), "mini", "06/2026")), ["x_made"]);
        assert_eq!(warned(&run(&raw(5, 0.1, None, 0, 100), "mini", "12/2024")), ["x_ssd_new"]);
        assert_eq!(warned(&run(&raw(200, 10.0, Some(1000), 40, 100), "air", "09/2024")), ["x_made"]);
    }

    #[test]
    fn nearly_unused_air_is_not_suspicious() {
        assert!(warned(&run(&raw(20, 0.3, Some(9000), 5, 100), "air", "")).is_empty());
    }

    #[test]
    fn bad_or_future_month_never_warns() {
        for bad in ["13/2024", "2024-09", "01/2030"] {
            let v = run(&raw(20_000, 0.1, Some(9000), 0, 100), "mini", bad);
            assert!(warned(&v).is_empty(), "{bad}");
            assert!(v.iter().find(|i| i.id == "x_made").unwrap().note.contains("không hợp lệ"), "{bad}");
        }
    }

    #[test]
    fn missing_data_is_unknown_not_clean() {
        for kind in ["air", "mini"] {
            let v = run(&Raw::default(), kind, "");
            assert!(warned(&v).is_empty());
            assert!(v.iter().all(|i| i.value != "không thấy mâu thuẫn"));
            assert!(v.iter().filter(|i| i.id.starts_with("u_")).all(|i| i.value == "KHÔNG THỂ XÁC ĐỊNH"));
        }
    }
}
