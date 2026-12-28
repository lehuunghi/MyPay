# Tài liệu Mypay

Mypay là công cụ bạn tự chạy trên máy của mình để xác nhận các khoản chuyển VietQR vào tài khoản ngân hàng của chính bạn. Mypay hiện mã QR cho khách, đọc lịch sử giao dịch để tìm khoản chuyển đó, rồi báo cho web qua webhook. Tiền vào thẳng tài khoản của bạn.

![Trang Tổng quan của Mypay, dùng dữ liệu mẫu](../images/overview.vi.png)

> [!WARNING]
> Mypay không dùng API chính thức của ngân hàng và có thể trái điều khoản của ngân hàng. Chỉ dùng với tài khoản của chính bạn, nên là tài khoản phụ để ít tiền. Đọc [phần cảnh báo và miễn trừ trách nhiệm](../../README.md#miễn-trừ-trách-nhiệm) trước khi dùng.

## Bắt đầu

1. [Cài MyPay bằng Docker](installation.md), đăng nhập và đổi mật khẩu quản trị.
2. [Bật giả lập](installation.md#thử-trước-khi-kết-nối-ngân-hàng) để thử toàn bộ quy trình bằng tiền giả.
3. [Kết nối web của bạn](api.md), hoặc [để AI làm giúp](ai-integration.md).
4. [Thêm ngân hàng thật](banks.md) và tự chuyển cho mình một khoản nhỏ.

## Tìm nhanh

| Bạn muốn                                      | Xem                                              |
| --------------------------------------------- | ------------------------------------------------ |
| Nhận tin khi có tiền về                       | [Thông báo](bots.md)                             |
| Đổi mật khẩu, cổng, tần suất quét             | [Cấu hình](configuration.md)                     |
| Dùng dashboard hoặc cho Claude đọc giao dịch  | [Dashboard và MCP](dashboard.md)                 |
| Không chạy server riêng                       | [Nhúng vào Node.js](embedding-nodejs.md)         |
| Lên phiên bản mới                             | [Nâng cấp](upgrading.md)                         |
| Sửa lỗi                                       | [Xử lý sự cố](troubleshooting.md)                |
