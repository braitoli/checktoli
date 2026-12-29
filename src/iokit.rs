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
    fn IOServiceGetMatchingService(port: u32, matching: CFRef) -> IoObject;
    fn IORegistryCreateIterator(port: u32, plane: *const c_char, opts: u32, it: *mut IoObject) -> i32;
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

pub fn nvme_smart() -> Option<Smart> {
    const USER_CLIENT: [u8; 16] = [0xAA, 0x0F, 0xA6, 0xF9, 0xC2, 0xD6, 0x45, 0x7F, 0xB1, 0x0B, 0x59, 0xA1, 0x32, 0x53, 0x29, 0x2F];
    const INTERFACE: [u8; 16] = [0xCC, 0xD1, 0xDB, 0x19, 0xFD, 0x9A, 0x4D, 0xAF, 0xBF, 0x95, 0x12, 0x45, 0x4B, 0x23, 0x0A, 0xB6];
    const CFPLUGIN: [u8; 16] = [0xC2, 0x44, 0xE8, 0x58, 0x10, 0x9C, 0x11, 0xD4, 0x91, 0xD4, 0x00, 0x50, 0xE4, 0xC6, 0x42, 0x6F];
    unsafe {
        let mut it = 0;
        if IORegistryCreateIterator(0, c"IOService".as_ptr(), 1, &mut it) != 0 {
            return None;
        }
        let key = cfstr("NVMe SMART Capable");
        let mut found = None;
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
            if capable && found.is_none() {
                let mut plug: *mut *mut PlugIn = null_mut();
                let mut score = 0;
                if IOCreatePlugInInterfaceForService(svc, uuid(USER_CLIENT), uuid(CFPLUGIN), &mut plug, &mut score) == 0
                    && !plug.is_null()
                {
                    let mut iface: *mut *mut NvmeIface = null_mut();
                    ((**plug).query)(plug as _, CFUUIDGetUUIDBytes(uuid(INTERFACE)), &mut iface as *mut _ as _);
                    if !iface.is_null() {
                        // đệm dư một trang để phòng driver ghi theo trang
                        let mut buf = vec![0u8; 16384];
                        if ((**iface).smart_read_data)(iface as _, buf.as_mut_ptr()) == 0 {
                            found = Some(parse_smart(buf[..512].try_into().unwrap()));
                        }
                        ((**iface).release)(iface as _);
                    }
                    // Chỉ `Release` thì plug-in chưa dừng, user client vẫn mở đến khi app thoát.
                    IODestroyPlugInInterface(plug);
                }
            }
            IOObjectRelease(svc);
        }
        CFRelease(key);
        IOObjectRelease(it);
        found
    }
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

    /// Đọc xong phải trả user client, nếu không smartctl và công cụ khác bị kIOReturnNoResources.
    #[test]
    fn smart_read_releases_user_client() {
        let read = (0..5).filter(|_| nvme_smart().is_some()).count();
        let out = std::process::Command::new("/usr/sbin/ioreg").args(["-c", "AppleNVMeSMARTUserClient", "-r", "-l", "-w0"]).output().unwrap();
        let mine = format!("pid {},", std::process::id());
        assert!(!String::from_utf8_lossy(&out.stdout).contains(&mine), "còn giữ user client (đọc được SMART: {read})");
    }
}
