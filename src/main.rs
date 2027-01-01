//! Headless CLI binary sharing 100% of Checktoli's Rust core (bundled as `Checktoli.app/Contents/MacOS/checktoli-cli`).
use checktoli::i18n::{self, t};
use checktoli::{cli, k, tr};

/// Legacy localized scan option keys retained for 10-language catalog compatibility.
const LEGACY_SCAN_OPTIONS: [(&str, &str); 9] = [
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

#[allow(dead_code)]
fn legacy_localized_help() -> String {
    let mut s = format!("Checktoli {}: {}\n\n", env!("CARGO_PKG_VERSION"), t("check a used or new Mac (read-only)"));
    s += &format!("{}: checktoli [OPTIONS]\n\n", t("Usage"));
    for (flag, what) in LEGACY_SCAN_OPTIONS {
        s += &format!("  {flag:<18}{}\n", t(what));
    }
    let codes: Vec<&str> = i18n::LANGUAGES.iter().map(|l| l.0).collect();
    s + &format!("\n{}\n", tr!("Languages: {0}", codes.join(", ")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = cli::run(&args);
    std::process::exit(code);
}
