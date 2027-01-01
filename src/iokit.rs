//! Đọc (chỉ đọc) NVMe SMART log và SMC qua IOKit, không cần quyền admin.
//! Giao diện NVMe SMART theo smartmontools/os_darwin (IONVMeSMARTUserClient).
use std::ffi::{c_char, c_void, CString};
use std::ptr::{null, null_mut};

type IoObject = u32;
type CFRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Uuid([u8; 16]);

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(a: CFRef, s: *const c_char, enc: u32) -> CFRef;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(s: CFRef, buf: *mut c_char, max: isize, enc: u32) -> u8;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(n: CFRef, typ: i32, out: *mut c_void) -> u8;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(d: CFRef) -> isize;
    fn CFDataGetBytePtr(d: CFRef) -> *const u8;
    fn CFGetTypeID(cf: CFRef) -> usize;
    fn CFRelease(r: CFRef);
    fn CFUUIDGetUUIDBytes(u: CFRef) -> Uuid;
    #[allow(clippy::too_many_arguments)]
    fn CFUUIDGetConstantUUIDWithBytes(
        a: CFRef, b0: u8, b1: u8, b2: u8, b3: u8, b4: u8, b5: u8, b6: u8, b7: u8,
        b8: u8, b9: u8, b10: u8, b11: u8, b12: u8, b13: u8, b14: u8, b15: u8,
    ) -> CFRef;
    static kCFBooleanTrue: CFRef;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFRef;
    fn IOBSDNameMatching(port: u32, opts: u32, bsd_name: *const c_char) -> CFRef;
    fn IOServiceGetMatchingService(port: u32, matching: CFRef) -> IoObject;
    fn IORegistryCreateIterator(port: u32, plane: *const c_char, opts: u32, it: *mut IoObject) -> i32;
    fn IORegistryEntryCreateIterator(entry: IoObject, plane: *const c_char, opts: u32, it: *mut IoObject) -> i32;
    fn IORegistryEntryGetParentEntry(entry: IoObject, plane: *const c_char, parent: *mut IoObject) -> i32;
    fn IOObjectConformsTo(o: IoObject, class_name: *const c_char) -> u32;
    fn IOIteratorNext(it: IoObject) -> IoObject;
    fn IOObjectRelease(o: IoObject) -> i32;
    fn IORegistryEntryCreateCFProperty(e: IoObject, key: CFRef, alloc: CFRef, opts: u32) -> CFRef;
    fn IOCreatePlugInInterfaceForService(
        s: IoObject, plugin_type: CFRef, iface_type: CFRef, out: *mut *mut *mut PlugIn, score: *mut i32,
    ) -> i32;
    fn IODestroyPlugInInterface(interface: *mut *mut PlugIn) -> i32;
    fn IOServiceOpen(s: IoObject, task: u32, kind: u32, conn: *mut u32) -> i32;
    fn IOServiceClose(conn: u32) -> i32;
    fn IOConnectCallStructMethod(
        conn: u32, selector: u32, input: *const c_void, in_size: usize, output: *mut c_void, out_size: *mut usize,
    ) -> i32;
    static mach_task_self_: u32;
}

#[repr(C)]
struct PlugIn {
    reserved: *mut c_void,
    query: unsafe extern "C" fn(*mut c_void, Uuid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "C" fn(*mut c_void) -> u32,
    release: unsafe extern "C" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct NvmeIface {
    reserved: *mut c_void,
    query: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "C" fn(*mut c_void) -> u32,
    version: u16,
    revision: u16,
    smart_read_data: unsafe extern "C" fn(*mut c_void, *mut u8) -> i32,
}

#[derive(Debug, Clone)]
pub struct Smart {
    pub critical_warning: u8,
    pub spare: u8,
    pub spare_threshold: u8,
    pub percent_used: u8,
    pub tb_read: f64,
    pub tb_written: f64,
    pub power_cycles: u128,
    pub power_on_hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    /// Nhiệt độ tổng hợp của ổ (°C); ổ không báo thì None
    pub temp_c: Option<u16>,
}

pub fn parse_smart(d: &[u8; 512]) -> Smart {
    let n = |o: usize| u128::from_le_bytes(d[o..o + 16].try_into().unwrap());
    // 1 data unit = 1000 sector 512 byte
    let tb = |o: usize| n(o) as f64 * 512_000.0 / 1e12;
    Smart {
        critical_warning: d[0],
        spare: d[3],
        spare_threshold: d[4],
        percent_used: d[5],
        tb_read: tb(32),
        tb_written: tb(48),
        power_cycles: n(112),
        power_on_hours: n(128),
        unsafe_shutdowns: n(144),
        media_errors: n(160),
        // Byte 1-2: Kelvin.
        temp_c: u16::from_le_bytes([d[1], d[2]]).checked_sub(273).filter(|t| (1..150).contains(t)),
    }
}

unsafe fn cfstr(s: &str) -> CFRef {
    let c = CString::new(s).unwrap();
    CFStringCreateWithCString(null(), c.as_ptr(), 0x0800_0100)
}

unsafe fn uuid(b: [u8; 16]) -> CFRef {
    CFUUIDGetConstantUUIDWithBytes(
        null(), b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15],
    )
}

unsafe fn cf_prop(entry: IoObject, name: &str) -> CFRef {
    let key = cfstr(name);
    let v = IORegistryEntryCreateCFProperty(entry, key, null(), 0);
    CFRelease(key);
    v
}

unsafe fn prop_string(entry: IoObject, name: &str) -> Option<String> {
    let v = cf_prop(entry, name);
    if v.is_null() {
        return None;
    }
    let out = if CFGetTypeID(v) == CFStringGetTypeID() {
        let mut buf = [0u8; 512];
        if CFStringGetCString(v, buf.as_mut_ptr() as *mut c_char, buf.len() as isize, 0x0800_0100) != 0 {
            std::ffi::CStr::from_ptr(buf.as_ptr() as *const c_char).to_str().ok().map(String::from)
        } else {
            None
        }
    } else {
        None
    };
    CFRelease(v);
    out
}

unsafe fn prop_i64(entry: IoObject, name: &str) -> Option<i64> {
    let v = cf_prop(entry, name);
    if v.is_null() {
        return None;
    }
    let mut n: i64 = 0;
    // kCFNumberSInt64Type = 4
    let ok = CFGetTypeID(v) == CFNumberGetTypeID() && CFNumberGetValue(v, 4, &mut n as *mut _ as *mut c_void) != 0;
    CFRelease(v);
    ok.then_some(n)
}

unsafe fn prop_bool(entry: IoObject, name: &str) -> bool {
    let v = cf_prop(entry, name);
    let yes = v == kCFBooleanTrue;
    if !v.is_null() {
        CFRelease(v);
    }
    yes
}

unsafe fn prop_u16_le(entry: IoObject, name: &str) -> Option<u16> {
    let v = cf_prop(entry, name);
    if v.is_null() {
        return None;
    }
    let out = if CFGetTypeID(v) == CFDataGetTypeID() && CFDataGetLength(v) >= 2 {
        let p = CFDataGetBytePtr(v);
        (!p.is_null()).then(|| u16::from_le_bytes([*p, *p.add(1)]))
    } else if CFGetTypeID(v) == CFNumberGetTypeID() {
        let mut n: i64 = 0;
        (CFNumberGetValue(v, 4, &mut n as *mut _ as *mut c_void) != 0 && (0..=0xFFFF).contains(&n)).then_some(n as u16)
    } else {
        None
    };
    CFRelease(v);
    out
}

unsafe fn read_smart_from_service(svc: IoObject) -> Option<Smart> {
    const USER_CLIENT: [u8; 16] = [0xAA, 0x0F, 0xA6, 0xF9, 0xC2, 0xD6, 0x45, 0x7F, 0xB1, 0x0B, 0x59, 0xA1, 0x32, 0x53, 0x29, 0x2F];
    const INTERFACE: [u8; 16] = [0xCC, 0xD1, 0xDB, 0x19, 0xFD, 0x9A, 0x4D, 0xAF, 0xBF, 0x95, 0x12, 0x45, 0x4B, 0x23, 0x0A, 0xB6];
    const CFPLUGIN: [u8; 16] = [0xC2, 0x44, 0xE8, 0x58, 0x10, 0x9C, 0x11, 0xD4, 0x91, 0xD4, 0x00, 0x50, 0xE4, 0xC6, 0x42, 0x6F];
    let mut found = None;
    let mut plug: *mut *mut PlugIn = null_mut();
    let mut score = 0;
    if IOCreatePlugInInterfaceForService(svc, uuid(USER_CLIENT), uuid(CFPLUGIN), &mut plug, &mut score) == 0 && !plug.is_null() {
        let mut iface: *mut *mut NvmeIface = null_mut();
        ((**plug).query)(plug as _, CFUUIDGetUUIDBytes(uuid(INTERFACE)), &mut iface as *mut _ as _);
        if !iface.is_null() {
            // Extra page padding in case the driver writes a full page.
            let mut buf = vec![0u8; 16384];
            if ((**iface).smart_read_data)(iface as _, buf.as_mut_ptr()) == 0 {
                found = Some(parse_smart(buf[..512].try_into().unwrap()));
            }
            ((**iface).release)(iface as _);
        }
        // Release alone leaves the user client open until process exit.
        IODestroyPlugInInterface(plug);
    }
    found
}

/// Finds the whole-disk BSD name (e.g. "disk0", "disk4") under an NVMe storage service.
unsafe fn whole_bsd_name_of(svc: IoObject) -> Option<String> {
    let mut it = 0;
    if IORegistryEntryCreateIterator(svc, c"IOService".as_ptr(), 1, &mut it) != 0 {
        return None;
    }
    let mut found = None;
    loop {
        let child = IOIteratorNext(it);
        if child == 0 {
            break;
        }
        if found.is_none() && prop_bool(child, "Whole") {
            if let Some(name) = prop_string(child, "BSD Name") {
                found = Some(name);
            }
        }
        IOObjectRelease(child);
    }
    IOObjectRelease(it);
    found
}

pub fn nvme_smart() -> Option<Smart> {
    nvme_smart_all().into_iter().next().map(|(_, s)| s)
}

/// Reads native NVMe SMART data for every NVMe SMART-capable service (internal + Thunderbolt/USB4 PCIe-tunneled enclosures).
/// Never uses USB-SAT kexts; standard USB bridges are not NVMe SMART capable on macOS and simply won't appear here.
pub fn nvme_smart_all() -> Vec<(String, Smart)> {
    let mut out = Vec::new();
    unsafe {
        let mut it = 0;
        if IORegistryCreateIterator(0, c"IOService".as_ptr(), 1, &mut it) != 0 {
            return out;
        }
        let key = cfstr("NVMe SMART Capable");
        loop {
            let svc = IOIteratorNext(it);
            if svc == 0 {
                break;
            }
            let v = IORegistryEntryCreateCFProperty(svc, key, null(), 0);
            let capable = v == kCFBooleanTrue;
            if !v.is_null() {
                CFRelease(v);
            }
            if capable {
                if let Some(smart) = read_smart_from_service(svc) {
                    let bsd = whole_bsd_name_of(svc).unwrap_or_default();
                    out.push((bsd, smart));
                }
            }
            IOObjectRelease(svc);
        }
        CFRelease(key);
        IOObjectRelease(it);
    }
    out
}

/// Bus/controller metadata resolved directly from the IORegistry parent chain of a BSD disk (e.g. "disk4").
#[derive(Debug, Clone, Default)]
pub struct DiskBusInfo {
    pub usb_speed_code: Option<i64>,
    pub usb_vendor_id: Option<u16>,
    pub usb_product_id: Option<u16>,
    pub usb_vendor_name: Option<String>,
    pub usb_product_name: Option<String>,
    pub pci_vendor_id: Option<u16>,
    pub pci_device_id: Option<u16>,
    pub pci_link_speed: Option<i64>,
    pub pci_link_width: Option<i64>,
    pub is_thunderbolt: bool,
    pub is_usb: bool,
    pub is_nvme: bool,
}

/// Walks up the IORegistry IOService parent chain from `BSD Name` to discover USB or PCIe/Thunderbolt link details.
pub fn disk_bus_info(bsd_name: &str) -> DiskBusInfo {
    let mut info = DiskBusInfo::default();
    let Ok(c_name) = CString::new(bsd_name) else { return info };
    unsafe {
        let matching = IOBSDNameMatching(0, 0, c_name.as_ptr());
        if matching.is_null() {
            return info;
        }
        let mut cur = IOServiceGetMatchingService(0, matching);
        let mut depth = 0;
        while cur != 0 && depth < 32 {
            if IOObjectConformsTo(cur, c"IOUSBHostDevice".as_ptr()) != 0 {
                info.is_usb = true;
                if info.usb_vendor_id.is_none() {
                    info.usb_vendor_id = prop_u16_le(cur, "idVendor");
                }
                if info.usb_product_id.is_none() {
                    info.usb_product_id = prop_u16_le(cur, "idProduct");
                }
                if info.usb_speed_code.is_none() {
                    info.usb_speed_code = prop_i64(cur, "UsbDeviceSpeed").or_else(|| prop_i64(cur, "Device Speed"));
                }
                if info.usb_vendor_name.is_none() {
                    info.usb_vendor_name = prop_string(cur, "USB Vendor Name").or_else(|| prop_string(cur, "kUSBVendorString"));
                }
                if info.usb_product_name.is_none() {
                    info.usb_product_name = prop_string(cur, "USB Product Name").or_else(|| prop_string(cur, "kUSBProductString"));
                }
            }
            if IOObjectConformsTo(cur, c"IONVMeController".as_ptr()) != 0 || prop_bool(cur, "NVMe SMART Capable") {
                info.is_nvme = true;
            }
            if IOObjectConformsTo(cur, c"IOPCIDevice".as_ptr()) != 0 && info.pci_vendor_id.is_none() {
                info.pci_vendor_id = prop_u16_le(cur, "vendor-id");
                info.pci_device_id = prop_u16_le(cur, "device-id");
                info.pci_link_speed = prop_i64(cur, "link-speed");
                info.pci_link_width = prop_i64(cur, "link-width");
                if prop_bool(cur, "Thunderbolt") || prop_string(cur, "IOName").is_some_and(|s| s.to_lowercase().contains("thunderbolt")) {
                    info.is_thunderbolt = true;
                }
            }
            if IOObjectConformsTo(cur, c"IOThunderboltPort".as_ptr()) != 0
                || IOObjectConformsTo(cur, c"IOThunderboltSwitch".as_ptr()) != 0
                || IOObjectConformsTo(cur, c"AppleThunderboltHAL".as_ptr()) != 0
                || IOObjectConformsTo(cur, c"IOThunderboltController".as_ptr()) != 0
            {
                info.is_thunderbolt = true;
            }
            let mut parent = 0;
            let kr = IORegistryEntryGetParentEntry(cur, c"IOService".as_ptr(), &mut parent);
            IOObjectRelease(cur);
            if kr != 0 {
                break;
            }
            cur = parent;
            depth += 1;
        }
    }
    info
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KeyInfo {
    size: u32,
    kind: u32,
    attr: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcData {
    key: u32,
    vers: [u8; 6],
    plimit: [u32; 4],
    info: KeyInfo,
    result: u8,
    status: u8,
    data8: u8,
    data32: u32,
    bytes: [u8; 32],
}

pub struct Smc(u32);

impl Smc {
    pub fn open() -> Option<Smc> {
        unsafe {
            let svc = IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSMC".as_ptr()));
            if svc == 0 {
                return None;
            }
            let mut conn = 0;
            let r = IOServiceOpen(svc, mach_task_self_, 0, &mut conn);
            IOObjectRelease(svc);
            (r == 0).then_some(Smc(conn))
        }
    }

    fn call(&self, input: &SmcData) -> Option<SmcData> {
        let mut out = SmcData::default();
        let mut size = size_of::<SmcData>();
        let r = unsafe {
            IOConnectCallStructMethod(self.0, 2, input as *const _ as _, size_of::<SmcData>(), &mut out as *mut _ as _, &mut size)
        };
        (r == 0 && out.result == 0).then_some(out)
    }

    fn read_key(&self, key: u32) -> Option<(u32, [u8; 32])> {
        let info = self.call(&SmcData { key, data8: 9, ..Default::default() })?.info;
        let out = self.call(&SmcData { key, info, data8: 5, ..Default::default() })?;
        Some((info.kind, out.bytes))
    }

    pub fn value(&self, key: &str) -> Option<f32> {
        let (kind, b) = self.read_key(u32::from_be_bytes(key.as_bytes().try_into().ok()?))?;
        match &kind.to_be_bytes() {
            b"flt " => Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            b"ui8 " => Some(b[0] as f32),
            b"ui32" => Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32),
            // Mac Intel dùng số dấu phẩy cố định, byte cao trước.
            b"fpe2" => Some(u16::from_be_bytes([b[0], b[1]]) as f32 / 4.0),
            b"sp78" => Some(i16::from_be_bytes([b[0], b[1]]) as f32 / 256.0),
            _ => None,
        }
    }

    /// Vòng quay quạt hiện tại (RPM). Rỗng trên máy không quạt.
    pub fn fans(&self) -> Vec<f32> {
        let n = self.value("FNum").unwrap_or(0.0) as u32;
        (0..n.min(4)).filter_map(|i| self.value(&format!("F{i}Ac"))).collect()
    }

    /// Các khóa cảm biến nhiệt CPU/GPU (Tp*, Te*, Tg*).
    pub fn temp_keys(&self) -> Vec<String> {
        let n = self.value("#KEY").unwrap_or(0.0) as u32;
        (0..n.min(6000))
            .filter_map(|i| {
                let k = self.call(&SmcData { data8: 8, data32: i, ..Default::default() })?.key;
                let s = String::from_utf8(k.to_be_bytes().to_vec()).ok()?;
                ["Tp", "Te", "Tg", "TC", "TG"].iter().any(|p| s.starts_with(p)).then_some(s)
            })
            .collect()
    }

    pub fn max_temp(&self, keys: &[String]) -> Option<f32> {
        keys.iter()
            .filter_map(|k| self.value(k))
            .filter(|t| (15.0..125.0).contains(t))
            .fold(None, |m, t| Some(m.map_or(t, |x: f32| x.max(t))))
    }
}

impl Drop for Smc {
    fn drop(&mut self) {
        unsafe { IOServiceClose(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_log_layout() {
        let mut d = [0u8; 512];
        d[3] = 100;
        d[5] = 7;
        d[48..56].copy_from_slice(&2_000_000u64.to_le_bytes());
        d[160] = 3;
        d[1..3].copy_from_slice(&301u16.to_le_bytes());
        let s = parse_smart(&d);
        assert_eq!((s.spare, s.percent_used, s.media_errors), (100, 7, 3));
        assert!((s.tb_written - 1.024).abs() < 1e-9);
        assert_eq!(s.temp_c, Some(28));
        assert_eq!(size_of::<SmcData>(), 80);
    }

    /// Reading SMART must release the user client, otherwise smartctl hits kIOReturnNoResources.
    #[test]
    fn smart_read_releases_user_client() {
        let read = (0..5).filter(|_| nvme_smart().is_some()).count();
        let all = nvme_smart_all();
        if read > 0 {
            assert!(!all.is_empty());
            assert!(all.iter().any(|(bsd, _)| bsd.starts_with("disk")), "expected BSD disk name in {all:?}");
        }
        let out = std::process::Command::new("/usr/sbin/ioreg").args(["-c", "AppleNVMeSMARTUserClient", "-r", "-l", "-w0"]).output().unwrap();
        let mine = format!("pid {},", std::process::id());
        assert!(!String::from_utf8_lossy(&out.stdout).contains(&mine), "still holding user client (read: {read})");
    }

    #[test]
    fn disk_bus_info_handles_nonexistent_safely() {
        let info = disk_bus_info("disk99999");
        assert!(!info.is_usb);
        assert!(!info.is_thunderbolt);
        assert!(info.usb_vendor_id.is_none());
    }
}
