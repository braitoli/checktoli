//! `system_profiler` trả một số GIÁ TRỊ theo ngôn ngữ của máy ("Đã bật", "Bình thường").
//! Đổi ngược về khóa tiếng Anh bằng chính bảng dịch của bộ báo cáo đó trên máy đang kiểm.
use serde_json::Value;
use std::path::Path;

type Tables = Vec<plist::Dictionary>;

/// Bảng dịch mọi ngôn ngữ: `Localizable.loctable` (macOS mới) hoặc `*.lproj/Localizable.strings`.
fn tables(reporter: &str) -> Tables {
    let dir = format!("/System/Library/SystemProfiler/{reporter}.spreporter/Contents/Resources");
    let dict = |p: &Path| plist::Value::from_file(p).ok().and_then(|v| v.into_dictionary());
    if let Some(all) = dict(&Path::new(&dir).join("Localizable.loctable")) {
        return all.into_iter().filter_map(|(_, v)| v.into_dictionary()).collect();
    }
    std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| dict(&e.path().join("Localizable.strings"))).collect()
}

/// `keys` xếp từ nhẹ đến nặng: hai khóa dịch trùng nhau (vd "Fair" và "Poor") thì lấy khóa nhẹ hơn,
/// không kết luận LỖI từ một chữ mơ hồ. Không nhận ra thì giữ nguyên để phần đánh giá ghi CHƯA KIỂM.
fn key_of<'a>(value: &str, keys: &[&'a str], tables: &Tables) -> Option<&'a str> {
    let value = value.trim();
    keys.iter().find(|k| **k == value).or_else(|| keys.iter().find(|k| tables.iter().any(|t| t.get(k).and_then(|v| v.as_string()) == Some(value)))).copied()
}

fn fix(v: Option<&mut Value>, keys: &[&str], tables: &Tables) {
    let Some(v) = v else { return };
    if let Some(k) = v.as_str().and_then(|s| key_of(s, keys, tables)) {
        *v = Value::from(k);
    }
}

pub const SECURE_BOOT: &[&str] = &["Full Security", "Medium Security", "Reduced Security", "Permissive Security", "No Security"];
pub const ENABLED: &[&str] = &["Enabled", "Disabled"];
pub const NO_YES: &[&str] = &["No", "Yes"];
pub const BATTERY: &[&str] = &["Good", "Normal", "Fair", "Replace Soon", "Poor", "Check Battery", "Replace Now", "Service Battery", "Service Recommended"];

/// A value macOS reports (normalized to English above), in the user's language. Anything else is shown as is.
pub fn word(x: &str) -> String {
    const WORDS: [&str; 20] = [
        crate::k!("Full Security"),
        crate::k!("Medium Security"),
        crate::k!("Reduced Security"),
        crate::k!("Permissive Security"),
        crate::k!("No Security"),
        crate::k!("Enabled"),
        crate::k!("Disabled"),
        crate::k!("No"),
        crate::k!("Yes"),
        crate::k!("Good"),
        crate::k!("Normal"),
        crate::k!("Fair"),
        crate::k!("Replace Soon"),
        crate::k!("Poor"),
        crate::k!("Check Battery"),
        crate::k!("Replace Now"),
        crate::k!("Service Battery"),
        crate::k!("Service Recommended"),
        crate::k!("Verified"),
        crate::k!("Failing"),
    ];
    WORDS.iter().find(|w| **w == x.trim()).map_or_else(|| x.to_string(), |w| crate::i18n::t(w))
}

pub fn ibridge(v: &mut Value) {
    apply_ibridge(v, &tables("SPiBridgeReporter"));
}

fn apply_ibridge(v: &mut Value, t: &Tables) {
    fix(v.get_mut("ibridge_secure_boot"), SECURE_BOOT, t);
    for k in ["ibridge_sb_sip", "ibridge_sb_ssv", "ibridge_sb_boot_args"] {
        fix(v.get_mut(k), ENABLED, t);
    }
    for k in ["ibridge_sb_other_kext", "ibridge_sb_device_mdm"] {
        fix(v.get_mut(k), NO_YES, t);
    }
}

pub fn power(list: &mut [Value]) {
    apply_power(list, &tables("SPPowerReporter"));
}

fn apply_power(list: &mut [Value], t: &Tables) {
    for b in list.iter_mut() {
        fix(b.get_mut("sppower_battery_health_info").and_then(|h| h.get_mut("sppower_battery_health")), BATTERY, t);
    }
}

/// "04/12/2026 (25 ngày trước)" -> "2026-12-04": only the date survives, without the Vietnamese words.
fn iso_date(s: &str) -> String {
    let date = s.split_whitespace().next().unwrap_or_default();
    match date.split('/').collect::<Vec<_>>()[..] {
        [d, m, y] => format!("{y}-{m}-{d}"),
        _ => date.to_string(),
    }
}

/// Hand-test results v0.3 stored as fixed sentences. Results with numbers or device names stay as recorded.
const HAND_RESULTS: [(&str, &str); 5] = [
    ("Đã xem đủ 6 màu", crate::k!("Viewed all 6 colors")),
    ("Thoát giữa chừng", crate::k!("Exited early")),
    ("Đã ghi và phát lại", crate::k!("Recorded and played back")),
    ("Touch ID nhận vân tay", crate::k!("Touch ID read the fingerprint")),
    ("Không nhận hoặc đã hủy", crate::k!("Not recognized, or cancelled")),
];

/// Reads a state saved by v0.3 and older, which stored finished Vietnamese sentences.
pub fn legacy_items(items: &mut [crate::model::Item]) {
    const EARLIER_RUN: &str = "(lần chạy trước) ";
    const PREVIOUS: &str = " Lần kiểm trước: ";
    const BY_HAND: &str = "người kiểm xác nhận máy không có";
    // Notes of the load tests hold measurements; other notes are instructions and get rewritten.
    const MEASURED: [&str; 5] = ["cpu", "gpu", "fan", "memory", "speed"];
    for i in items {
        if let Some(rest) = i.note.strip_prefix(EARLIER_RUN) {
            (i.old, i.note) = (true, rest.to_string());
        }
        if i.id == "x_erase" {
            i.prev = iso_date(i.note.split(PREVIOUS).nth(1).unwrap_or_default());
            i.value = iso_date(&i.value);
        }
        if i.value == BY_HAND {
            i.value = crate::i18n::t(crate::session::BY_HAND_NA);
        }
        if let Some((_, key)) = HAND_RESULTS.iter().find(|(old, _)| *old == i.value) {
            i.value = crate::i18n::t(key);
        }
        if !MEASURED.contains(&i.id.as_str()) {
            i.note = String::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vi() -> Tables {
        let d = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), plist::Value::String(v.to_string()))).collect();
        vec![d(&[("Full Security", "Bảo mật đầy đủ"), ("Reduced Security", "Bảo mật hạ cấp"), ("Enabled", "Đã bật"), ("Disabled", "Đã tắt"), ("No", "Không"), ("Yes", "Có"),
            ("Good", "Bình thường"), ("Fair", "Đề xuất bảo trì"), ("Poor", "Đề xuất bảo trì")])]
    }

    #[test]
    fn vietnamese_values_become_keys() {
        let mut v = json!({"ibridge_secure_boot": "Bảo mật đầy đủ", "ibridge_sb_sip": "Đã bật", "ibridge_sb_ssv": "Đã tắt",
            "ibridge_sb_other_kext": "Không", "ibridge_sb_device_mdm": "Có", "ibridge_sb_boot_args": "lạ"});
        apply_ibridge(&mut v, &vi());
        assert_eq!(v, json!({"ibridge_secure_boot": "Full Security", "ibridge_sb_sip": "Enabled", "ibridge_sb_ssv": "Disabled",
            "ibridge_sb_other_kext": "No", "ibridge_sb_device_mdm": "Yes", "ibridge_sb_boot_args": "lạ"}));
        let cell = |x: &str| json!({"sppower_battery_health_info": {"sppower_battery_health": x}});
        let mut p = vec![cell("Bình thường"), cell("Đề xuất bảo trì"), cell("Poor")];
        apply_power(&mut p, &vi());
        assert_eq!(p, vec![cell("Good"), cell("Fair"), cell("Poor")]);
    }

    /// Bảng dịch thật của máy đang chạy test: mọi ngôn ngữ đổi ngược được, và một chữ
    /// mang nghĩa xấu không bao giờ bị hiểu thành "đạt" vì trùng chữ tốt của ngôn ngữ khác.
    #[test]
    fn real_tables_never_turn_bad_into_good() {
        for (reporter, keys, good) in [("SPiBridgeReporter", SECURE_BOOT, 1), ("SPiBridgeReporter", ENABLED, 1),
            ("SPiBridgeReporter", NO_YES, 1), ("SPPowerReporter", BATTERY, 2)] {
            let t = tables(reporter);
            for (i, key) in keys.iter().enumerate() {
                for word in t.iter().filter_map(|table| table.get(key).and_then(|v| v.as_string())) {
                    let got = key_of(word, keys, &t).unwrap();
                    assert_eq!(keys[..good].contains(&got), i < good, "{reporter}: {key} = {word} -> {got}");
                }
            }
        }
    }
}
