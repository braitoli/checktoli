//! Command-line front end to the same core; it is not bundled in the app.
use checktoli::i18n::{self, t};
use checktoli::{collect::Expect, fixtures, k, model, report_dir, session::Session, stress, tr};
use std::path::PathBuf;
use std::sync::Arc;

const OPTIONS: [(&str, &str); 9] = [
    ("--lang CODE", k!("Output language")),
    ("--serial SERIAL", k!("Serial printed on the box, to compare")),
    ("--made MM/YYYY", k!("Manufacture month, to compare")),
    ("--new", k!("Acceptance check of a newly bought Mac")),
    ("--out DIR", k!("Folder for the reports")),
    ("--load MINUTES", k!("Also run the stress test for this long")),
    ("--ram-gb GB", k!("Most memory the stress test may use")),
    ("--fixture NAME", k!("Use simulated data (for testing)")),
    ("--help", k!("Show this help")),
];

fn help() -> String {
    let mut s = format!("Checktoli {}: {}\n\n", env!("CARGO_PKG_VERSION"), t("check a used or new Mac (read-only)"));
    s += &format!("{}: checktoli [OPTIONS]\n\n", t("Usage"));
    for (flag, what) in OPTIONS {
        s += &format!("  {flag:<18}{}\n", t(what));
    }
    let codes: Vec<&str> = i18n::LANGUAGES.iter().map(|l| l.0).collect();
    s + &format!("\n{}\n", tr!("Languages: {0}", codes.join(", ")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let flag = |k: &str| args.iter().any(|a| a == k);
    if let Some(code) = opt("--lang").or_else(|| std::env::var("CHECKTOLI_LANG").ok()) {
        if !i18n::set_lang(&code) {
            eprintln!("{}", i18n::render(&tr!("Unknown language: {0}", code), "en"));
        }
    }
    let say = |s: &str| println!("{}", i18n::render(s, i18n::lang()));
    if flag("--help") || flag("-h") {
        return say(&help());
    }
    let expect = Expect {
        serial: opt("--serial").unwrap_or_default(),
        made: opt("--made").unwrap_or_default(),
        new_mac: if flag("--new") { "1".into() } else { String::new() },
        ..Default::default()
    };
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
    say(&s.machine);
    for i in &s.items {
        say(&format!("[{}] {}: {}", i.status.label(), i.title, i.value));
    }
    let (v, _) = model::verdict(&s.items);
    match s.save(&dir) {
        Ok(p) => {
            let new_mac = s.expect.new_mac == "1";
            say(&format!("\n{}", tr!("Result: {0}", v.label_for(new_mac))));
            if let Some(advice) = checktoli::session::advisory(&s.items, new_mac) {
                say(&advice);
            }
            say(&tr!("Report: {0}", p.display()));
        }
        Err(e) => eprintln!("{}", i18n::render(&tr!("Could not write the report: {0}", e), i18n::lang())),
    }
}
