# KiemTraMac

App native (SwiftUI) kiểm tra **Mac cũ** ngay tại chỗ người bán. Tự nhận dạng máy đang chạy (Apple Silicon mọi đời M và Mac Intel),
rồi kiểm khóa iCloud/MDM, pin, ổ lưu trữ, lỗi hệ thống, số liệu có bị reset, tải nặng, cổng, bàn phím/màn hình/loa/micro/camera;
xuất báo cáo PDF tiếng Việt kèm kết luận mua / thương lượng / không mua.
Phần kiểm tra chỉ đọc, chạy từ USB hoặc DMG, không cài đặt, không gửi gì lên mạng. Cần macOS 12 trở lên (bản universal: Apple Silicon và Intel).

Có thêm chế độ **Nghiệm thu máy mới mua** (ô chọn ở màn hình đầu: giờ chạy, dữ liệu đã ghi, chu kỳ pin cao thì cảnh báo; kết luận
NHẬN MÁY / HỎI LẠI NƠI BÁN / KHÔNG NHẬN MÁY), giải mã thị trường bán từ Model Number (VN/A, SA/A, LL/A, CH/A, J/A...) và nút mở checkcoverage.apple.com.

## Cài đặt gói công cụ

Nút **Cài đặt gói công cụ** ở màn hình đầu (hoặc mục **Gói công cụ** ở thanh bên). Đây là phần duy nhất cần mạng và ghi lên máy,
chỉ dùng cho **máy của mình**, không dùng trên máy người bán. Gói **Marketing + AI Agent** (23 công cụ, gồm Homebrew, Node.js, FFmpeg, uv, Docker + Colima, HyperFrames):

- Mỗi công cụ được kiểm trước: app đúng chữ ký nhà phát hành và còn nguyên vẹn, lệnh `--version` chạy được. Đang lành thì bỏ qua, không cài lại.
- **Cài toàn bộ gói** tải các app thẳng từ nhà phát hành (không cần Apple ID), kiểm chữ ký và Gatekeeper rồi mới chép vào `/Applications`.
- **Homebrew** cài bằng bộ cài chính thức; macOS hiện hộp thoại hỏi mật khẩu quản trị (mật khẩu đi thẳng tới `sudo`, app không lưu). Dòng `brew shellenv` được thêm vào `~/.zprofile`.
  Homebrew không còn hỗ trợ cài mới trên **Mac Intel**: máy Intel chưa có sẵn brew thì Node.js, FFmpeg, Docker, HyperFrames không cài được (uv vẫn cài được).
- Chọn một mục cần thứ khác (vd HyperFrames cần Node.js, Homebrew) thì app tự cài thứ cần trước.
- **Docker + Colima**: chạy `colima start` trước khi dùng `docker`.
- **PDFgear** chỉ có trên App Store: đăng nhập Apple ID rồi bấm **Mở App Store**. macOS thường không cho app đọc trạng thái đăng nhập (cần Full Disk Access), khi đó app chỉ nhắc.
- **Shear** (mã nguồn mở, thay Command X; cần macOS 14): mở một lần rồi cấp quyền Accessibility và Input Monitoring.
- Nhật ký: `~/Library/Logs/KiemTraMac/install.log`.

Thêm gói mới: tạo `packs/<tên>.json` cùng cấu trúc với [packs/marketing-ai.json](packs/marketing-ai.json) (ví dụ `tester.json`, `dev.json`); app tự nhận, `cargo test` kiểm file hợp lệ.
App tải về bắt buộc ghi `team` (TeamIdentifier chữ ký Apple). Kiểu cài: `cask` (danh mục Homebrew), `url` (DMG/ZIP), `sparkle` (appcast của hãng), `homebrew`, `brew` (formula), `npm`, `script` (bộ cài dòng lệnh chính thức), `appstore`.

## Tải về (làm trên máy của mình)

Repo riêng tư: phải đăng nhập GitHub bằng tài khoản được cấp quyền, nếu không link sẽ báo 404.
**Không đăng nhập GitHub trên máy người bán.**

Vào [bản v0.2.2](https://github.com/braitoli/kiem-tra-mac/releases/tag/v0.2.2) (bản chính thức, mục "Latest"), tải
`KiemTraMac-v0.2.2-macos-universal.dmg` (hoặc `.zip`) và file `.sha256` cùng tên, rồi kiểm tra:

```sh
cd ~/Downloads && shasum -a 256 -c KiemTraMac-v0.2.2-macos-universal.dmg.sha256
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

## Giới hạn của v0.3.0

- **Máy thật đã chạy:** MacBook Pro 14" M4 Pro (Mac16,8), macOS 27.3.1 (bản v0.2.x); Mac mini M4 (Mac16,10), macOS 26.6.2 (bản v0.3.0: quét máy, bài tải 10 phút, cài gói công cụ).
- **Chưa chạy trên máy thật:** MacBook Air, MacBook Neo, iMac, Mac Studio, Mac Pro, mọi Mac Intel (có hoặc không có chip T2), macOS 12–25. Các đời này mới kiểm bằng dữ liệu giả lập trong test.
- Trình cài gói mới chạy thật trên Apple Silicon, máy đã có Command Line Tools; chưa thử trên máy vừa cài mới hoàn toàn hay Mac Intel.
- Danh sách cổng là danh sách chung theo dòng máy: cổng máy không có thì chấm **Máy không có bộ phận này**.
- Chưa kiểm: kiểm tra nâng cao bằng mật khẩu admin, cắm thiết bị thật vào cổng, và các bài màn hình, loa, micro, camera, trackpad, Touch ID bằng tay người.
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

Thay đổi sau bản đầu đi qua pull request. CI (runner macOS) chạy test, clippy, `scripts/build.sh` và lưu bản đóng gói thành artifact `KiemTraMac`.
Biến môi trường kiểm thử màn gói công cụ: `KT_SCREEN=tools`, `KT_AUTOINSTALL=1`; `KT_SNAPSHOT=/đường/dẫn.png` (app tự chụp cửa sổ, `KT_HEIGHT` đổi chiều cao).
