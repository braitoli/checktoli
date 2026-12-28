# KiemTraMac

App kiểm tra **Mac mini M4 / MacBook Air M3 cũ** ngay tại chỗ người bán: nhận dạng, khóa iCloud/MDM, pin, SSD, lỗi hệ thống,
tải nặng, thử cổng và bàn phím/màn hình/loa/micro/camera; xuất báo cáo tiếng Việt kèm kết luận mua / thương lượng / không mua.
Chỉ đọc, chạy từ USB, không cài đặt, không gửi gì lên mạng. Cần Mac Apple Silicon, macOS 13 trở lên.

## Tải về (làm trên máy của mình)

Repo riêng tư: phải đăng nhập GitHub bằng tài khoản được cấp quyền, nếu không link sẽ báo 404.
**Không đăng nhập GitHub trên máy người bán.**

Vào [bản v0.1.1](https://github.com/braitoli/kiem-tra-mac/releases/tag/v0.1.1) (bản thử, pre-release; mục "Latest" vẫn là v0.1.0), tải
`KiemTraMac-v0.1.1-macos-arm64.dmg` (hoặc `.zip`) và file `.sha256` cùng tên, rồi kiểm tra:

```sh
cd ~/Downloads && shasum -a 256 -c KiemTraMac-v0.1.1-macos-arm64.dmg.sha256
```

Phải thấy `OK`. Một file dùng cho cả MacBook Air M3 và Mac mini M4 (Apple Silicon).

**App chưa được Apple công chứng (notarize)**, nên cần gỡ cờ "tải từ Internet" trước khi mang đi.

## Chạy lần đầu

**Cách nên dùng (báo cáo nằm cạnh app trên USB):**

1. Mở DMG, kéo `KiemTraMac.app` và `HUONG-DAN.html` vào thư mục `KiemTraMac` trên USB (zip: giải nén rồi chép cả thư mục).
2. `xattr -cr /Volumes/TÊN-USB/KiemTraMac`
3. Trên máy người bán: nhấp đúp `KiemTraMac.app`, chọn loại máy, nhập serial trên hộp, bấm **Bắt đầu quét**.

**Chạy thẳng từ DMG:** chép file `.dmg` vào USB, chạy `xattr -c /Volumes/TÊN-USB/*.dmg`, ở máy người bán nhấp đúp DMG rồi nhấp đúp app.
DMG chỉ đọc nên không `xattr` được app bên trong (vì vậy phải gỡ cờ trên file `.dmg`); báo cáo ghi vào `KiemTraMac/BaoCao` trên USB chứa DMG,
không thấy USB thì ghi vào `Desktop/KiemTraMac` của máy người bán (chép về rồi xóa).

Nếu macOS vẫn chặn: **Cài đặt hệ thống > Quyền riêng tư & Bảo mật > Vẫn mở (Open Anyway)**, cần mật khẩu máy đó.

Toàn bộ quy trình (tải nặng, Apple Diagnostics, xóa máy, đọc kết quả): [HUONG-DAN.html](HUONG-DAN.html), có sẵn trong DMG và zip.
**Chạy app trước khi xóa máy**, vì xóa máy làm mất log lỗi. Báo cáo mẫu: [samples/bao-cao-mau.html](samples/bao-cao-mau.html).

## Giới hạn của v0.1.1

- Chưa chạy trên Mac mini M4 hay MacBook Air M3 thật, chưa chạy trên macOS 13–26. Mới chạy trên MacBook Pro M4 Pro, macOS 27.3.1.
- Chưa kiểm: bài tải 10 phút, kiểm tra nâng cao bằng mật khẩu admin, cắm thiết bị thật vào cổng, và các bài màn hình, loa, micro, camera, trackpad, Touch ID.
- Các cảnh báo "số liệu bị reset" mới kiểm bằng dữ liệu giả và một máy thật; chưa thử xóa máy / DFU restore. Xem [docs/RESET-SO-LIEU.md](docs/RESET-SO-LIEU.md).
- App ký ad-hoc, chưa công chứng.

Chi tiết đã kiểm / chưa kiểm và khảo sát công cụ có sẵn: [docs/KHAO-SAT.md](docs/KHAO-SAT.md).

## Phát triển

```sh
cargo test
./scripts/build.sh   # -> dist/KiemTraMac-v<phiên bản>-macos-arm64.zip, .dmg và .sha256
cargo run --release -- --cli air --serial SERIAL --out /tmp/bc --load 1   # không cửa sổ, để thử
```

Thay đổi sau bản đầu đi qua pull request. Bản phát hành được build tại máy (chưa có runner macOS cho repo này).
