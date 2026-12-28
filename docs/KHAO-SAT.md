# KiemTraMac

Kiểm tra Mac mini M4 / MacBook Air M3 cũ tại chỗ người bán. App Rust, cửa sổ WKWebView, chỉ đọc, chạy từ USB.
Hướng dẫn dùng: [HUONG-DAN.html](../HUONG-DAN.html). Báo cáo mẫu: [samples/bao-cao-mau.html](../samples/bao-cao-mau.html).

```sh
./scripts/build.sh                       # -> dist/KiemTraMac.zip (arm64, macOS 13+, ký ad-hoc)
cargo test
cargo run --release -- --cli air --serial SERIAL --out /tmp/bc --load 1   # không cửa sổ, để thử
```

## Khảo sát công cụ có sẵn (28/12/2026)

| Công cụ | Giấy phép | Cập nhật | Làm được | Kết luận |
|---|---|---|---|---|
| [hwl513782273/MacInspect](https://github.com/hwl513782273/MacInspect) | README ghi MIT, repo không có file LICENSE | 15/12/2026 | Nhận dạng, MDM, pin, SMART, báo cáo HTML (tiếng Trung) | Không dùng: giấy phép không rõ, thiếu tải nặng / TBW / tốc độ, bài tương tác nằm ở `disabled_sources`, ghi log vào `~/Library` |
| [chanmizq/mac-inspection](https://github.com/chanmizq/mac-inspection) | MIT | 22/07/2026 | Script shell, báo cáo HTML | Không dùng: tự cài smartmontools bằng Homebrew trên máy được kiểm; coi "không đọc được Activation Lock" là "đã tắt" |
| [User0856/mac-check](https://github.com/User0856/mac-check) | Không có | 18/07/2026 | Khóa, pin, SSD, nhiệt | Không dùng: không giấy phép; tải script từ mạng và cài Homebrew trên máy người bán |
| [Vibe-Marketer/mac-checkup](https://github.com/Vibe-Marketer/mac-checkup) | MIT | 19/02/2026 | Dọn dẹp, sức khỏe chung | Không đúng mục đích |
| [smartmontools](https://github.com/smartmontools/smartmontools) | GPL-2.0 | 26/12/2026 | SMART NVMe | Không đóng gói kèm; chỉ dùng để đối chiếu số đọc của app |
| [vladkens/macmon](https://github.com/vladkens/macmon), [metaspartan/mactop](https://github.com/metaspartan/mactop) | MIT | 12/2026 | Nhiệt, công suất | Chỉ giám sát; app tự đọc SMC |
| [exelban/stats](https://github.com/exelban/stats) | MIT | 27/12/2026 | Cảm biến trên thanh menu | Phải cài đặt |
| [stress-ng](https://github.com/ColinIanKing/stress-ng), [memtester](https://github.com/jnavila/memtester) | GPL-2.0 | 2026 / 2025 | Tải CPU, kiểm RAM | Dòng lệnh, không kết luận; app tự viết |
| [bloznelis/kbt](https://github.com/bloznelis/kbt), [KeyboardTester](https://github.com/Mostafa-Abbasi/KeyboardTester) | MIT | 2025 / 2024 | Thử phím (terminal / web) | Không nhận đủ phím hệ thống hoặc phải mở trình duyệt |
| Có sẵn của Apple: `system_profiler`, `ioreg`, `diskutil`, `profiles`, Parts & Service, Apple Diagnostics | — | theo macOS | Dữ liệu thô, chẩn đoán | **Dùng lại**; hai mục sau là bước hướng dẫn tay |

## Đã kiểm và chưa kiểm

Đã chạy thật trên MacBook Pro M4 Pro, macOS 27.3.1: quét, báo cáo, số SMART khớp `smartctl`, đo SSD, RAM,
tải CPU/GPU 1 phút, nút Dừng, bàn phím (một số phím qua công cụ giả lập; khóa nút Đạt khi chưa đủ phím),
màn chờ thử cổng, thoát và dọn; mở app từ ổ exFAT, báo cáo ghi trên ổ đó, mở lại còn kết quả đã chấm;
API camera/micro có trong cửa sổ app. Bố cục in được kiểm bằng Chrome headless (chạy đúng mã nút In).

Chưa kiểm được ở đây (chỉ có test dữ liệu giả hoặc chưa chạy):
- Máy Mac mini M4 và MacBook Air M3 thật; quạt mini, cổng Ethernet/HDMI/MagSafe, cắm thiết bị thật vào từng cổng.
- macOS 13–26.
- File PDF xuất từ chính app (hộp thoại in đã mở được ở bản trước khi đổi sang in báo cáo).
- Trackpad, force click, màn toàn màn hình, loa, thu micro, hình camera, Touch ID (cần người thao tác / cấp quyền).
- Kiểm tra nâng cao bằng mật khẩu admin (định dạng kết quả `profiles show` mới có test dữ liệu giả).
- Máy thật đang bị MDM / kernel panic; bài tải 10 phút.
- Mở app còn cờ quarantine qua "Open Anyway" (chỉ xác nhận `spctl` từ chối). Máy build không có chứng chỉ Developer ID nên chưa công chứng.
