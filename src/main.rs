mod collect;
mod gui;
mod iokit;
mod model;
mod reset;
mod session;
mod stress;
mod sys;

use std::path::PathBuf;
use std::sync::Arc;

/// USB đang chứa file DMG của app (app chạy từ DMG thì chỉ đọc, phải ghi ra USB).
fn holds_dmg(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("kiemtramac") && n.ends_with(".dmg")
    })
}

/// Thư mục báo cáo: cạnh file .app trên USB. Nếu macOS chạy app từ bản sao tạm
/// (App Translocation) hoặc chỗ đó không ghi được thì tìm lại USB, cuối cùng là Desktop.
fn report_dir() -> PathBuf {
    let writable = |d: &PathBuf| {
        let probe = d.join(".kiemtramac-ghi-thu");
        let ok = std::fs::write(&probe, b"x").is_ok();
        let _ = std::fs::remove_file(probe);
        ok
    };
    let beside = std::env::current_exe().ok().and_then(|p| {
        let app = p.ancestors().find(|a| a.extension().is_some_and(|e| e == "app"))?;
        app.parent().map(PathBuf::from)
    });
    let mounted: Vec<PathBuf> = std::fs::read_dir("/Volumes").into_iter().flatten().flatten().map(|v| v.path()).collect();
    let with_app = mounted.iter().flat_map(|v| [v.join("KiemTraMac"), v.clone()]).filter(|d| d.join("KiemTraMac.app").is_dir());
    let with_dmg = mounted.iter().flat_map(|v| [v.join("KiemTraMac"), v.clone()]).filter(|d| holds_dmg(d));
    beside
        .into_iter()
        .filter(|d| !d.to_string_lossy().contains("/AppTranslocation/"))
        .chain(with_app)
        .chain(with_dmg)
        .find(writable)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Desktop/KiemTraMac"))
        .join("BaoCao")
}

/// Chạy không cửa sổ (để kiểm thử): `--cli mini|air [--serial S] [--made MM/YYYY] [--out DIR] [--load PHÚT]`
fn cli(args: &[String]) {
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let expect = collect::Expect { kind: opt("--cli").unwrap_or_else(|| "mini".into()), serial: opt("--serial").unwrap_or_default(), made: opt("--made").unwrap_or_default() };
    let dir = opt("--out").map(PathBuf::from).unwrap_or_else(report_dir);
    let mut s = session::Session::new(expect, &dir);
    if let Some(min) = opt("--load").and_then(|m| m.parse::<f64>().ok()) {
        let job = Arc::new(stress::Job::default());
        let fanless = s.expect.kind == "air";
        for i in stress::disk_speed(&job, 1024)
            .into_iter()
            .chain(stress::memory(&job, opt("--ram-gb").and_then(|g| g.parse().ok()).unwrap_or(64.0)))
            .chain(stress::cpu_gpu(&job, min, fanless))
        {
            s.put(i);
        }
    }
    for i in &s.items {
        println!("{:<14} {:<16} {} | {}", i.status.label(), i.id, i.title, i.value);
    }
    let (v, _) = model::verdict(&s.items);
    match s.save(&dir) {
        Ok(p) => println!("\nKết luận: {}\nBáo cáo: {}", v.label(), p.display()),
        Err(e) => eprintln!("Không ghi được báo cáo: {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--cli") {
        cli(&args);
    } else {
        gui::run(report_dir());
    }
}
