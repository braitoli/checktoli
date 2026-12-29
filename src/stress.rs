//! Tải CPU/GPU, kiểm tra RAM, đo tốc độ SSD. Mọi vòng lặp đều dừng được bằng cờ `cancel`.
use crate::i18n::t;
use crate::iokit::Smc;
use crate::{k, tr};
use crate::model::{item, Item, Status::*};
use crate::models::Caps;
use crate::sys;
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn g() -> String {
    format!("8. {}", t("Stress test"))
}

#[derive(Default)]
pub struct Job {
    pub cancel: AtomicBool,
    pub log: Mutex<String>,
}

impl Job {
    fn say(&self, s: String) {
        *self.log.lock().unwrap() = s;
    }
    fn stopped(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

/// Khối tính toán cố định: kết quả lần nào cũng phải giống nhau, khác là lỗi phần cứng.
fn kernel(seed: u64) -> u64 {
    let mut x = seed | 1;
    let mut f = 1.000001f64;
    for i in 0..400_000u64 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        f = (f * 1.0000003 + (x & 0xff) as f64 * 1e-12).sqrt() + 0.0000001 * (i & 7) as f64;
    }
    x ^ f.to_bits()
}

fn thermal_state() -> isize {
    objc2_foundation::NSProcessInfo::processInfo().thermalState().0
}

const GPU_SRC: &str = r#"
#include <metal_stdlib>
using namespace metal;
kernel void burn(device uint *out [[buffer(0)]], uint id [[thread_position_in_grid]]) {
    uint x = id * 2654435761u + 1u;
    float4 f = float4(1.0f, 1.1f, 1.2f, 1.3f);
    for (uint i = 0; i < 3000; i++) {
        x ^= x << 13; x ^= x >> 17; x ^= x << 5;
        f = sqrt(f * 1.0001f + float4(float(x & 255u)) * 1e-6f);
    }
    out[id] = x ^ as_type<uint>(f.x + f.y + f.z + f.w);
}"#;

const GPU_N: u64 = 1 << 19;

/// Chạy GPU đến khi `stop`; trả (số lượt, số lượt sai kết quả).
fn gpu_burn(stop: Arc<AtomicBool>, rounds: Arc<AtomicU64>) -> Result<(u64, u64), String> {
    let dev = metal::Device::system_default().ok_or_else(|| t("no Metal device"))?;
    let lib = dev.new_library_with_source(GPU_SRC, &metal::CompileOptions::new())?;
    let f = lib.get_function("burn", None)?;
    let pipe = dev.new_compute_pipeline_state_with_function(&f)?;
    let queue = dev.new_command_queue();
    let buf = dev.new_buffer(GPU_N * 4, metal::MTLResourceOptions::StorageModeShared);
    let mut reference: Option<Vec<u32>> = None;
    let (mut n, mut bad) = (0u64, 0u64);
    while !stop.load(Relaxed) {
        objc2::rc::autoreleasepool(|_| {
            let cmd = queue.new_command_buffer();
            let enc = cmd.new_compute_command_encoder();
            enc.set_compute_pipeline_state(&pipe);
            enc.set_buffer(0, Some(&buf), 0);
            // Nhóm đều nhau: GPU Intel đời cũ không nhận nhóm lẻ (dispatch_threads).
            let width = pipe.thread_execution_width().max(1);
            enc.dispatch_thread_groups(metal::MTLSize::new(GPU_N / width, 1, 1), metal::MTLSize::new(width, 1, 1));
            enc.end_encoding();
            cmd.commit();
            cmd.wait_until_completed();
            let out = unsafe { std::slice::from_raw_parts(buf.contents() as *const u32, GPU_N as usize) };
            let ok = cmd.status() == metal::MTLCommandBufferStatus::Completed;
            match &reference {
                Some(r) if ok && r.as_slice() == out => {}
                None if ok => reference = Some(out.to_vec()),
                _ => bad += 1,
            }
        });
        n += 1;
        rounds.store(n, Relaxed);
    }
    Ok((n, bad))
}

pub fn cpu_gpu(job: &Arc<Job>, minutes: f64, caps: &Caps) -> Vec<Item> {
    let fanless = !caps.fans && !caps.family.is_empty();
    let smc = Smc::open();
    let keys = smc.as_ref().map(|s| s.temp_keys()).unwrap_or_default();
    let fans = || smc.as_ref().map(|s| s.fans()).unwrap_or_default();
    let temp = || smc.as_ref().and_then(|s| s.max_temp(&keys));
    let fastest = || fans().into_iter().reduce(f32::max);
    let fan_idle = fastest();
    let temp_idle = temp();
    let cores = std::thread::available_parallelism().map_or(8, |n| n.get());

    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU64::new(0));
    let errors = Arc::new(AtomicU64::new(0));
    let gpu_rounds = Arc::new(AtomicU64::new(0));
    let want = kernel(42);
    let workers: Vec<_> = (0..cores)
        .map(|_| {
            let (stop, done, errors) = (stop.clone(), done.clone(), errors.clone());
            std::thread::spawn(move || {
                while !stop.load(Relaxed) {
                    if kernel(std::hint::black_box(42)) != want {
                        errors.fetch_add(1, Relaxed);
                    }
                    done.fetch_add(1, Relaxed);
                }
            })
        })
        .collect();
    let gpu = {
        let (stop, rounds) = (stop.clone(), gpu_rounds.clone());
        std::thread::spawn(move || gpu_burn(stop, rounds))
    };

    let total = Duration::from_secs_f64(minutes * 60.0);
    let step = Duration::from_secs_f64((minutes * 60.0 / 40.0).clamp(2.0, 10.0));
    let start = Instant::now();
    let (mut last, mut gpu_last, mut at) = (0u64, 0u64, Instant::now());
    let (mut cpu_rates, mut gpu_rates) = (Vec::new(), Vec::new());
    let (mut tmax, mut fmax, mut state_max) = (None::<f32>, None::<f32>, 0isize);
    while start.elapsed() < total && !job.stopped() {
        std::thread::sleep(Duration::from_millis(250));
        if at.elapsed() < step {
            continue;
        }
        let secs = at.elapsed().as_secs_f64();
        at = Instant::now();
        let (d, g) = (done.load(Relaxed), gpu_rounds.load(Relaxed));
        cpu_rates.push((d - last) as f64 / secs);
        gpu_rates.push((g - gpu_last) as f64 / secs);
        (last, gpu_last) = (d, g);
        let (t, f, st) = (temp(), fastest(), thermal_state());
        tmax = tmax.max_by_opt(t);
        fmax = fmax.max_by_opt(f);
        state_max = state_max.max(st);
        job.say(tr!(
            "CPU/GPU: {0}/{1} seconds · temperature {2} · fan {3} · macOS thermal state {4}/3",
            format!("{:.0}", start.elapsed().as_secs_f64()), format!("{:.0}", total.as_secs_f64()),
            t.map_or("?".into(), |t| format!("{t:.0}°C")), f.map_or_else(|| crate::i18n::t("none"), |f| tr!("{0} rpm", format!("{f:.0}"))), st,
        ));
    }
    stop.store(true, Relaxed);
    for w in workers {
        let _ = w.join();
    }
    let gpu = gpu.join().unwrap_or_else(|_| Err(t("GPU thread failed")));
    let ran = start.elapsed().as_secs_f64();
    if job.stopped() {
        return vec![item(g(), "cpu", t("CPU/GPU load"), NotChecked, t("stopped partway"), "")];
    }

    let mut v = Vec::new();
    let errs = errors.load(Relaxed);
    // Intel có turbo ngắn rồi mới về mức bền: bỏ phút đầu trước khi so.
    let warm = if caps.apple_silicon { 0 } else { (60.0 / step.as_secs_f64()) as usize };
    let after = |r: &[f64]| r[warm.min(r.len())..].to_vec();
    let (cpu_rates, gpu_rates) = (after(&cpu_rates), after(&gpu_rates));
    let drop = throttle_drop(&cpu_rates);
    let limit = if fanless { 0.45 } else if caps.apple_silicon { 0.15 } else { 0.25 };
    let note = tr!(
        "Ran {0} seconds on {1} threads. Hottest sensor: {2} → {3} (the chip may approach or exceed 100°C under load). Highest macOS thermal state {4}/3 (0 is normal).",
        format!("{ran:.0}"), cores,
        temp_idle.map_or("?".into(), |t| format!("{t:.0}°C")),
        tmax.map_or("?".into(), |t| format!("{t:.0}°C")), state_max,
    );
    let note = if fanless { format!("{note} {}", t("This Mac has no fan, so slowing down when hot is normal.")) } else { note };
    let short = ran < 300.0;
    v.push(if errs > 0 {
        item(g(), "cpu", t("CPU under load"), Fail, tr!("{0} wrong calculations", errs), note)
    } else if drop.is_some_and(|d| d > limit) || (!fanless && state_max >= 2) {
        item(g(), "cpu", t("CPU under load"), Warn, tr!("speed dropped {0}%", format!("{:.0}", drop.unwrap_or(0.0) * 100.0)), note)
    } else if short {
        item(g(), "cpu", t("CPU under load"), NotChecked, t("short run, no errors"), format!("{} {note}", t("Run at least 5 minutes to judge thermals.")))
    } else {
        item(g(), "cpu", t("CPU under load"), Pass, tr!("no errors, speed dropped {0}%", format!("{:.0}", drop.unwrap_or(0.0) * 100.0)), note)
    });
    v.push(match gpu {
        Ok((n, 0)) if n > 1 => {
            let d = throttle_drop(&gpu_rates).unwrap_or(0.0);
            let st = if d > limit { Warn } else if short { NotChecked } else { Pass };
            item(g(), "gpu", t("GPU under load"), st, tr!("{0} rounds, no errors, speed dropped {1}%", n, format!("{:.0}", d * 100.0)), t("Every round is compared with the first one."))
        }
        Ok((n, bad)) if bad > 0 => item(g(), "gpu", t("GPU under load"), Fail, tr!("{0}/{1} rounds wrong", bad, n), t("GPU fault.")),
        Ok(_) => item(g(), "gpu", t("GPU under load"), NotChecked, t("not enough rounds"), ""),
        Err(e) => item(g(), "gpu", t("GPU under load"), NotChecked, e, ""),
    });
    let fan_count = smc.as_ref().and_then(|s| s.value("FNum"));
    v.push(match (fanless, fan_count, fmax) {
        (true, _, _) => item(g(), "fan", t("Fan"), Na, t("this model has no fan"), ""),
        (false, Some(n), Some(f)) if n >= 1.0 => {
            let rest = fan_idle.map_or("?".into(), |f| format!("{f:.0}"));
            let val = tr!("at start {0} → peak {1} rpm", rest, format!("{f:.0}"));
            if f < 500.0 {
                // Apple Silicon để quạt đứng yên khi chưa nóng: chỉ lỗi khi đã chạy đủ lâu mà máy nóng thật.
                if !short && (tmax.is_some_and(|t| t >= 85.0) || state_max >= 2) {
                    item(g(), "fan", t("Fan"), Fail, val, t("The fan did not spin although the Mac got hot under load."))
                } else {
                    item(g(), "fan", t("Fan"), NotChecked, val, t("The fan did not need to spin because the Mac stayed cool. Run a longer test (10 minutes) and listen to the fan."))
                }
            } else {
                item(g(), "fan", t("Fan"), Pass, val, t("Listen to the fan: grinding, scraping or rattling should lower the price."))
            }
        }
        _ => item(g(), "fan", t("Fan"), NotChecked, t("could not read the fan sensor"), t("Listen with your ears while the load is running.")),
    });
    v
}

trait MaxOpt {
    fn max_by_opt(self, o: Option<f32>) -> Option<f32>;
}
impl MaxOpt for Option<f32> {
    fn max_by_opt(self, o: Option<f32>) -> Option<f32> {
        match (self, o) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

/// Mức giảm tốc: so trung bình 1/4 cuối với đỉnh (trung bình 3 mẫu liền nhau).
pub fn throttle_drop(rates: &[f64]) -> Option<f64> {
    if rates.len() < 8 {
        return None;
    }
    let avg = |s: &[f64]| s.iter().sum::<f64>() / s.len() as f64;
    let peak = rates.windows(3).map(avg).fold(0.0, f64::max);
    let tail = avg(&rates[rates.len() - rates.len() / 4..]);
    (peak > 0.0).then(|| (1.0 - tail / peak).max(0.0))
}

/// Byte RAM đang rảnh hoặc có thể thu hồi, theo `vm_stat`.
fn available_ram() -> Option<u64> {
    let out = sys::stdout("/usr/bin/vm_stat", &[], 10)?;
    let page: u64 = out.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let get = |k: &str| out.lines().find(|l| l.starts_with(k)).and_then(|l| l.split(':').nth(1)?.trim().trim_end_matches('.').parse::<u64>().ok()).unwrap_or(0);
    Some((get("Pages free") + get("Pages inactive") + get("Pages speculative") + get("Pages purgeable")) * page)
}

fn pattern(p: usize, i: u64) -> u64 {
    match p {
        0 => 0,
        1 => !0,
        2 => 0xAAAA_AAAA_AAAA_AAAA,
        3 => 0x5555_5555_5555_5555,
        4 => i,
        5 => !i,
        _ => (i ^ 0x9E37_79B9_7F4A_7C15).wrapping_mul(0xBF58_476D_1CE4_E5B9),
    }
}

/// Ghi rồi đọc lại 7 mẫu trên phần RAM xin được (chừa lại cho macOS).
pub fn memory(job: &Arc<Job>, cap_gb: f64) -> Vec<Item> {
    const GIB: u64 = 1 << 30;
    let total = sys::stdout("/usr/sbin/sysctl", &["-n", "hw.memsize"], 5).and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(8 * GIB);
    let avail = available_ram().unwrap_or(2 * GIB);
    let size = avail.saturating_sub(GIB).min(total.saturating_sub(5 * GIB)).min((cap_gb * GIB as f64) as u64).max(GIB / 4);
    let threads = 4;
    let words = (size / threads / 8) as usize;
    let errors = AtomicU64::new(0);
    let passes = AtomicU64::new(0);
    std::thread::scope(|s| {
        for t in 0..threads {
            let (errors, passes) = (&errors, &passes);
            s.spawn(move || {
                let mut buf: Vec<u64> = Vec::new();
                if buf.try_reserve_exact(words).is_err() {
                    return;
                }
                buf.resize(words, 0);
                for p in 0..7 {
                    if job.stopped() {
                        return;
                    }
                    if t == 0 {
                        job.say(tr!("RAM: pattern {0}/7 over {1} GB", p + 1, format!("{:.1}", size as f64 / GIB as f64)));
                    }
                    for (i, w) in buf.iter_mut().enumerate() {
                        *w = pattern(p, i as u64);
                    }
                    let buf = std::hint::black_box(&buf);
                    let bad = buf.iter().enumerate().filter(|(i, w)| **w != pattern(p, *i as u64)).count();
                    errors.fetch_add(bad as u64, Relaxed);
                    passes.fetch_add(1, Relaxed);
                }
            });
        }
    });
    let gb = size as f64 / GIB as f64;
    let bad = errors.load(Relaxed);
    let note = t("Only the memory macOS grants the app can be tested, not what the system is using. Also run Apple Diagnostics.");
    let it = if bad > 0 {
        item(g(), "memory", t("Memory test"), Fail, tr!("{0} bad memory cells in {1} GB", bad, format!("{gb:.1}")), &note)
    } else if job.stopped() || passes.load(Relaxed) < threads * 7 {
        item(g(), "memory", t("Memory test"), NotChecked, t("did not finish"), &note)
    } else {
        item(g(), "memory", t("Memory test"), Pass, tr!("{0} GB, 7 patterns, no errors", format!("{gb:.1}")), &note)
    };
    vec![it.crit()]
}

/// Ghi rồi đọc file tạm trên ổ trong. File bị xóa tên ngay khi mở nên
/// kể cả app bị tắt ngang cũng không để lại gì.
/// Mức tối thiểu hợp lý (MB/s) theo loại ổ. Ngưỡng kinh nghiệm, rộng tay để không báo sai.
fn speed_floor(caps: &Caps, nvme: bool, spinning: bool) -> Option<(f64, &'static str)> {
    if spinning {
        None
    } else if nvme && caps.apple_silicon {
        Some((1000.0, k!("SSDs in Apple Silicon Macs usually exceed 1500 MB/s.")))
    } else if nvme {
        Some((400.0, k!("NVMe SSDs in Intel Macs usually exceed 700 MB/s.")))
    } else {
        Some((200.0, k!("SATA SSDs usually reach about 400-500 MB/s.")))
    }
}

pub fn disk_speed(job: &Arc<Job>, mib: usize, caps: &Caps, nvme: bool, spinning: bool) -> Vec<Item> {
    let it = |st, val: String, note: String| vec![item(format!("5. {}", t("SSD")), "speed", t("Internal drive speed"), st, val, note)];
    match measure(job, mib) {
        Ok((w, r, true)) => {
            let val = tr!("write {0} MB/s, read {1} MB/s", format!("{w:.0}"), format!("{r:.0}"));
            let base = tr!("Measured with a {0} MB temporary file on the internal drive, since deleted.", mib);
            match speed_floor(caps, nvme, spinning) {
                Some((floor, usual)) => it(if w < floor || r < floor { Warn } else { Pass }, val, format!("{base} {}", t(usual))),
                None => it(Info, val, format!("{base} {}", t("This Mac has a spinning drive, so speed is not graded."))),
            }
        }
        Ok((.., false)) => it(Fail, t("data read back was wrong"), t("Drive or memory fault.")),
        Err(e) => it(NotChecked, e.to_string(), String::new()),
    }
}

fn measure(job: &Job, mib: usize) -> std::io::Result<(f64, f64, bool)> {
    let path = std::env::temp_dir().join(format!("checktoli-{}.tmp", std::process::id()));
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
    std::fs::remove_file(&path)?;
    unsafe { libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1) };
    const CHUNK: usize = 8 << 20;
    let data: Vec<u8> = (0..CHUNK as u64 / 8).flat_map(|i| pattern(6, i).to_le_bytes()).collect();
    let chunks = (mib << 20) / CHUNK;
    let stop = || std::io::Error::other(t("stopped"));
    job.say(t("SSD: writing a temporary file"));
    let t = Instant::now();
    for _ in 0..chunks {
        if job.stopped() {
            return Err(stop());
        }
        f.write_all(&data)?;
    }
    f.sync_all()?;
    let w = (chunks * CHUNK) as f64 / 1e6 / t.elapsed().as_secs_f64();
    f.rewind()?;
    job.say(crate::i18n::t("SSD: reading it back"));
    let mut buf = vec![0u8; CHUNK];
    let mut same = true;
    let mut spent = Duration::ZERO;
    for _ in 0..chunks {
        if job.stopped() {
            return Err(stop());
        }
        let t = Instant::now();
        f.read_exact(&mut buf)?;
        spent += t.elapsed();
        same &= buf == data;
    }
    Ok((w, (chunks * CHUNK) as f64 / 1e6 / spent.as_secs_f64(), same))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle() {
        assert_eq!(throttle_drop(&[1.0; 3]), None);
        assert!(throttle_drop(&[10.0; 12]).unwrap() < 1e-9);
        let mut r = vec![10.0; 8];
        r.extend([5.0; 8]);
        assert!((throttle_drop(&r).unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(kernel(42), kernel(42));
    }

    #[test]
    fn temp_file_is_removed() {
        let job = Arc::new(Job::default());
        let (w, r, same) = measure(&job, 16).unwrap();
        assert!(w > 0.0 && r > 0.0 && same);
        assert!(!std::env::temp_dir().join(format!("checktoli-{}.tmp", std::process::id())).exists());
    }
}
