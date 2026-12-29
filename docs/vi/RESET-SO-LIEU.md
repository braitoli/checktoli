# Số liệu có bị reset được không, app biết đến đâu

Kiểm lại ngày 28/12/2026. **Chưa thử xóa máy hay DFU restore thật**: cột "còn sau xóa / DFU" là suy ra từ nơi lưu, không phải đo.

| Số liệu | Lưu ở đâu | Còn sau xóa / DFU restore? | Căn cứ |
|---|---|---|---|
| Chu kỳ sạc, dung lượng pin, giờ chạy của pin | Bộ điều khiển trong cục pin | Dự kiến còn. Mất khi thay pin | macOS đọc từ chip của pin. Trang Apple về xóa / restore không nói gì về các số này. Tài liệu TI cho chip cùng họ (BQ4050) cho biết dữ liệu trọn đời **reset được** bằng lệnh chuyên dụng khi chip mở khóa |
| TB đã ghi, giờ bật SSD | Bộ điều khiển SSD (SMART NVMe) | Dự kiến còn | [Mô tả chuẩn NVMe](https://learn.microsoft.com/en-us/windows/win32/api/nvme/ns-nvme-nvme_health_info_log): log tính trọn đời bộ điều khiển. Apple không công bố riêng |
| Log panic, crash, lịch sử cài đặt, ngày thiết lập macOS | Trên ổ đĩa | **Mất** | [Xóa tất cả nội dung](https://support.apple.com/en-us/102664) và [DFU restore](https://support.apple.com/en-us/108900) đều xóa dữ liệu |
| Parts & Service | Apple thu thập, lưu kèm thông tin thiết bị | Apple cho biết chủ mới cũng xem được lịch sử sửa | [Apple 123123](https://support.apple.com/en-us/123123). Trang này không nói rõ về xóa hay restore |

## App cảnh báo khi số liệu mâu thuẫn (từ v0.1.1)

- Giờ của SSD hoặc pin nhiều hơn thời gian từ khi dòng máy mở bán (cộng 150 ngày).
- TB đã ghi quá lớn so với giờ bật (trên 5 TB mỗi giờ).
- SSD gần như mới (dưới 1 TB, dưới 50 giờ) trong khi pin đã dùng nhiều hoặc máy sản xuất đã lâu.
- SSD bật nhiều giờ hơn hẳn pin: pin đã thay hoặc bộ đếm pin bị reset (máy xách tay).
- Chu kỳ sạc nhiều phi lý so với giờ chạy, hoặc từ 500 chu kỳ mà vẫn 100% (máy xách tay).
- Nếu nhập tháng sản xuất: số giờ không khớp với tháng đó.

Đây là dấu hiệu để hỏi thêm, không phải bằng chứng. "Không thấy mâu thuẫn" không chứng minh là chưa reset.

Số giờ chạy của pin: Apple không công bố đơn vị (tài liệu TI cho chip cùng họ ghi 2 giờ, số mẫu nhiệt độ gợi ý 1 giờ, đọc lại sau 17 phút số chưa đổi). App chỉ cảnh báo khi mâu thuẫn đúng ở cả hai cách hiểu, nên có thể bỏ sót.

## Không thể phát hiện

- Lỗi và panic trước lần xóa hoặc DFU restore.
- Thay pin, SSD, bo mạch bằng linh kiện có số liệu hợp lý. Máy để bàn không có pin nên gần như không có đồng hồ thứ hai để đối chiếu SSD.
- Bộ đếm bị ghi lại bằng dụng cụ chuyên dụng cho ra số hợp lý.
- Ngày sản xuất từ serial: Apple dùng [serial ngẫu nhiên từ 2021](https://www.macrumors.com/2021/03/09/apple-randomized-serial-numbers-early-2021/).
- "Date of Manufacture" (macOS 27) có thể theo bo mạch chứ không theo cả máy: [mới có một người dùng báo](https://www.macrumors.com/how-to/check-your-mac-manufacture-date-macos/), Apple chưa xác nhận.
