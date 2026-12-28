//! Bản dòng lệnh để kiểm thử lõi, không nằm trong app:
//! `kiemtramac-cli [--fixture TÊN] [--serial S] [--made MM/YYYY] [--out DIR] [--load PHÚT]`
use kiemtramac::{collect::Expect, fixtures, model, report_dir, session::Session, stress};
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let expect = Expect { serial: opt("--serial").unwrap_or_default(), made: opt("--made").unwrap_or_default(), ..Default::default() };
    let dir = opt("--out").map(PathBuf::from).unwrap_or_else(report_dir::report_dir);
    let mut s = match opt("--fixture").and_then(|f| fixtures::raw(&f)) {
        Some(raw) => Session::from_raw(raw, expect, &dir),
        None => Session::new(expect, &dir, false, &|_| {}),
    };
    if let Some(min) = opt("--load").and_then(|m| m.parse::<f64>().ok()) {
        let job = Arc::new(stress::Job::default());
        let nvme = s.items.iter().any(|i| i.id == "critical_warning");
        for i in stress::disk_speed(&job, 1024, &s.caps, nvme, false)
            .into_iter()
            .chain(stress::memory(&job, opt("--ram-gb").and_then(|g| g.parse().ok()).unwrap_or(64.0)))
            .chain(stress::cpu_gpu(&job, min, &s.caps))
        {
            s.put(i);
        }
    }
    println!("{}", s.machine);
    for i in &s.items {
        println!("{:<14} {:<16} {} | {}", i.status.label(), i.id, i.title, i.value);
    }
    let (v, _) = model::verdict(&s.items);
    match s.save(&dir) {
        Ok(p) => println!("\nKết luận: {}\nBáo cáo: {}", v.label(), p.display()),
        Err(e) => eprintln!("Không ghi được báo cáo: {e}"),
    }
}
