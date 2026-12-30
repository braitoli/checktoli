//! Dữ liệu GIẢ LẬP cho nhiều đời máy: dùng để test và chụp màn hình, không phải máy thật.
use crate::collect::Raw;
use crate::iokit::parse_smart;
use crate::models::{caps, Detected};
use crate::reset::days_from_civil;
use serde_json::json;

pub const NAMES: &[&str] = &["air", "mini", "studio", "imac", "t2", "intel", "hdd", "unknown"];

pub fn raw(name: &str) -> Option<Raw> {
    // (dòng máy, mã đời, chip Apple, CPU Intel, chip bảo mật, RAM, ổ GB)
    let (family, id, chip, cpu, bridge, ram, disk) = match name {
        "air" => ("MacBook Air", "Mac15,12", Some("Apple M3"), None, None, "16 GB", 256),
        "mini" => ("Mac mini", "Mac16,10", Some("Apple M4"), None, None, "16 GB", 256),
        "studio" => ("Mac Studio", "Mac13,1", Some("Apple M1 Max"), None, None, "32 GB", 512),
        "imac" => ("iMac", "iMac21,1", Some("Apple M1"), None, None, "16 GB", 512),
        "t2" => ("MacBook Pro", "MacBookPro15,2", None, Some("Quad-Core Intel Core i5"), Some("Apple T2 Security Chip"), "8 GB", 256),
        "intel" => ("MacBook Air", "MacBookAir7,2", None, Some("Dual-Core Intel Core i5"), None, "8 GB", 128),
        "hdd" => ("iMac", "iMac14,2", None, Some("Quad-Core Intel Core i5"), None, "8 GB", 1000),
        // Đời máy giả định chưa có: phải vẫn chạy và nói là không nhận ra.
        "unknown" => ("MacBook Pro", "Mac99,1", Some("Apple M9"), None, None, "24 GB", 1000),
        _ => return None,
    };
    let generation = match name {
        "air" => "MacBook Air (13-inch, M3, 2024)",
        "mini" => "Mac mini (2024)",
        "studio" => "Mac Studio (2022)",
        "imac" => "iMac (24-inch, M1, 2021)",
        "t2" => "13\" MacBook Pro with Thunderbolt 3 and Touch ID (Mid 2018)",
        "intel" => "13\" MacBook Air (Early 2015)",
        _ => "27\" iMac (Late 2013)",
    };
    let generation = (name != "unknown").then(|| generation.to_string());
    let secure = chip.is_some() || bridge.is_some();
    let mut hw = json!({"machine_name": family, "machine_model": id, "physical_memory": ram, "serial_number": format!("SAMPLE-{}", name.to_uppercase())});
    if let Some(c) = chip {
        hw["chip_type"] = json!(c);
    }
    if let Some(c) = cpu {
        hw["cpu_type"] = json!(c);
        hw["current_processor_speed"] = json!("2.4 GHz");
    }
    if secure {
        hw["activation_lock_status"] = json!("activation_lock_disabled");
    }
    let ibridge = bridge.map(|b| json!({"ibridge_model_name": b, "ibridge_secure_boot": "Full Security"}))
        .or_else(|| chip.map(|_| json!({"ibridge_secure_boot": "Full Security", "ibridge_sb_sip": "Enabled", "ibridge_sb_ssv": "Enabled",
            "ibridge_sb_other_kext": "No", "ibridge_sb_device_mdm": "No"})));
    let laptop = family.starts_with("MacBook");
    let spinning = name == "hdd";
    let mut smart = [0u8; 512];
    smart[3] = 100;
    smart[4] = 10;
    smart[5] = 3;
    smart[48..56].copy_from_slice(&40_000_000u64.to_le_bytes());
    smart[128..136].copy_from_slice(&900u64.to_le_bytes());
    let power = laptop.then(|| vec![json!({"_name": "spbattery_information", "sppower_battery_health_info":
        {"sppower_battery_cycle_count": 212, "sppower_battery_health": "Good", "sppower_battery_health_maximum_capacity": "91%"}})]);
    let touch_id = laptop && secure;
    Some(Raw {
        caps: caps(&Detected { hardware: Some(&hw), ibridge: ibridge.as_ref(), touch_id, tb_ports: if family == "Mac Studio" { 4 } else { 2 }, generation }),
        hardware: Some(hw),
        power,
        disk_bytes: Some(disk * 1_000_000_000),
        disks: 1,
        spinning,
        smart_status: Some("Verified".into()),
        smart: (!spinning && name != "intel").then(|| parse_smart(&smart)),
        ibridge,
        enrollment: Some("Enrolled via DEP: No\nMDM enrollment: No\n".into()),
        hosts: Some(String::new()),
        panics: Some(vec![]),
        crashes: Some(1),
        setup: Some(("01/03/2026".into(), 300)),
        os_version: Some("15.0".into()),
        battery_hours: laptop.then_some(2500),
        today: Some(days_from_civil(2026, 12, 28)),
        first_install_days: Some(300),
        sip: Some("System Integrity Protection status: enabled.".into()),
        gatekeeper: Some("assessments enabled".into()),
        nvram: Some(String::new()),
        disabled_services: Some("disabled services = {\n}".into()),
        launch_items: Some(vec![]),
        profiles: Some(vec![]),
        wifi: Some(vec![json!({"spairport_airport_interfaces": [{"spairport_wireless_card_type": "x", "spairport_current_network_information": {}}]})]),
        bluetooth: Some(vec![json!({"controller_properties": {"controller_state": "attrib_on"}})]),
        battery_ratio: None,
    })
}
