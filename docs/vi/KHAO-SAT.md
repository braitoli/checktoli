# Checktoli

Kiểm tra Mac cũ tại chỗ người bán. Từ v0.2.0: giao diện SwiftUI native trên lõi Rust, universal (macOS 12+), chỉ đọc, chạy từ USB.
Hướng dẫn dùng: [HUONG-DAN.html](HUONG-DAN.html). Báo cáo mẫu: [samples/sample-report.html](../../samples/sample-report.html).

```sh
./scripts/build.sh                       # -> dist/*.zip, *.dmg (universal, macOS 12+, ký ad-hoc)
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

## Đã kiểm và chưa kiểm (v0.2.2)

Đã chạy thật trên **một máy duy nhất**: MacBook Pro 14" M4 Pro (Mac16,8), macOS 27.3.1: tự nhận dạng, quét, báo cáo PDF/HTML,
đo tốc độ ổ, RAM 2 GB, CPU/GPU 30 giây, đọc quạt; bản x86_64 chạy qua Rosetta trên cùng máy (không thay cho Mac Intel thật).
Chỉ kiểm bằng dữ liệu giả lập: MacBook Air M3, Mac mini M4, Mac Studio M1 Max, iMac M1, MacBook Pro T2 Touch Bar, MacBook Air 2015,
iMac ổ quay, đời máy không nhận ra.
Chưa kiểm được:
- Mọi máy thật khác máy trên, mọi Mac Intel, macOS 12–26.
- Cắm thiết bị thật vào cổng; bài màn hình, loa, micro, camera, trackpad, Touch ID bằng tay người; bài tải 10 phút.
- Kiểm tra nâng cao bằng mật khẩu admin; mật khẩu firmware trên Intel; xóa máy / DFU restore.
- Gỡ chặn Gatekeeper bằng Open Anyway.
