# Tích hợp bằng công cụ AI (Claude, Cursor, Codex...)

Bạn không cần biết lập trình.

Nếu web chạy ở máy khác với Mypay, hãy dùng lời nhắn có sẵn ở trang **Webhook & API** trên dashboard: cách đó chỉ cần webhook.

Còn không, làm lần lượt các bước:

1. [Cài Mypay](installation.md) và bật giả lập.
2. Mở dự án web của bạn trong công cụ AI.
3. Chép file [AGENTS.md](../../AGENTS.md) của Mypay vào dự án với tên `MYPAY.md`.
4. Dán một trong các câu lệnh dưới đây.

Không bao giờ dán mật khẩu ngân hàng, `config.yml` hay `mypay.env` vào khung chat. Token chỉ nằm trong file `.env` của web.

## Câu lệnh: thêm thanh toán

```text
Đọc MYPAY.md, rồi thêm thanh toán chuyển khoản VietQR qua Mypay vào dự án này.

- Giữ nguyên cấu trúc code và cơ sở dữ liệu hiện có.
- Khi khách đặt hàng: tính giá ở server, tạo yêu cầu thanh toán, lưu mã đơn và hiện mã QR.
- Nhận webhook ở /api/mypay và đánh dấu đơn đã trả đúng một lần, theo các quy tắc trong MYPAY.md.
- Trang chờ tự chuyển sang "Đã thanh toán".
- Giữ token trong .env, không để lộ ra trình duyệt và không commit.

Xong thì chỉ tôi từng bước cách thử với ngân hàng giả test_bank.
```

## Câu lệnh: kiểm tra trước khi bán thật

```text
Đọc MYPAY.md, rồi xem lại phần thanh toán Mypay trong dự án này. Viết test hoặc chạy thử để chứng minh từng điểm:

1. Webhook sai token bị từ chối.
2. Cùng một transaction_id gửi hai lần chỉ giao hàng một lần.
3. Sai số tiền thì đơn không được đánh dấu đã trả.
4. Giá không bao giờ lấy từ trình duyệt.
5. Token không xuất hiện trong code phía trình duyệt hay trong git.
6. Cấu hình chạy thật không còn dùng test_bank.

Sửa chỗ sai và nói rõ những gì bạn không kiểm tra được.
```

## Câu lệnh: tìm lỗi

```text
Khách đã chuyển tiền nhưng đơn vẫn đang chờ. Đọc MYPAY.md và lần theo: nội dung chuyển khoản lưu cùng đơn có đúng không, webhook có tới không, token có khớp không, việc so sánh có bỏ qua dấu cách và chữ hoa chữ thường không? Nói nguyên nhân cho tôi trước khi sửa.
```

## Dự án mẫu

- [Express](../../examples/express)
- [Next.js](../../examples/nextjs)
- [PHP](../../examples/php)
