//! Lõi Rust của Checktoli. Giao diện SwiftUI gọi qua hai hàm C: `kt_call` và `kt_free`.
pub mod accessories;
pub mod admin;
pub mod cli;
pub mod collect;
pub mod core;
pub mod fixtures;
pub mod i18n;
pub mod iokit;
pub mod l10n;
pub mod model;
pub mod models;
pub mod ready;
pub mod report_dir;
pub mod reset;
pub mod session;
pub mod setup;
pub mod shellpath;
pub mod stress;
pub mod sys;
pub mod tools;

use std::ffi::{c_char, CStr, CString};
use std::sync::{Arc, OnceLock};

static APP: OnceLock<Arc<core::App>> = OnceLock::new();

/// # Safety
/// `path` và `body` phải là chuỗi C hợp lệ. Kết quả phải trả lại cho `kt_free`.
#[no_mangle]
pub unsafe extern "C" fn kt_call(path: *const c_char, body: *const c_char) -> *mut c_char {
    let text = |p: *const c_char| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    let (path, body) = (text(path), text(body));
    let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    // Dữ liệu giả lập không được ghi lẫn vào báo cáo thật.
    let fixture = body["fixture"].as_str().is_some_and(|f| !f.is_empty());
    let app = APP.get_or_init(|| {
        core::App::new(if fixture { std::env::temp_dir().join("checktoli-simulated") } else { report_dir::report_dir() })
    });
    CString::new(app.handle(&path, body).to_string()).unwrap_or_default().into_raw()
}

/// # Safety
/// Chỉ truyền con trỏ do `kt_call` trả về, đúng một lần.
#[no_mangle]
pub unsafe extern "C" fn kt_free(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) });
    }
}
