//! Số liệu có bị reset hay linh kiện có bị thay không? Đối chiếu chéo các nguồn độc lập.
//! Chỉ CẢNH BÁO khi các con số mâu thuẫn nhau; không thấy mâu thuẫn KHÔNG chứng minh là chưa reset.
use crate::collect::{battery_values, Expect, Raw};
use crate::i18n::t;
use crate::model::{item, Item, Status::*};
use crate::{k, tr};

fn g() -> String {
    format!("6b. {}", t("Were counters reset or parts swapped?"))
}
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

fn x(id: &str, title: &str, warn: Vec<String>, seen: String, limit: String) -> Item {
    if warn.is_empty() {
        item(g(), id, title, Info, t("no contradiction found"), format!("{seen} {limit}"))
    } else {
        item(g(), id, title, Warn, warn.join("; "), format!("{seen} {} {limit}", t("Ask the seller: this is suspicious, not proof.")))
    }
}

fn skipped(id: &str, title: &str, why: String) -> Item {
    item(g(), id, title, Info, t("CANNOT BE DETERMINED"), why)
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
    let na = |id: &str, title: &str| item(g(), id, title, Na, tr!("{0} has no battery", raw.caps.family), "");

    // 1. Không bộ đếm nào được chạy lâu hơn tuổi của dòng máy.
    let title = &t("Operating hours vs. model release date");
    let max_hours = raw.today.zip(release_day(raw)).map(|(t, r)| ((t - r + FACTORY_DAYS) * 24) as f64);
    v.push(match (max_hours, ssd.is_some() || op.is_some()) {
        (Some(max), true) => {
            let mut w = Vec::new();
            if let Some((h, _)) = ssd.filter(|(h, _)| *h > max) {
                w.push(tr!("SSD ran {0} hours, more than the maximum of {1} hours", format!("{h:.0}"), format!("{max:.0}")));
            }
            if let Some(h) = op.filter(|h| *h > max) {
                w.push(tr!("battery ran {0} hours, more than the maximum of {1} hours", format!("{h:.0}"), format!("{max:.0}")));
            }
            x("x_age", title, w, tr!("Plausible maximum: {0} hours.", format!("{max:.0}")), t("A much lower number is normal."))
        }
        (None, _) => skipped("x_age", title, t("The release year of this model is unknown.")),
        _ => skipped("x_age", title, t("No counter could be read.")),
    });

    // 2. Ghi quá nhanh so với số giờ bật là số liệu không thể có thật.
    let title = &t("Data written vs. SSD power-on hours");
    v.push(match ssd {
        Some((h, tb)) => {
            // 5 TB/giờ ≈ 1,4 GB/s liên tục suốt đời ổ.
            let w = if tb > 1.0 && tb > h.max(0.2) * 5.0 { vec![tr!("{0} TB written in {1} hours", format!("{tb:.1}"), format!("{h:.0}"))] } else { vec![] };
            x("x_write_rate", title, w, tr!("{0} TB / {1} hours.", format!("{tb:.1}"), format!("{h:.0}")), t("Only catches implausibly edited numbers."))
        }
        None => skipped("x_write_rate", title, t("SMART could not be read.")),
    });

    // 3. SSD gần như mới trong khi phần còn lại của máy đã dùng nhiều.
    let title = &t("Is the SSD suspiciously new for this Mac");
    // Tháng sai định dạng hoặc ở tương lai thì không dùng để cảnh báo.
    let typed = !exp.made.trim().is_empty();
    let made = parse_month(&exp.made).filter(|m| raw.today.is_some_and(|t| *m <= t));
    let used_elsewhere = [
        bat.cycles.filter(|c| laptop && *c > 100).map(|c| tr!("battery already at {0} cycles", c)),
        made.zip(raw.today).filter(|(m, t)| t - m > 270).map(|(m, t)| tr!("manufactured {0} months ago", (t - m) / 30)),
    ];
    let used: Vec<String> = used_elsewhere.into_iter().flatten().collect();
    v.push(match ssd {
        Some((h, tb)) if laptop || made.is_some() => {
            let w = if tb < 1.0 && h < 50.0 && !used.is_empty() {
                vec![tr!("SSD has only {0} TB written and {1} hours but {2} (old stock / barely used, or the SSD or logic board was replaced)", format!("{tb:.2}"), format!("{h:.0}"), used.join(", "))]
            } else {
                vec![]
            };
            x("x_ssd_new", title, w, tr!("SSD {0} TB written, {1} hours.", format!("{tb:.2}"), format!("{h:.0}")), t("Erasing does not reset SSD counters, so a suspiciously new SSD suggests a replaced SSD or logic board."))
        }
        Some(_) => skipped("x_ssd_new", title, t("No battery to act as a second clock. Enter the manufacture month to compare. A replaced and restored SSD looks exactly like a lightly used Mac.")),
        None => skipped("x_ssd_new", title, t("SMART could not be read.")),
    });

    // 4. Pin: đồng hồ riêng của bộ điều khiển pin.
    let title = &t("Is the battery newer than the SSD (replaced battery / reset counter)");
    v.push(if !laptop {
        na("x_battery_ssd", title)
    } else {
        match (op_max, ssd) {
            (Some(b), Some((h, _))) => {
                let w = if h > b * 1.1 + 100.0 { vec![tr!("SSD has been on {0} hours, the battery at most {1} hours", format!("{h:.0}"), format!("{b:.0}"))] } else { vec![] };
                x("x_battery_ssd", title, w, tr!("Battery {0}–{1} hours, SSD {2} hours.", format!("{:.0}", b / 2.0), format!("{b:.0}"), format!("{h:.0}")), t("A used battery fitted to this Mac would not be detected."))
            }
            _ => skipped("x_battery_ssd", title, t("This Mac does not expose battery hours or SMART.")),
        }
    });

    let title = &t("Are the charge cycles plausible");
    v.push(if !laptop {
        na("x_battery_wear", title)
    } else {
        match bat.cycles {
            Some(c) => {
                let mut w = Vec::new();
                if let Some(h) = op_max.filter(|h| c as f64 * 2.0 > *h) {
                    w.push(tr!("{0} cycles in {1} hours is too fast", c, format!("{h:.0}")));
                }
                if let Some(p) = bat.max_capacity.filter(|p| c >= 500 && *p >= 100) {
                    w.push(tr!("{0} cycles yet capacity is still {1}%", c, p));
                }
                x("x_battery_wear", title, w, tr!("{0} cycles.", c), t("Few cycles are normal for a Mac that stays plugged in."))
            }
            None => skipped("x_battery_wear", title, t("The cycle count could not be read.")),
        }
    });

    // 5. Mốc người mua đọc được: tháng sản xuất.
    let title = &t("Check against the manufacture month");
    v.push(match (made, raw.today) {
        (Some(m), Some(t)) => {
            let hours = ((t - m + 45) * 24) as f64;
            let mut w = Vec::new();
            if release_day(raw).is_some_and(|r| m < r - FACTORY_DAYS) {
                w.push(crate::i18n::t("manufacture month is earlier than the model launch (check what you entered)"));
            }
            if let Some((h, _)) = ssd.filter(|(h, _)| *h > hours) {
                w.push(tr!("SSD ran {0} hours, longer than the time since manufacture (older SSD/logic board)", format!("{h:.0}")));
            }
            if let Some(b) = op.filter(|b| *b > hours + 120.0 * 24.0) {
                w.push(tr!("battery ran {0} hours, longer than the time since manufacture", format!("{b:.0}")));
            }
            if let Some(b) = op_max.filter(|b| t - m > 270 && *b < hours * 0.4) {
                w.push(tr!("battery ran at most {0} hours, far younger than the Mac (replaced battery?)", format!("{b:.0}")));
            }
            x("x_made", title, w, tr!("Entered: {0}.", exp.made.trim()), crate::i18n::t("After a logic board replacement this date may be the new board's (one user report, not confirmed by Apple)."))
        }
        _ if typed => skipped("x_made", title, t("The month is not valid: enter MM/YYYY again (not in the future).")),
        _ => skipped("x_made", title, t("Not entered. On macOS 27: System Settings > General > About > Regulatory Certification, Date of Manufacture.")),
    });

    // 6. Lần cài/xóa gần nhất: thông tin, không phải lỗi (xóa máy trước khi bán là bình thường).
    let title = &t("Last macOS erase / install");
    v.push(match &raw.setup {
        Some((date, days)) => {
            let mut note = t("Error logs and install history before this date are gone. Battery and SSD counters do not reset with it.");
            if let Some(first) = raw.first_install_days.filter(|f| f.abs_diff(*days) > 3) {
                note = format!("{} {note}", tr!("Install history starts {0} days ago, which does not match the setup date: this date is uncertain.", first));
            }
            if *days < 14 && ssd.is_some_and(|(_, tb)| tb > 1.0) {
                note = format!("{} {note}", t("This Mac was just erased/reinstalled but its SSD had already been used a lot."));
            }
            item(g(), "x_erase", title, Info, tr!("{0} ({1} days ago)", date, days), note)
        }
        None => skipped("x_erase", title, t("The macOS setup date could not be read.")),
    });

    // 7. Những điều không phần mềm nào chứng minh được.
    for (id, title, why) in [
        ("u_history", k!("Faults / panics before the last erase or DFU restore"), k!("Erasing also removes the logs. Nothing is left to read.")),
        ("u_parts", k!("Battery, SSD or logic board swapped for a matching part"), k!("Counters travel with the part: a new logic board changes both the serial and the SSD numbers. Only Parts & Service and the coverage page can hint at it.")),
        ("u_tamper", k!("Counters rewritten with specialist tools"), k!("Numbers edited to look plausible cannot be told apart from real ones.")),
        ("u_serial", k!("Manufacture date derived from the serial"), k!("Apple has used random serials since 2021, so the date cannot be decoded.")),
    ] {
        v.push(skipped(id, &t(title), t(why)));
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
            setup: Some(("2026-07-05".into(), 176)),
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
        assert!(v.iter().find(|i| i.id == "x_erase").unwrap().note.contains("just erased"));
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
            assert!(v.iter().find(|i| i.id == "x_made").unwrap().note.contains("not valid"), "{bad}");
        }
    }

    #[test]
    fn missing_data_is_unknown_not_clean() {
        for kind in ["air", "mini"] {
            let v = run(&Raw::default(), kind, "");
            assert!(warned(&v).is_empty());
            assert!(v.iter().all(|i| i.value != t("no contradiction found")));
            assert!(v.iter().filter(|i| i.id.starts_with("u_")).all(|i| i.value == t("CANNOT BE DETERMINED")));
        }
    }
}
