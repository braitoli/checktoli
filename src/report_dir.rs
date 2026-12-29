//! Chỗ ghi báo cáo.
use std::path::PathBuf;

/// USB đang chứa file DMG của app (app chạy từ DMG thì chỉ đọc, phải ghi ra USB).
fn holds_dmg(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("checktoli") && n.ends_with(".dmg")
    })
}

/// Thư mục báo cáo: cạnh file .app trên USB. Nếu macOS chạy app từ bản sao tạm
/// (App Translocation) hoặc chỗ đó không ghi được thì tìm lại USB, cuối cùng là Desktop.
pub fn report_dir() -> PathBuf {
    let writable = |d: &PathBuf| {
        let probe = d.join(".checktoli-write-test");
        let ok = std::fs::write(&probe, b"x").is_ok();
        let _ = std::fs::remove_file(probe);
        ok
    };
    let beside = std::env::current_exe().ok().and_then(|p| {
        let app = p.ancestors().find(|a| a.extension().is_some_and(|e| e == "app"))?;
        app.parent().map(PathBuf::from)
    });
    let mounted: Vec<PathBuf> = std::fs::read_dir("/Volumes").into_iter().flatten().flatten().map(|v| v.path()).collect();
    let with_app = mounted.iter().flat_map(|v| [v.join("Checktoli"), v.clone()]).filter(|d| d.join("Checktoli.app").is_dir());
    let with_dmg = mounted.iter().flat_map(|v| [v.join("Checktoli"), v.clone()]).filter(|d| holds_dmg(d));
    let base = beside
        .into_iter()
        .filter(|d| !d.to_string_lossy().contains("/AppTranslocation/"))
        .chain(with_app)
        .chain(with_dmg)
        .find(writable)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Desktop/Checktoli"));
    reports_in(base)
}

/// "Reports"; a "BaoCao" folder left by v0.3 and older keeps being used so earlier reports stay visible.
fn reports_in(base: PathBuf) -> PathBuf {
    let (new, old) = (base.join("Reports"), base.join("BaoCao"));
    if !new.is_dir() && old.is_dir() { old } else { new }
}

