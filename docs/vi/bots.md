# Thông báo: Telegram, Discord và email

Mở trang **Thông báo** trên dashboard và chọn Telegram, Discord hoặc Email. Thay đổi có hiệu lực ngay, và Mypay gửi một tin thử sau khi bạn thêm. Thêm bao nhiêu nơi nhận cũng được, ví dụ một nhóm Telegram cho nhân viên và một hộp thư cho riêng bạn.

![Trang Thông báo](../images/notifications.vi.png)

Mỗi nơi nhận có thể báo cho bạn:

- **Có tiền về**: tất cả, chỉ từ một số tiền trở lên, hoặc chỉ khoản khớp regex nội dung hay tài khoản.
- **Lỗi ngân hàng**: báo một lần khi ngân hàng lỗi 6 lần liên tiếp hoặc cần bạn đăng nhập lại, và một lần khi hoạt động trở lại.
- **Báo cáo trong ngày**: mỗi tài khoản đã nhận bao nhiêu, vào giờ bạn chọn (giờ Việt Nam). Báo cáo lúc 0:00 là của ngày vừa kết thúc.

Tin nhắn bằng tiếng Việt hoặc tiếng Anh.

## Telegram

![Hộp thoại kết nối Telegram](../images/add-telegram.vi.png)

1. Trong Telegram, mở [@BotFather](https://t.me/BotFather), gửi `/newbot` và đặt tên.
2. Dán token nhận được vào Mypay.
3. Bấm **Mở bot** rồi **Start**, hoặc bấm **Thêm vào nhóm**. Mypay tự tìm ra cuộc trò chuyện.
4. Bấm **Lưu**.

Với kênh, cho bot làm quản trị viên rồi đăng mã mà Mypay hiện ra vào kênh.

Các lệnh dùng trong cuộc trò chuyện đã kết nối:

| Lệnh | Trả lời |
| ---- | ------- |
| `/today` | Tiền nhận hôm nay, theo từng tài khoản |
| `/week` | Tiền nhận trong 7 ngày qua |
| `/latest` | 5 giao dịch mới nhất |
| `/banks` | Trạng thái từng ngân hàng |
| `/pause 10` | Tạm dừng quét liên tục 10 phút (mặc định 5, tối đa 60) |
| `/resume` | Quét lại |
| `/chatid`, `/userid` | Các ID để điền vào `config.yml`, ai cũng dùng được |

Mọi người trong nhóm đã kết nối đều đọc được giao dịch bằng các lệnh này. Lệnh chỉ hiện những giao dịch mà thông báo này được gửi: tắt **Có tiền về** thì không có gì, có điều kiện thì chỉ những giao dịch khớp. (Báo cáo hằng ngày thì vẫn đến khi bạn đã chọn giờ. Nếu Mypay khởi động lại đúng phút gửi thì hôm đó không có báo cáo.) Riêng `/pause` và `/resume` (cũng là `/stopCron` và `/startCron`) chỉ dành cho người đã kết nối bot và những người trong `admin_ids`. Khi kết nối một chat khác, danh sách này được thay bằng người vừa kết nối, hoặc để trống nếu đó là một kênh, vì kênh không cho biết ai đã viết. Hết giờ tạm dừng, Mypay quét lại kể cả khi việc quét đã bị tắt trong **Cài đặt**.

Mỗi bot Telegram chỉ một chương trình đọc được, nên đừng dùng chung bot này cho việc khác. Không có `SERVICE_DOMAIN`, Mypay tự hỏi Telegram xem có tin mới không. Có `SERVICE_DOMAIN`, Mypay đăng ký địa chỉ `https://<SERVICE_DOMAIN>/bot/telegram`; tên miền phải có HTTPS hợp lệ và trỏ về Mypay.

## Discord

Trong Discord, mở **Edit channel → Integrations → Webhooks → New webhook**, bấm **Copy webhook URL** rồi dán vào Mypay. Webhook của Discord chỉ gửi tin, không có lệnh.

## Email

**Gmail** không nhận mật khẩu thường ở đây. Bật Xác minh 2 bước, tạo [mật khẩu ứng dụng](https://myaccount.google.com/apppasswords) rồi dán vào. Gmail giới hạn số email mỗi ngày (khoảng 500), nên shop đông đơn hãy dùng Telegram.

**Mail theo tên miền riêng**: nhập địa chỉ và mật khẩu hộp thư. Mypay thử `smtp.` và `mail.` của tên miền ở cổng 465 và 587. Nếu không tìm thấy, mở **Tùy chọn khác** và nhập máy chủ mail do nhà cung cấp đưa:

| Nhà cung cấp | Máy chủ mail | Cổng |
| ------------ | ------------ | ---- |
| Google Workspace | `smtp.gmail.com`, dùng mật khẩu ứng dụng | 465 |
| Zoho Mail | `smtp.zoho.com` | 465 |
| cPanel và phần lớn hosting | `mail.ten-mien-cua-ban.com` | 465 |

Kết nối luôn được mã hóa. Microsoft 365 và Outlook.com không còn nhận mật khẩu cho việc này nên không dùng được.

## Trong config.yml

Dashboard ghi vào phần `bots` của `config/config.yml`. Bạn cũng có thể tự sửa rồi khởi động lại Mypay (`docker compose restart app`, hoặc `./mypay install` với bản ứng dụng):

```yml
bots:
  telegram_1:
    type: 'TELEGRAM'
    token: 'BOT_TOKEN'
    chat_chanel_id: 'CHAT_ID'
    language: vi # or en, the default
    payments: true
    alerts: true
    min_amount: 100000 # optional
    report_hour: 21 # optional, 0-23
    conditions: # optional
      content_regex: '.*'
      account_regex: '.*'
    admin_ids:
      - 'TELEGRAM_USER_ID'
  discord_1:
    type: 'DISCORD'
    chat_chanel_id: 'WEBHOOK_ID'
    token: 'WEBHOOK_TOKEN'
  email_1:
    type: 'EMAIL'
    password: 'APP_PASSWORD'
    mail:
      address: 'you@gmail.com'
      host: 'smtp.gmail.com'
      port: 465 # any other port uses STARTTLS
      to: ['you@gmail.com', 'staff@example.com']
```

Tên trường đúng là `chat_chanel_id`, được giữ nguyên để các file cài đặt cũ vẫn dùng được.
