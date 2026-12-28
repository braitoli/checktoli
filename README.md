# KiemTraMac

App native (SwiftUI) kiểm tra **Mac cũ** ngay tại chỗ người bán. Tự nhận dạng máy đang chạy (Apple Silicon mọi đời M và Mac Intel),
rồi kiểm khóa iCloud/MDM, pin, ổ lưu trữ, lỗi hệ thống, số liệu có bị reset, tải nặng, cổng, bàn phím/màn hình/loa/micro/camera;
xuất báo cáo PDF tiếng Việt kèm kết luận mua / thương lượng / không mua.
Chỉ đọc, chạy từ USB hoặc DMG, không cài đặt, không gửi gì lên mạng. Cần macOS 12 trở lên (bản universal: Apple Silicon và Intel).

## Tải về (làm trên máy của mình)

Repo riêng tư: phải đăng nhập GitHub bằng tài khoản được cấp quyền, nếu không link sẽ báo 404.
**Không đăng nhập GitHub trên máy người bán.**

Vào [bản v0.2.1](https://github.com/braitoli/kiem-tra-mac/releases/tag/v0.2.1) (bản thử, pre-release; mục "Latest" vẫn là v0.1.0), tải
`KiemTraMac-v0.2.1-macos-universal.dmg` (hoặc `.zip`) và file `.sha256` cùng tên, rồi kiểm tra:

```sh
cd ~/Downloads && shasum -a 256 -c KiemTraMac-v0.2.1-macos-universal.dmg.sha256
```

Phải thấy `OK`. Một file dùng cho mọi máy.

**App chưa được Apple công chứng (notarize)**, nên cần gỡ cờ "tải từ Internet" trước khi mang đi.

## Chạy lần đầu

**Cách nên dùng (báo cáo nằm cạnh app trên USB):**

1. Mở DMG, kéo `KiemTraMac.app` và `HUONG-DAN.html` vào thư mục `KiemTraMac` trên USB (zip: giải nén rồi chép cả thư mục).
2. `xattr -cr /Volumes/TÊN-USB/KiemTraMac` (USB định dạng exFAT có thể in vài dòng `Operation not permitted` cho file `._*`; bỏ qua được)
3. Trên máy người bán: nhấp đúp `KiemTraMac.app`, xem máy được nhận dạng, nhập serial trên hộp (không bắt buộc), bấm **Bắt đầu kiểm tra**.

**Chạy thẳng từ DMG:** chép file `.dmg` vào USB, chạy `xattr -c /Volumes/TÊN-USB/*.dmg`, ở máy người bán nhấp đúp DMG rồi nhấp đúp app.
DMG chỉ đọc nên không `xattr` được app bên trong (vì vậy phải gỡ cờ trên file `.dmg`); báo cáo ghi vào thư mục `BaoCao` nằm cạnh file `.dmg` trên USB,
không thấy USB thì ghi vào `Desktop/KiemTraMac` của máy người bán (chép về rồi xóa).

Nếu macOS vẫn chặn: **Cài đặt hệ thống > Quyền riêng tư & Bảo mật > Vẫn mở (Open Anyway)**, cần mật khẩu máy đó.

Toàn bộ quy trình (tải nặng, Apple Diagnostics, xóa máy, đọc kết quả): [HUONG-DAN.html](HUONG-DAN.html), có sẵn trong DMG và zip.
**Chạy app trước khi xóa máy**, vì xóa máy làm mất log lỗi. Báo cáo mẫu: [samples/bao-cao-mau.pdf](samples/bao-cao-mau.pdf) (dữ liệu giả lập), [bản HTML](samples/bao-cao-mau.html).

## Giới hạn của v0.2.1

- **Máy thật đã chạy: chỉ MacBook Pro 14" M4 Pro (Mac16,8), macOS 27.3.1** (bản arm64, và bản x86_64 qua Rosetta trên chính máy đó).
- **Chưa chạy trên máy thật:** MacBook Air, Mac mini, iMac, Mac Studio, mọi Mac Intel (có hoặc không có chip T2), macOS 12–26. Các đời này mới kiểm bằng dữ liệu giả lập trong test.
- Danh sách cổng là danh sách chung theo dòng máy: cổng máy không có thì chấm **Máy không có bộ phận này**.
- Chưa kiểm: bài tải 10 phút, kiểm tra nâng cao bằng mật khẩu admin, cắm thiết bị thật vào cổng, và các bài màn hình, loa, micro, camera, trackpad, Touch ID bằng tay người.
- Các cảnh báo "số liệu bị reset" chưa thử với xóa máy / DFU restore thật. Xem [docs/RESET-SO-LIEU.md](docs/RESET-SO-LIEU.md).
- App ký ad-hoc, chưa công chứng.

Chi tiết đã kiểm / chưa kiểm và khảo sát công cụ có sẵn: [docs/KHAO-SAT.md](docs/KHAO-SAT.md).

## Phát triển

```sh
cargo test
./scripts/build.sh      # -> dist/KiemTraMac-v<phiên bản>-macos-universal.zip, .dmg và .sha256 (cần Xcode và 2 target Rust)
cargo run --release --bin kiemtramac-cli -- --fixture intel --out /tmp/bc   # không cửa sổ; bỏ --fixture để đọc máy thật
swift scripts/icon.swift && iconutil -c icns assets/AppIcon.iconset -o assets/AppIcon.icns   # vẽ lại biểu tượng
```

`src/` là lõi Rust (luật kiểm), `app/` là giao diện SwiftUI, nối với nhau qua hàm C `kt_call`.
Biến môi trường chỉ để kiểm thử: `KT_FIXTURE=air|mini|studio|imac|t2|intel|hdd|unknown` (dữ liệu giả lập), `KT_APPEARANCE=light|dark`,
`KT_AUTOSTART=1`, `KT_SECTION`, `KT_TEST`, `KT_REDACT=1` (che serial), `KT_BACKGROUND=1`, `KT_AUTOSAVE=1`.

Thay đổi sau bản đầu đi qua pull request. Bản phát hành được build tại máy (chưa có runner macOS cho repo này).
