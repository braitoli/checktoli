//! Accessory diagnostics backend: Bluetooth/HID telemetry, external physical drive inspection,
//! opportunistic native NVMe SMART (Thunderbolt/USB4 PCIe-tunneled only, zero kexts),
//! opt-in F_NOCACHE sequential/sustained-drop speed benchmark, read-only volume read benchmark,
//! and fast strided fake-capacity probe with guaranteed RAII temp cleanup.
use crate::i18n::t;
use crate::{iokit, sys, tr};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
const PROBE_MAGIC: [u8; 8] = *b"CHKTPRB1";

/// Shared state for background external drive benchmark / fake-capacity probe jobs.
#[derive(Default)]
pub struct AccessoryState {
    busy: AtomicBool,
    cancel: AtomicBool,
    progress: Mutex<DriveJobProgress>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveJobProgress {
    pub busy: bool,
    pub kind: String,
    pub mount_point: String,
    pub phase: String,
    pub percent: f64,
    pub detail: String,
    pub result: Option<DriveJobResult>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveJobResult {
    pub kind: String,
    pub mount_point: String,
    pub read_only: bool,
    pub bytes_tested: u64,
    pub write_mb_s: Option<f64>,
    pub read_mb_s: Option<f64>,
    pub initial_write_mb_s: Option<f64>,
    pub tail_write_mb_s: Option<f64>,
    pub sustained_drop: bool,
    pub verified: bool,
    pub corrupted_blocks: u64,
    pub wrapped_blocks: u64,
    pub blocks_checked: u64,
    pub cleaned_up: bool,
    pub summary: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BtAccessory {
    pub name: String,
    pub address: String,
    pub kind: String,
    pub minor_type: String,
    pub transport: String,
    pub connected: bool,
    pub vendor_id: String,
    pub product_id: String,
    pub battery_percent: Option<u8>,
    pub battery_left: Option<u8>,
    pub battery_right: Option<u8>,
    pub battery_case: Option<u8>,
    pub rssi: Option<i32>,
    pub services: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveVolume {
    pub device_id: String,
    pub name: String,
    pub mount_point: String,
    pub filesystem: String,
    pub writable: bool,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveSmart {
    pub status: String,
    pub note: String,
    pub critical_warning: Option<u8>,
    pub spare: Option<u8>,
    pub spare_threshold: Option<u8>,
    pub percent_used: Option<u8>,
    pub tb_read: Option<f64>,
    pub tb_written: Option<f64>,
    pub power_cycles: Option<u64>,
    pub power_on_hours: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub temp_c: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalDrive {
    pub bsd_name: String,
    pub media_name: String,
    pub total_bytes: u64,
    pub solid_state: bool,
    pub partition_scheme: String,
    pub bus_protocol: String,
    pub link_speed_label: String,
    pub link_speed_mbps: Option<u32>,
    pub link_warning: Option<String>,
    pub controller_vid_pid: String,
    pub controller_name: String,
    pub smart: DriveSmart,
    pub volumes: Vec<DriveVolume>,
}

impl AccessoryState {
    pub fn cancel_and_wait(&self) {
        self.cancel.store(true, Relaxed);
        for _ in 0..50 {
            if !self.busy.load(Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn route(self: &Arc<Self>, path: &str, body: Value) -> Option<Value> {
        let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
        match path {
            "accessories_bt" => Some(json!({ "devices": bt_accessories() })),
            "accessories_drives" => Some(json!({ "drives": external_drives() })),
            "accessories_drive_progress" => Some(json!(self.progress.lock().unwrap().clone())),
            "accessories_drive_cancel" => {
                self.cancel.store(true, Relaxed);
                Some(json!(self.progress.lock().unwrap().clone()))
            }
            "accessories_drive_bench" => {
                let mount = text("mountPoint");
                let mib = body["mib"].as_u64().unwrap_or(512).clamp(64, 4096) as usize;
                let read_only = body["readOnly"].as_bool().unwrap_or(false);
                self.start_drive_job("bench", mount, mib, read_only);
                Some(json!(self.progress.lock().unwrap().clone()))
            }
            "accessories_drive_probe" => {
                let mount = text("mountPoint");
                let mib = body["mib"].as_u64().unwrap_or(1024).clamp(128, 16384) as usize;
                self.start_drive_job("probe", mount, mib, false);
                Some(json!(self.progress.lock().unwrap().clone()))
            }
            _ => None,
        }
    }

    fn set_progress(&self, f: impl FnOnce(&mut DriveJobProgress)) {
        if let Ok(mut p) = self.progress.lock() {
            f(&mut p);
        }
    }

    fn start_drive_job(self: &Arc<Self>, kind: &str, mount_point: String, mib: usize, read_only: bool) {
        if !is_safe_external_mount(&mount_point) {
            self.set_progress(|p| {
                p.busy = false;
                p.kind = kind.into();
                p.mount_point = mount_point.clone();
                p.error = Some(t("Only mounted external volumes under /Volumes can be tested."));
                p.result = None;
            });
            return;
        }
        if self.busy.swap(true, Relaxed) {
            return;
        }
        self.cancel.store(false, Relaxed);
        let kind_owned = kind.to_string();
        self.set_progress(|p| {
            *p = DriveJobProgress {
                busy: true,
                kind: kind_owned.clone(),
                mount_point: mount_point.clone(),
                phase: t("Starting…"),
                percent: 0.0,
                detail: String::new(),
                result: None,
                error: None,
            };
        });

        let state = self.clone();
        std::thread::spawn(move || {
            let awake = std::process::Command::new("/usr/bin/caffeinate")
                .args(["-dims", "-w", &std::process::id().to_string()])
                .spawn();

            let mount_path = PathBuf::from(&mount_point);
            let outcome = if kind_owned == "probe" {
                run_fake_capacity_probe(&mount_path, mib, &state.cancel, &|phase, pct, detail| {
                    state.set_progress(|p| {
                        p.phase = phase;
                        p.percent = pct;
                        p.detail = detail;
                    });
                })
            } else if read_only {
                run_readonly_speed_bench(&mount_path, mib, &state.cancel, &|phase, pct, detail| {
                    state.set_progress(|p| {
                        p.phase = phase;
                        p.percent = pct;
                        p.detail = detail;
                    });
                })
            } else {
                run_rw_speed_bench(&mount_path, mib, &state.cancel, &|phase, pct, detail| {
                    state.set_progress(|p| {
                        p.phase = phase;
                        p.percent = pct;
                        p.detail = detail;
                    });
                })
            };

            if let Ok(mut c) = awake {
                let _ = c.kill();
                let _ = c.wait();
            }

            state.set_progress(|p| {
                p.busy = false;
                match outcome {
                    Ok(res) => {
                        p.percent = 100.0;
                        p.phase = t("Finished");
                        p.detail = res.summary.clone();
                        p.result = Some(res);
                        p.error = None;
                    }
                    Err(err) => {
                        p.phase = if state.cancel.load(Relaxed) { t("Stopped") } else { t("Error") };
                        p.error = Some(err);
                        p.result = None;
                    }
                }
            });
            state.busy.store(false, Relaxed);
        });
    }
}

/// Ensures drive tests ONLY target a real mounted external directory under `/Volumes/<name>`,
/// never `/` or the `/Volumes/Macintosh HD` symlink pointing to the boot volume.
pub fn is_safe_external_mount(mount_point: &str) -> bool {
    let p = Path::new(mount_point);
    if !p.is_absolute() || !mount_point.starts_with("/Volumes/") {
        return false;
    }
    let name = &mount_point["/Volumes/".len()..];
    if name.is_empty() || name.contains("..") {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(p) else { return false };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    fs::canonicalize(p).is_ok_and(|c| c.starts_with("/Volumes/") && c != Path::new("/Volumes"))
}

// MARK: Bluetooth & HID Telemetry

pub fn bt_accessories() -> Vec<BtAccessory> {
    let bt_raw = sys::profiler("SPBluetoothDataType").unwrap_or_default();
    let hid_raw = sys::plist_out("/usr/sbin/ioreg", &["-a", "-r", "-c", "AppleDeviceManagementHIDEventService", "-l"]);
    merge_bt_and_hid(&bt_raw, hid_raw.as_ref())
}

fn parse_percent(v: &Value) -> Option<u8> {
    if let Some(n) = v.as_u64() {
        return (n <= 100).then_some(n as u8);
    }
    let s = v.as_str()?.trim().trim_end_matches('%').trim();
    let n: u64 = s.parse().ok()?;
    (n <= 100).then_some(n as u8)
}

fn parse_rssi(v: &Value) -> Option<i32> {
    if let Some(n) = v.as_i64() {
        return (-127..=20).contains(&n).then_some(n as i32);
    }
    let s = v.as_str()?.trim().trim_end_matches("dBm").trim();
    let n: i32 = s.parse().ok()?;
    (-127..=20).contains(&n).then_some(n)
}

fn classify_bt_kind(minor: &str, name: &str, services: &str) -> String {
    let m = minor.to_lowercase();
    let n = name.to_lowercase();
    let s = services.to_lowercase();
    if m.contains("mouse") || m.contains("trackball") || n.contains("mouse") {
        "mouse".into()
    } else if m.contains("headphone")
        || m.contains("headset")
        || m.contains("speaker")
        || m.contains("earbud")
        || m.contains("audio")
        || n.contains("airpods")
        || n.contains("beats")
        || n.contains("buds")
        || n.contains("headphone")
        || s.contains("a2dp")
        || s.contains("avrcp")
        || s.contains("hfp")
    {
        "headphones".into()
    } else if m.contains("keyboard") || n.contains("keyboard") {
        "keyboard".into()
    } else {
        "other".into()
    }
}

pub fn merge_bt_and_hid(bt_profiler: &[Value], hid_plist: Option<&plist::Value>) -> Vec<BtAccessory> {
    let mut devices = Vec::new();
    for ctrl in bt_profiler {
        for (list_key, connected) in [("device_connected", true), ("device_not_connected", false)] {
            for entry in ctrl[list_key].as_array().into_iter().flatten() {
                let Some(obj) = entry.as_object() else { continue };
                for (name, props) in obj {
                    let minor = props["device_minorType"].as_str().unwrap_or_default().to_string();
                    let services = props["device_services"].as_str().unwrap_or_default().to_string();
                    let kind = classify_bt_kind(&minor, name, &services);
                    let bat_main = parse_percent(&props["device_batteryLevelMain"])
                        .or_else(|| parse_percent(&props["device_batteryLevel"]));
                    let bat_left = parse_percent(&props["device_batteryLevelLeft"]);
                    let bat_right = parse_percent(&props["device_batteryLevelRight"]);
                    let bat_case = parse_percent(&props["device_batteryLevelCase"]);
                    // Only include disconnected devices if they are mice/headphones with known metadata.
                    if !connected && kind != "mouse" && kind != "headphones" {
                        continue;
                    }
                    devices.push(BtAccessory {
                        name: name.clone(),
                        address: props["device_address"].as_str().unwrap_or_default().to_string(),
                        kind,
                        minor_type: minor,
                        transport: "Bluetooth".into(),
                        connected,
                        vendor_id: props["device_vendorID"].as_str().unwrap_or_default().to_string(),
                        product_id: props["device_productID"].as_str().unwrap_or_default().to_string(),
                        battery_percent: bat_main,
                        battery_left: bat_left,
                        battery_right: bat_right,
                        battery_case: bat_case,
                        rssi: parse_rssi(&props["device_rssi"]),
                        services,
                    });
                }
            }
        }
    }

    // Merge HID battery levels from AppleDeviceManagementHIDEventService (covers BT Classic/BLE & USB mice).
    if let Some(arr) = hid_plist.and_then(|p| p.as_array()) {
        for item in arr {
            let Some(dict) = item.as_dictionary() else { continue };
            let product = dict.get("Product").and_then(|v| v.as_string()).unwrap_or_default().trim();
            if product.is_empty() || product.starts_with("Apple Internal") {
                continue;
            }
            let transport = dict.get("Transport").and_then(|v| v.as_string()).unwrap_or_default();
            if transport.eq_ignore_ascii_case("FIFO") || transport.eq_ignore_ascii_case("SPI") {
                continue;
            }
            let battery = dict.get("BatteryPercent").and_then(|v| v.as_unsigned_integer()).and_then(|n| (n <= 100).then_some(n as u8));
            let vid = dict.get("VendorID").and_then(|v| v.as_unsigned_integer()).map(|n| format!("0x{n:04X}")).unwrap_or_default();
            let pid = dict.get("ProductID").and_then(|v| v.as_unsigned_integer()).map(|n| format!("0x{n:04X}")).unwrap_or_default();
            let usage = dict.get("PrimaryUsage").and_then(|v| v.as_unsigned_integer()).unwrap_or(0);
            let kind = if usage == 2 || product.to_lowercase().contains("mouse") {
                "mouse".to_string()
            } else {
                classify_bt_kind("", product, "")
            };

            if let Some(existing) = devices.iter_mut().find(|d| {
                d.name.eq_ignore_ascii_case(product)
                    || (!vid.is_empty() && !pid.is_empty() && d.vendor_id.eq_ignore_ascii_case(&vid) && d.product_id.eq_ignore_ascii_case(&pid))
            }) {
                if existing.battery_percent.is_none() {
                    existing.battery_percent = battery;
                }
            } else if kind == "mouse" || battery.is_some() {
                devices.push(BtAccessory {
                    name: product.to_string(),
                    address: dict.get("DeviceAddress").and_then(|v| v.as_string()).unwrap_or_default().to_string(),
                    kind,
                    minor_type: if usage == 2 { "Mouse".into() } else { String::new() },
                    transport: if transport.is_empty() { "HID".into() } else { transport.to_string() },
                    connected: true,
                    vendor_id: vid,
                    product_id: pid,
                    battery_percent: battery,
                    battery_left: None,
                    battery_right: None,
                    battery_case: None,
                    rssi: None,
                    services: String::new(),
                });
            }
        }
    }

    // Connected devices first, then mice/headphones, then by name.
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
    devices
}

// MARK: External Drives & SSD Enclosures

/// Identifies common USB/Thunderbolt/USB4 NVMe & SATA enclosure bridge controllers from VID:PID.
pub fn identify_controller(vid: Option<u16>, pid: Option<u16>, fallback_name: Option<&str>) -> String {
    let known = match (vid, pid) {
        (Some(0x0bda), Some(0x9210)) => Some("Realtek RTL9210 / RTL9210B (USB 3.2 Gen 2 NVMe/SATA)"),
        (Some(0x0bda), Some(0x9201)) => Some("Realtek RTL9201 (USB 3.2 SATA)"),
        (Some(0x174c), Some(0x2362)) => Some("ASMedia ASM2362 (USB 3.2 Gen 2 NVMe)"),
        (Some(0x174c), Some(0x2364)) => Some("ASMedia ASM2364 (USB 3.2 Gen 2x2 NVMe)"),
        (Some(0x174c), Some(0x2464)) => Some("ASMedia ASM2464PD (USB4 / Thunderbolt NVMe)"),
        (Some(0x174c), Some(0x55aa)) => Some("ASMedia ASM1153E / ASM1051 (USB 3.0 SATA)"),
        (Some(0x152d), Some(0x0583)) => Some("JMicron JMS583 (USB 3.2 Gen 2 NVMe)"),
        (Some(0x152d), Some(0x0578)) => Some("JMicron JMS578 (USB 3.0 SATA)"),
        (Some(0x152d), Some(0x0567)) => Some("JMicron JMS567 (USB 3.0 SATA)"),
        (Some(0x2109), Some(0x0715)) => Some("VIA Labs VL715 / VL716 (USB 3.0 SATA)"),
        (Some(0x04e8), Some(0x61f5)) => Some("Samsung Portable SSD T5"),
        (Some(0x04e8), Some(0x4001)) => Some("Samsung Portable SSD T7 / T9"),
        (Some(0x0781), Some(0x55ae)) => Some("SanDisk Extreme Portable SSD"),
        (Some(0x8086), Some(0x15ea)) | (Some(0x8086), Some(0x15eb)) => Some("Intel JHL7440 Titan Ridge (Thunderbolt 3)"),
        (Some(0x8086), Some(0x0b26)) => Some("Intel JHL8440 Goshen Ridge (Thunderbolt 4 / USB4)"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    fallback_name.filter(|s| !s.trim().is_empty()).unwrap_or("").to_string()
}

/// Decodes macOS IOKit `UsbDeviceSpeed` / `Device Speed` into (label, Mbps).
pub fn decode_usb_speed(code: i64) -> (&'static str, u32) {
    match code {
        0 => ("USB 1.0 (1.5 Mbps)", 2),
        1 => ("USB 1.1 (12 Mbps)", 12),
        2 => ("USB 2.0 (480 Mbps)", 480),
        3 => ("USB 3.0 / 3.2 Gen 1 (5 Gbps)", 5_000),
        4 => ("USB 3.2 Gen 2 (10 Gbps)", 10_000),
        5 => ("USB 3.2 Gen 2x2 (20 Gbps)", 20_000),
        _ => ("USB", 0),
    }
}

fn parse_tb_speed_mbps(tb_profiler: &[Value]) -> Option<(String, u32)> {
    for bus in tb_profiler {
        for item in bus["_items"].as_array().into_iter().flatten() {
            let speed = item["receptacle_1_tag"]["current_speed_key"]
                .as_str()
                .or_else(|| item["current_speed_key"].as_str())
                .unwrap_or_default();
            if speed.contains("80") {
                return Some(("Thunderbolt 5 / USB4 (80 Gbps)".into(), 80_000));
            }
            if speed.contains("40") {
                return Some(("Thunderbolt / USB4 (40 Gbps)".into(), 40_000));
            }
            if speed.contains("20") {
                return Some(("Thunderbolt / USB4 (20 Gbps)".into(), 20_000));
            }
            if speed.contains("10") {
                return Some(("Thunderbolt (10 Gbps)".into(), 10_000));
            }
        }
    }
    None
}

fn resolve_link_speed(bus_protocol: &str, bus: &iokit::DiskBusInfo, tb_profiler: &[Value], solid_state: bool) -> (String, Option<u32>, Option<String>) {
    if bus.is_thunderbolt || bus_protocol.eq_ignore_ascii_case("Thunderbolt") || (bus_protocol.contains("PCI") && bus.is_nvme) {
        if let Some((label, mbps)) = parse_tb_speed_mbps(tb_profiler) {
            return (label, Some(mbps), None);
        }
        if let (Some(gen), Some(lanes)) = (bus.pci_link_speed, bus.pci_link_width) {
            let gbps_per_lane = match gen {
                1 => 2,
                2 => 4,
                3 => 8,
                4 => 16,
                5 => 32,
                _ => 8,
            };
            let mbps = (gbps_per_lane * lanes as u32 * 1000).min(80_000);
            return (format!("PCIe Gen{gen} x{lanes} (Thunderbolt/USB4)"), Some(mbps), None);
        }
        return ("Thunderbolt / USB4 (40 Gbps)".into(), Some(40_000), None);
    }
    if let Some(code) = bus.usb_speed_code {
        let (label, mbps) = decode_usb_speed(code);
        let warn = if code <= 2 {
            Some(if solid_state {
                t("Connected at USB 2.0 (480 Mbps): check for a charging-only cable, slow hub, or USB 2.0 port.")
            } else {
                t("Connected at USB 2.0 (480 Mbps): transfer speed will be capped around 35–42 MB/s.")
            })
        } else {
            None
        };
        return (label.into(), (mbps > 0).then_some(mbps), warn);
    }
    if !bus_protocol.is_empty() {
        return (bus_protocol.to_string(), None, None);
    }
    (t("Unknown link speed"), None, None)
}

fn plist_u64(d: &plist::Dictionary, key: &str) -> Option<u64> {
    d.get(key).and_then(|v| v.as_unsigned_integer())
}

fn plist_str<'a>(d: &'a plist::Dictionary, key: &str) -> &'a str {
    d.get(key).and_then(|v| v.as_string()).unwrap_or_default()
}

fn plist_bool(d: &plist::Dictionary, key: &str) -> bool {
    d.get(key).and_then(|v| v.as_boolean()).unwrap_or(false)
}

pub fn external_drives() -> Vec<ExternalDrive> {
    let Some(phys_plist) = sys::plist_out("/usr/sbin/diskutil", &["list", "-plist", "external", "physical"]) else {
        return Vec::new();
    };
    let Some(phys_dict) = phys_plist.as_dictionary() else { return Vec::new() };
    let whole_disks: Vec<String> = phys_dict
        .get("WholeDisks")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_string().map(String::from))
        .collect();
    if whole_disks.is_empty() {
        return Vec::new();
    }

    // Also inspect `diskutil list -plist external` so APFS synthesized containers backed by external physical stores are found.
    let all_ext = sys::plist_out("/usr/sbin/diskutil", &["list", "-plist", "external"]);
    let all_entries: Vec<&plist::Dictionary> = all_ext
        .as_ref()
        .and_then(|p| p.as_dictionary())
        .and_then(|d| d.get("AllDisksAndPartitions"))
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_dictionary())
        .collect();

    // Opportunistic native NVMe SMART across all NVMe SMART-capable services (never uses USB-SAT kexts).
    let smart_map: HashMap<String, iokit::Smart> = iokit::nvme_smart_all().into_iter().collect();
    let tb_profiler = sys::profiler("SPThunderboltDataType").unwrap_or_default();

    let mut out = Vec::new();
    for bsd in whole_disks {
        let info_plist = sys::plist_out("/usr/sbin/diskutil", &["info", "-plist", &bsd]);
        let Some(info) = info_plist.as_ref().and_then(|p| p.as_dictionary()) else { continue };

        let media_name = {
            let m = plist_str(info, "MediaName");
            if m.is_empty() { plist_str(info, "IORegistryEntryName") } else { m }.to_string()
        };
        let total_bytes = plist_u64(info, "TotalSize").or_else(|| plist_u64(info, "Size")).unwrap_or(0);
        let solid_state = plist_bool(info, "SolidState");
        let partition_scheme = plist_str(info, "Content").to_string();
        let bus_protocol = plist_str(info, "BusProtocol").to_string();
        let bus = iokit::disk_bus_info(&bsd);

        let (link_speed_label, link_speed_mbps, link_warning) = resolve_link_speed(&bus_protocol, &bus, &tb_profiler, solid_state);

        let (vid, pid) = if bus.usb_vendor_id.is_some() {
            (bus.usb_vendor_id, bus.usb_product_id)
        } else {
            (bus.pci_vendor_id, bus.pci_device_id)
        };
        let controller_vid_pid = match (vid, pid) {
            (Some(v), Some(p)) => format!("0x{v:04X}:0x{p:04X}"),
            _ => String::new(),
        };
        let usb_label = [bus.usb_vendor_name.as_deref().unwrap_or(""), bus.usb_product_name.as_deref().unwrap_or("")]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let controller_name = identify_controller(vid, pid, Some(&usb_label));

        // Gather all mounted volume device identifiers belonging to this physical disk.
        let mut vol_ids: Vec<String> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let prefix = format!("{bsd}s");
        for entry in &all_entries {
            let dev_id = plist_str(entry, "DeviceIdentifier");
            if dev_id == bsd {
                for part in entry.get("Partitions").and_then(|v| v.as_array()).into_iter().flatten() {
                    if let Some(pd) = part.as_dictionary() {
                        let pid_str = plist_str(pd, "DeviceIdentifier");
                        if !plist_str(pd, "MountPoint").is_empty() && seen_ids.insert(pid_str.to_string()) {
                            vol_ids.push(pid_str.to_string());
                        }
                    }
                }
            }
            // APFS synthesized container whose physical store lives on this physical disk (e.g. disk4s2).
            let backed_by_disk = entry
                .get("APFSPhysicalStores")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_dictionary())
                .any(|s| plist_str(s, "DeviceIdentifier").starts_with(&prefix));
            if backed_by_disk {
                for vol in entry.get("APFSVolumes").and_then(|v| v.as_array()).into_iter().flatten() {
                    if let Some(vd) = vol.as_dictionary() {
                        let vid_str = plist_str(vd, "DeviceIdentifier");
                        if !plist_str(vd, "MountPoint").is_empty() && seen_ids.insert(vid_str.to_string()) {
                            vol_ids.push(vid_str.to_string());
                        }
                    }
                }
            }
        }

        let mut volumes = Vec::new();
        for vid_str in vol_ids {
            let Some(vp) = sys::plist_out("/usr/sbin/diskutil", &["info", "-plist", &vid_str]) else { continue };
            let Some(vd) = vp.as_dictionary() else { continue };
            let mount_point = plist_str(vd, "MountPoint").to_string();
            if mount_point.is_empty() {
                continue;
            }
            let fs_name = {
                let f = plist_str(vd, "FilesystemName");
                if f.is_empty() { plist_str(vd, "FilesystemType") } else { f }.to_string()
            };
            let writable = plist_bool(vd, "WritableVolume");
            let v_total = plist_u64(vd, "APFSContainerSize")
                .or_else(|| plist_u64(vd, "VolumeTotalSpace"))
                .or_else(|| plist_u64(vd, "TotalSize"))
                .unwrap_or(total_bytes);
            let v_free = plist_u64(vd, "APFSContainerFree")
                .or_else(|| plist_u64(vd, "VolumeFreeSpace"))
                .or_else(|| plist_u64(vd, "FreeSpace"))
                .unwrap_or(0);
            let name = {
                let n = plist_str(vd, "VolumeName");
                if n.is_empty() {
                    Path::new(&mount_point).file_name().and_then(|s| s.to_str()).unwrap_or(&vid_str)
                } else {
                    n
                }
                .to_string()
            };
            volumes.push(DriveVolume {
                device_id: vid_str,
                name,
                mount_point,
                filesystem: fs_name,
                writable,
                total_bytes: v_total,
                free_bytes: v_free,
            });
        }

        let smart = if let Some(s) = smart_map.get(&bsd) {
            DriveSmart {
                status: "supported".into(),
                note: t("Native NVMe SMART read over Thunderbolt/USB4 PCIe tunnel."),
                critical_warning: Some(s.critical_warning),
                spare: Some(s.spare),
                spare_threshold: Some(s.spare_threshold),
                percent_used: Some(s.percent_used),
                tb_read: Some((s.tb_read * 100.0).round() / 100.0),
                tb_written: Some((s.tb_written * 100.0).round() / 100.0),
                power_cycles: Some(s.power_cycles.min(u64::MAX as u128) as u64),
                power_on_hours: Some(s.power_on_hours.min(u64::MAX as u128) as u64),
                unsafe_shutdowns: Some(s.unsafe_shutdowns.min(u64::MAX as u128) as u64),
                media_errors: Some(s.media_errors.min(u64::MAX as u128) as u64),
                temp_c: s.temp_c,
            }
        } else if bus.is_usb || bus_protocol.eq_ignore_ascii_case("USB") {
            DriveSmart {
                status: "usb_unsupported".into(),
                note: t("Not supported over USB on macOS"),
                critical_warning: None,
                spare: None,
                spare_threshold: None,
                percent_used: None,
                tb_read: None,
                tb_written: None,
                power_cycles: None,
                power_on_hours: None,
                unsafe_shutdowns: None,
                media_errors: None,
                temp_c: None,
            }
        } else {
            DriveSmart {
                status: "unavailable".into(),
                note: t("SMART health data is not exposed by this enclosure."),
                critical_warning: None,
                spare: None,
                spare_threshold: None,
                percent_used: None,
                tb_read: None,
                tb_written: None,
                power_cycles: None,
                power_on_hours: None,
                unsafe_shutdowns: None,
                media_errors: None,
                temp_c: None,
            }
        };

        out.push(ExternalDrive {
            bsd_name: bsd,
            media_name,
            total_bytes,
            solid_state,
            partition_scheme,
            bus_protocol,
            link_speed_label,
            link_speed_mbps,
            link_warning,
            controller_vid_pid,
            controller_name,
            smart,
            volumes,
        });
    }
    out
}

// MARK: RAII Cleanup Guards

struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
    fn remove_now(&self) -> bool {
        if !self.path.exists() {
            return true;
        }
        fs::remove_file(&self.path).is_ok()
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
    fn remove_now(&self) -> bool {
        if !self.path.exists() {
            return true;
        }
        fs::remove_dir_all(&self.path).is_ok()
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn nonce_u64() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    splitmix64(nanos ^ ((std::process::id() as u64) << 32))
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn set_nocache(f: &File) {
    unsafe {
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
}

// MARK: Opt-in Sequential Read/Write + Sustained Write-Drop Benchmark

pub fn run_rw_speed_bench(
    dir: &Path,
    mib: usize,
    cancel: &AtomicBool,
    progress: &dyn Fn(String, f64, String),
) -> Result<DriveJobResult, String> {
    const CHUNK: usize = 8 << 20; // 8 MiB
    let chunks = ((mib << 20) / CHUNK).max(2);
    let total_bytes = (chunks * CHUNK) as u64;
    let nonce = nonce_u64();
    let path = dir.join(format!(".checktoli-bench-{}-{nonce:x}.tmp", std::process::id()));
    let guard = TempFileGuard::new(path.clone());

    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| tr!("Cannot create temporary benchmark file: {0}", e))?;
    set_nocache(&f);

    let data: Vec<u8> = (0..CHUNK as u64 / 8).flat_map(|i| splitmix64(nonce ^ i).to_le_bytes()).collect();
    let mut chunk_write_speeds: Vec<f64> = Vec::with_capacity(chunks);

    let write_start = Instant::now();
    for idx in 0..chunks {
        if cancel.load(Relaxed) {
            drop(f);
            let _ = guard.remove_now();
            return Err(t("Stopped"));
        }
        let ct = Instant::now();
        f.write_all(&data).map_err(|e| tr!("Write failed: {0}", e))?;
        let secs = ct.elapsed().as_secs_f64().max(1e-6);
        chunk_write_speeds.push(CHUNK as f64 / 1e6 / secs);
        let pct = ((idx + 1) as f64 / chunks as f64) * 50.0;
        let cur_mb_s = (idx + 1) as f64 * CHUNK as f64 / 1e6 / write_start.elapsed().as_secs_f64().max(1e-6);
        progress(t("Writing temporary benchmark file…"), pct, format!("{cur_mb_s:.0} MB/s"));
    }
    f.sync_all().map_err(|e| tr!("Sync failed: {0}", e))?;
    let write_mb_s = total_bytes as f64 / 1e6 / write_start.elapsed().as_secs_f64().max(1e-6);

    // Measure sustained write drop: compare first quarter vs last quarter average speed.
    let q = (chunks / 4).max(1);
    let initial_write = chunk_write_speeds[..q].iter().sum::<f64>() / q as f64;
    let tail_write = chunk_write_speeds[chunks - q..].iter().sum::<f64>() / q as f64;
    let sustained_drop = chunks >= 8 && initial_write > 80.0 && tail_write < initial_write * 0.6;

    f.rewind().map_err(|e| tr!("Seek failed: {0}", e))?;
    let mut buf = vec![0u8; CHUNK];
    let mut same = true;
    let mut read_spent = Duration::ZERO;
    for idx in 0..chunks {
        if cancel.load(Relaxed) {
            drop(f);
            let _ = guard.remove_now();
            return Err(t("Stopped"));
        }
        let rt = Instant::now();
        f.read_exact(&mut buf).map_err(|e| tr!("Read failed: {0}", e))?;
        read_spent += rt.elapsed();
        same &= buf == data;
        let pct = 50.0 + ((idx + 1) as f64 / chunks as f64) * 50.0;
        let cur_mb_s = (idx + 1) as f64 * CHUNK as f64 / 1e6 / read_spent.as_secs_f64().max(1e-6);
        progress(t("Reading back and verifying…"), pct, format!("{cur_mb_s:.0} MB/s"));
    }
    let read_mb_s = total_bytes as f64 / 1e6 / read_spent.as_secs_f64().max(1e-6);

    drop(f);
    let cleaned_up = guard.remove_now();

    let (status, summary) = if !same {
        ("fail".into(), tr!("Data verification failed after reading back ({0} MB/s write, {1} MB/s read).", write_mb_s.round() as u64, read_mb_s.round() as u64))
    } else if sustained_drop {
        ("warn".into(), tr!("Write {0} MB/s · Read {1} MB/s · Sustained write drop detected ({2} → {3} MB/s).", write_mb_s.round() as u64, read_mb_s.round() as u64, initial_write.round() as u64, tail_write.round() as u64))
    } else {
        ("pass".into(), tr!("Write {0} MB/s · Read {1} MB/s · Data verified intact.", write_mb_s.round() as u64, read_mb_s.round() as u64))
    };

    Ok(DriveJobResult {
        kind: "bench".into(),
        mount_point: dir.to_string_lossy().into_owned(),
        read_only: false,
        bytes_tested: total_bytes,
        write_mb_s: Some((write_mb_s * 10.0).round() / 10.0),
        read_mb_s: Some((read_mb_s * 10.0).round() / 10.0),
        initial_write_mb_s: Some((initial_write * 10.0).round() / 10.0),
        tail_write_mb_s: Some((tail_write * 10.0).round() / 10.0),
        sustained_drop,
        verified: same,
        corrupted_blocks: if same { 0 } else { 1 },
        wrapped_blocks: 0,
        blocks_checked: chunks as u64,
        cleaned_up,
        summary,
        status,
    })
}

// MARK: Read-Only Volume Sequential Read Benchmark (e.g. NTFS on macOS)

fn collect_readable_files(dir: &Path, max_depth: usize, out: &mut Vec<(PathBuf, u64)>) {
    if max_depth == 0 || out.len() >= 2000 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() && meta.len() >= (1 << 20) {
            out.push((entry.path(), meta.len()));
        } else if meta.is_dir() {
            collect_readable_files(&entry.path(), max_depth - 1, out);
        }
    }
}

pub fn run_readonly_speed_bench(
    dir: &Path,
    mib: usize,
    cancel: &AtomicBool,
    progress: &dyn Fn(String, f64, String),
) -> Result<DriveJobResult, String> {
    progress(t("Scanning readable files on read-only volume…"), 5.0, String::new());
    let mut files = Vec::new();
    collect_readable_files(dir, 3, &mut files);
    files.sort_by_key(|a| std::cmp::Reverse(a.1));

    let target_bytes = (mib as u64) << 20;
    let min_bytes: u64 = 4 << 20;
    let available: u64 = files.iter().map(|(_, sz)| *sz).sum();
    if available < min_bytes {
        return Err(t("No readable files large enough (at least 4 MB) on this read-only volume to measure read speed."));
    }
    let goal = target_bytes.min(available);

    let mut buf = vec![0u8; 4 << 20];
    let mut total_read: u64 = 0;
    let mut spent = Duration::ZERO;

    for (path, _) in files {
        if total_read >= goal {
            break;
        }
        let Ok(mut f) = File::open(&path) else { continue };
        set_nocache(&f);
        loop {
            if cancel.load(Relaxed) {
                return Err(t("Stopped"));
            }
            let rt = Instant::now();
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    spent += rt.elapsed();
                    total_read += n as u64;
                    let pct = ((total_read as f64 / goal as f64) * 100.0).min(99.0);
                    let mb_s = total_read as f64 / 1e6 / spent.as_secs_f64().max(1e-6);
                    progress(t("Reading existing files (read-only)…"), pct, format!("{mb_s:.0} MB/s"));
                    if total_read >= goal {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }

    if total_read < min_bytes {
        return Err(t("Could not read enough data from this read-only volume."));
    }
    let read_mb_s = total_read as f64 / 1e6 / spent.as_secs_f64().max(1e-6);
    Ok(DriveJobResult {
        kind: "bench".into(),
        mount_point: dir.to_string_lossy().into_owned(),
        read_only: true,
        bytes_tested: total_read,
        write_mb_s: None,
        read_mb_s: Some((read_mb_s * 10.0).round() / 10.0),
        initial_write_mb_s: None,
        tail_write_mb_s: None,
        sustained_drop: false,
        verified: true,
        corrupted_blocks: 0,
        wrapped_blocks: 0,
        blocks_checked: total_read / (1 << 20),
        cleaned_up: true,
        summary: tr!("Read-only volume: {0} MB/s sequential read (no writes performed).", read_mb_s.round() as u64),
        status: "pass".into(),
    })
}

// MARK: Fast Strided Fake-Capacity Probe

/// Stamps deterministic magic + nonce + file_id + block_index + FNV checksum into a 1 MiB block.
pub fn stamp_probe_block(buf: &mut [u8], nonce: u64, file_id: u32, block_idx: u32) {
    let len = buf.len();
    assert!(len >= 4096);
    // Fill stride windows (head 4KB, mid 4KB, tail 4KB) with deterministic PRNG bytes so verification is fast & catches partial corruption.
    let offsets = [0usize, (len / 2) & !7, len - 4096];
    for (slot, &off) in offsets.iter().enumerate() {
        let mut seed = splitmix64(nonce ^ ((file_id as u64) << 32) ^ ((block_idx as u64) << 8) ^ (slot as u64));
        for i in (off..off + 4096).step_by(8) {
            seed = splitmix64(seed);
            buf[i..i + 8].copy_from_slice(&seed.to_le_bytes());
        }
    }
    // Header at byte 0..32: [magic(8), nonce(8), file_id(4), block_idx(4), checksum(8)]
    buf[0..8].copy_from_slice(&PROBE_MAGIC);
    buf[8..16].copy_from_slice(&nonce.to_le_bytes());
    buf[16..20].copy_from_slice(&file_id.to_le_bytes());
    buf[20..24].copy_from_slice(&block_idx.to_le_bytes());
    let csum = probe_block_checksum(buf);
    buf[24..32].copy_from_slice(&csum.to_le_bytes());
}

fn probe_block_checksum(buf: &[u8]) -> u64 {
    let len = buf.len();
    let mut h = FNV_OFFSET;
    // Hash header fields (0..24) + sampled head/mid/tail regions.
    for &b in &buf[0..24] {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    for &off in &[32usize, (len / 2) & !7, len - 4096] {
        let end = (off + 4096).min(len);
        for &b in &buf[off..end] {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

#[derive(Debug, PartialEq, Eq)]
pub enum BlockVerify {
    Valid,
    Wrapped,
    Corrupted,
}

/// Verifies a read-back 1 MiB probe block and distinguishes wrap-around overwrites from black-hole corruption.
pub fn verify_probe_block(buf: &[u8], expected_nonce: u64, expected_file_id: u32, expected_block_idx: u32) -> BlockVerify {
    if buf.len() < 4096 || buf[0..8] != PROBE_MAGIC {
        return BlockVerify::Corrupted;
    }
    let nonce = u64::from_le_bytes(buf[8..16].try_into().unwrap());
    let file_id = u32::from_le_bytes(buf[16..20].try_into().unwrap());
    let block_idx = u32::from_le_bytes(buf[20..24].try_into().unwrap());
    let stored = u64::from_le_bytes(buf[24..32].try_into().unwrap());
    let computed = probe_block_checksum(buf);
    if stored != computed {
        return BlockVerify::Corrupted;
    }
    if nonce == expected_nonce && file_id == expected_file_id && block_idx == expected_block_idx {
        BlockVerify::Valid
    } else if nonce == expected_nonce {
        // Valid block from our same run, but belonging to a DIFFERENT file/block => classic wrap-around counterfeit drive!
        BlockVerify::Wrapped
    } else {
        BlockVerify::Corrupted
    }
}

pub fn run_fake_capacity_probe(
    dir: &Path,
    mib: usize,
    cancel: &AtomicBool,
    progress: &dyn Fn(String, f64, String),
) -> Result<DriveJobResult, String> {
    const BLOCK: usize = 1 << 20; // 1 MiB blocks
    let total_blocks = mib.max(16);
    let num_files: u32 = (total_blocks / 64).clamp(4, 32) as u32;
    let blocks_per_file = (total_blocks / num_files as usize).max(1);
    let actual_blocks = blocks_per_file * num_files as usize;
    let total_bytes = (actual_blocks * BLOCK) as u64;

    let nonce = nonce_u64();
    let probe_dir = dir.join(format!(".checktoli-probe-{}-{nonce:x}", std::process::id()));
    fs::create_dir(&probe_dir).map_err(|e| tr!("Cannot create temporary probe folder: {0}", e))?;
    let guard = TempDirGuard::new(probe_dir.clone());

    let mut buf = vec![0u8; BLOCK];
    let mut written_blocks = 0usize;
    let write_start = Instant::now();

    // Phase 1: Write all probe files and close every handle before reading back.
    for file_id in 0..num_files {
        let fpath = probe_dir.join(format!("p{file_id:03}.bin"));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&fpath)
            .map_err(|e| tr!("Probe write failed: {0}", e))?;
        set_nocache(&f);
        for block_idx in 0..blocks_per_file as u32 {
            if cancel.load(Relaxed) {
                drop(f);
                let _ = guard.remove_now();
                return Err(t("Stopped"));
            }
            stamp_probe_block(&mut buf, nonce, file_id, block_idx);
            f.write_all(&buf).map_err(|e| tr!("Probe write failed: {0}", e))?;
            written_blocks += 1;
            if written_blocks.is_multiple_of(8) || written_blocks == actual_blocks {
                let pct = (written_blocks as f64 / actual_blocks as f64) * 50.0;
                progress(
                    t("Writing tagged probe blocks…"),
                    pct,
                    format!("{written_blocks}/{actual_blocks} MB"),
                );
            }
        }
        f.sync_all().map_err(|e| tr!("Sync failed: {0}", e))?;
    }
    let write_mb_s = total_bytes as f64 / 1e6 / write_start.elapsed().as_secs_f64().max(1e-6);

    // Phase 2: Reopen every probe file from file 0..N with F_NOCACHE and verify every block.
    let mut verified_blocks = 0u64;
    let mut corrupted = 0u64;
    let mut wrapped = 0u64;
    let read_start = Instant::now();
    for file_id in 0..num_files {
        let fpath = probe_dir.join(format!("p{file_id:03}.bin"));
        let mut f = File::open(&fpath).map_err(|e| tr!("Probe read failed: {0}", e))?;
        set_nocache(&f);
        for block_idx in 0..blocks_per_file as u32 {
            if cancel.load(Relaxed) {
                drop(f);
                let _ = guard.remove_now();
                return Err(t("Stopped"));
            }
            f.read_exact(&mut buf).map_err(|e| tr!("Probe read failed: {0}", e))?;
            match verify_probe_block(&buf, nonce, file_id, block_idx) {
                BlockVerify::Valid => {}
                BlockVerify::Wrapped => wrapped += 1,
                BlockVerify::Corrupted => corrupted += 1,
            }
            verified_blocks += 1;
            if verified_blocks.is_multiple_of(8) || verified_blocks == actual_blocks as u64 {
                let pct = 50.0 + (verified_blocks as f64 / actual_blocks as f64) * 50.0;
                progress(
                    t("Verifying probe checksums…"),
                    pct,
                    format!("{verified_blocks}/{actual_blocks} MB"),
                );
            }
        }
    }
    let read_mb_s = total_bytes as f64 / 1e6 / read_start.elapsed().as_secs_f64().max(1e-6);
    let cleaned_up = guard.remove_now();

    let intact = corrupted == 0 && wrapped == 0;
    let (status, summary) = if wrapped > 0 {
        ("fail".into(), tr!("Possible fake capacity: {0} wrapped blocks and {1} corrupted blocks out of {2} MB tested.", wrapped, corrupted, actual_blocks))
    } else if corrupted > 0 {
        ("fail".into(), tr!("Data corruption detected: {0} corrupted blocks out of {1} MB tested.", corrupted, actual_blocks))
    } else {
        ("pass".into(), tr!("Verified {0} MB intact (0 corrupted). Fast probe only validates the tested size, not full capacity.", actual_blocks))
    };

    Ok(DriveJobResult {
        kind: "probe".into(),
        mount_point: dir.to_string_lossy().into_owned(),
        read_only: false,
        bytes_tested: total_bytes,
        write_mb_s: Some((write_mb_s * 10.0).round() / 10.0),
        read_mb_s: Some((read_mb_s * 10.0).round() / 10.0),
        initial_write_mb_s: None,
        tail_write_mb_s: None,
        sustained_drop: false,
        verified: intact,
        corrupted_blocks: corrupted,
        wrapped_blocks: wrapped,
        blocks_checked: verified_blocks,
        cleaned_up,
        summary,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("checktoli-acc-test-{tag}-{}-{:x}", std::process::id(), nonce_u64()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_sp_bluetooth_extracts_mice_and_headphones() {
        let bt = vec![json!({
            "device_connected": [
                {
                    "MX Master 3S": {
                        "device_address": "AA:BB:CC:DD:EE:FF",
                        "device_minorType": "Mouse",
                        "device_vendorID": "0x046D",
                        "device_productID": "0xB034",
                        "device_rssi": "-51",
                        "device_services": "0x400020 < HID BLE >"
                    }
                },
                {
                    "AirPods Pro": {
                        "device_address": "11:22:33:44:55:66",
                        "device_minorType": "Headphones",
                        "device_vendorID": "0x004C",
                        "device_productID": "0x201B",
                        "device_batteryLevelLeft": "95%",
                        "device_batteryLevelRight": "92%",
                        "device_batteryLevelCase": "40%",
                        "device_services": "0x100 < A2DP AVRCP HFP >"
                    }
                }
            ]
        })];
        let mut hid_dict = plist::Dictionary::new();
        hid_dict.insert("Product".into(), plist::Value::String("MX Master 3S".into()));
        hid_dict.insert("Transport".into(), plist::Value::String("BluetoothLowEnergy".into()));
        hid_dict.insert("BatteryPercent".into(), plist::Value::Integer(83u64.into()));
        hid_dict.insert("VendorID".into(), plist::Value::Integer(0x046Du64.into()));
        hid_dict.insert("ProductID".into(), plist::Value::Integer(0xB034u64.into()));
        let hid_plist = plist::Value::Array(vec![plist::Value::Dictionary(hid_dict)]);

        let out = merge_bt_and_hid(&bt, Some(&hid_plist));
        assert_eq!(out.len(), 2);
        let mouse = out.iter().find(|d| d.name == "MX Master 3S").unwrap();
        assert_eq!(mouse.kind, "mouse");
        assert_eq!(mouse.battery_percent, Some(83));
        assert_eq!(mouse.rssi, Some(-51));
        let pods = out.iter().find(|d| d.name == "AirPods Pro").unwrap();
        assert_eq!(pods.kind, "headphones");
        assert_eq!((pods.battery_left, pods.battery_right, pods.battery_case), (Some(95), Some(92), Some(40)));
    }

    #[test]
    fn usb_speed_and_controller_lookup() {
        assert_eq!(decode_usb_speed(2), ("USB 2.0 (480 Mbps)", 480));
        assert_eq!(decode_usb_speed(3), ("USB 3.0 / 3.2 Gen 1 (5 Gbps)", 5_000));
        assert_eq!(decode_usb_speed(4), ("USB 3.2 Gen 2 (10 Gbps)", 10_000));
        assert!(identify_controller(Some(0x0bda), Some(0x9210), None).contains("RTL9210"));
        assert!(identify_controller(Some(0x174c), Some(0x2464), None).contains("ASM2464PD"));
        assert!(identify_controller(Some(0x152d), Some(0x0583), None).contains("JMS583"));
        assert_eq!(identify_controller(Some(0x1234), Some(0x5678), Some("Vendor Enclosure")), "Vendor Enclosure");
    }

    #[test]
    fn mount_point_validation_rejects_system_paths() {
        assert!(!is_safe_external_mount("/"));
        assert!(!is_safe_external_mount("/tmp"));
        assert!(!is_safe_external_mount("/Users"));
        assert!(!is_safe_external_mount("/Volumes/"));
        assert!(!is_safe_external_mount("/Volumes/../tmp"));
    }

    #[test]
    fn bench_writes_reads_verifies_and_cleans_up_temp_file() {
        let dir = temp_test_dir("bench");
        let cancel = AtomicBool::new(false);
        let res = run_rw_speed_bench(&dir, 16, &cancel, &|_, _, _| {}).unwrap();
        assert!(res.verified);
        assert!(res.cleaned_up);
        assert!(res.write_mb_s.unwrap() > 0.0);
        assert!(res.read_mb_s.unwrap() > 0.0);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "temp file was not deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bench_cleans_up_temp_file_on_cancel() {
        let dir = temp_test_dir("cancel");
        let cancel = AtomicBool::new(true);
        let err = run_rw_speed_bench(&dir, 16, &cancel, &|_, _, _| {}).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "temp file leaked on cancel");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_bench_measures_existing_files_without_writing() {
        let dir = temp_test_dir("ro");
        let sample = dir.join("sample.bin");
        fs::write(&sample, vec![0x5Au8; 6 << 20]).unwrap();
        let cancel = AtomicBool::new(false);
        let res = run_readonly_speed_bench(&dir, 8, &cancel, &|_, _, _| {}).unwrap();
        assert!(res.read_only);
        assert!(res.write_mb_s.is_none());
        assert!(res.read_mb_s.unwrap() > 0.0);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_capacity_probe_passes_honest_storage_and_cleans_up() {
        let dir = temp_test_dir("probe");
        let cancel = AtomicBool::new(false);
        let res = run_fake_capacity_probe(&dir, 16, &cancel, &|_, _, _| {}).unwrap();
        assert!(res.verified);
        assert_eq!(res.corrupted_blocks, 0);
        assert_eq!(res.wrapped_blocks, 0);
        assert!(res.cleaned_up);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "probe temp dir was not deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_capacity_probe_detects_wraparound_and_zero_blackhole() {
        let nonce = 0xDEAD_BEEF_CAFE_BABEu64;
        let mut blk = vec![0u8; 1 << 20];
        stamp_probe_block(&mut blk, nonce, 1, 5);
        assert_eq!(verify_probe_block(&blk, nonce, 1, 5), BlockVerify::Valid);
        // Wrap-around: block from file 7 overwriting file 1's slot.
        assert_eq!(verify_probe_block(&blk, nonce, 7, 5), BlockVerify::Wrapped);
        // Black-hole: drive returns all zeros.
        let zeros = vec![0u8; 1 << 20];
        assert_eq!(verify_probe_block(&zeros, nonce, 1, 5), BlockVerify::Corrupted);
        // Bit flip in mid window.
        blk[512 * 1024 + 17] ^= 0x01;
        assert_eq!(verify_probe_block(&blk, nonce, 1, 5), BlockVerify::Corrupted);
    }
}
