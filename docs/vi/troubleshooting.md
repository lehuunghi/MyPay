# Xử lý sự cố

## Mypay không khởi động

Đọc cuối file `mypay.log` (ứng dụng) hoặc chạy `docker compose logs --tail 50 app` (Docker). Dòng bắt đầu bằng `Mypay could not start:` cho biết cần sửa gì.

- **Không mở được `localhost:3001`:** với bản ứng dụng, chạy lại `./mypay install`. Với Docker, kiểm tra Docker Desktop đang chạy, rồi chạy `docker compose ps`. Nếu chương trình khác đang dùng cổng 3001, thêm `PORT=3002` vào `.env` rồi chạy lại `./mypay install` hoặc `docker compose up -d`.
- **`Could not decrypt ... in config.yml`:** khóa bị mất hoặc thuộc về máy khác. Xem [Mật khẩu được mã hóa](installation.md#mật-khẩu-được-mã-hóa).
- **Quên mật khẩu dashboard:** mở `config/mypay.env`, hoặc chạy `docker compose exec app cat config/mypay.env`.
- **Nhập sai mật khẩu quá nhiều lần:** chờ một phút, hoặc dùng trình duyệt bạn từng đăng nhập.
- **Webhook không tới được web chạy cùng máy:** bên trong Docker, `localhost` là chính container. Dùng `http://host.docker.internal:<port>/...`.

## Cannot connect to the Docker daemon

Mở Docker Desktop, chờ Docker chạy xong, rồi kiểm tra:

```bash
docker info
```

Phần `Server` phải hiện thông tin chi tiết, không phải dòng `Cannot connect to the Docker daemon`.

## Không tìm thấy Chrome hoặc Chromium

MB Bank, ACB và Techcombank cần Chrome, Chromium hoặc Edge. Nếu không dùng Docker, hãy cài một trong số đó hoặc đặt `CHROME_PATH` tới file chạy của trình duyệt.

## Mypay ngừng đăng nhập ngân hàng

Ngân hàng đã từ chối đăng nhập. Mypay không gửi lại mật khẩu sai, để ngân hàng không khóa tài khoản. Hãy kiểm tra bạn vẫn đăng nhập được trên trang web của ngân hàng, rồi sửa ngân hàng trên dashboard, nhập lại thông tin đăng nhập và lưu. Nếu ngân hàng trả lời không rõ lý do, Mypay tự thử lại sau 5 phút, rồi sau 30 phút, 2 giờ và 6 giờ.

## Sai captcha

Bấm **Kết nối** lại và nhập theo ảnh mới. Dịch vụ giải captcha (`CAPTCHA_API_BASE_URL`, với Docker là `CAPTCHA_API_BASE_URL_DOCKER`) đôi khi đọc sai ảnh. Captcha của Vietcombank được đọc ngay trên máy. Đừng quét quá dày, vì có thể gây ra nhiều lần đăng nhập.

## Lần đầu không đọc được lịch sử ACB

Bấm **Kết nối** rồi nhập SafeKey, và captcha nếu Mypay hỏi. Khi chạy ngoài Docker trên máy có màn hình, `ACB_MANUAL_LOGIN=true` mở cửa sổ trình duyệt để bạn tự làm. Mypay giữ trình duyệt đã xác thực trong `.browser-data`. Nếu có dịch vụ giải captcha, khi phiên cũ hết hạn Mypay đăng nhập lại và thử đọc lịch sử thêm một lần.

## TPBank đã nhận tiền nhưng đơn chưa được xác nhận

Gọi `POST /api/payment-requests/:id/verify`, rồi tìm `PaymentCheck` trong nhật ký:

- `payments=0`: API chưa trả về giao dịch, hoặc đang đọc sai tài khoản.
- `payments` lớn hơn `0` nhưng `matched=false`: kiểm tra số tiền, nội dung `PAY...` và tài khoản nhận.
- Nếu TPBank trả `401`, Mypay đăng nhập lại và thử thêm một lần.

## Mypay không lấy được Device ID

Cửa sổ mở ra trên máy đang chạy Mypay, nên hãy nhìn ở máy đó, không phải trên điện thoại. Với Docker hoặc máy chủ thì không có cửa sổ: làm theo mục **Hoặc tự lấy Device ID** trong biểu mẫu. Nếu cửa sổ vẫn mở mà không lấy được, có thể ngân hàng đã đổi trang; khi đó cách tự lấy cũng hỏng, hãy [báo lỗi](https://github.com/lehuunghi/MyPay/issues) giúp mình.

## Vietcombank báo `20231`

Kiểm tra:

- Bạn đã xác thực trình duyệt với Vietcombank và chọn lưu trình duyệt.
- `device_id` được lấy ngay trên trang của Vietcombank.
- `user_agent` trong cài đặt đúng là User-Agent lúc xác thực.
- Hồ sơ trình duyệt và cài đặt chống nhận dạng không thay đổi từ lúc đó.

## Vietcombank báo `030`

Vietcombank chỉ trả về 30 ngày gần nhất. Đặt `get_transaction_day_limit` từ 30 trở xuống.

## Không đọc được lịch sử Techcombank

Kiểm tra:

- Cửa sổ Chromium do Mypay mở đã đăng nhập, và bạn đã duyệt trong Techcombank Mobile.
- `login_id` và `password` đúng, nếu Mypay chạy ẩn hoặc trên server.
- `account` là tài khoản nhận tiền ở Techcombank.
- `TECHCOMBANK_LOGIN_TIMEOUT_MS` đủ thời gian để bạn duyệt trên điện thoại.
- Nếu điện thoại không nhận được yêu cầu nào, hãy tự đăng nhập ở `onlinebanking.techcombank.com.vn`. Trang bảo tải xuống và đăng ký Techcombank Mobile nghĩa là tài khoản này chưa được đăng ký trong ứng dụng trên điện thoại. Thường là do `login_id` đang là số điện thoại thay vì **Tên tài khoản**: xem [cách lấy](banks.md#techcombank).
- Khi phiên hết hạn, bạn duyệt yêu cầu đăng nhập mới trong Techcombank Mobile. Mypay tự gửi yêu cầu này nếu đã đặt `login_id` và `password`. Hãy cập nhật ứng dụng lên bản mới nhất và mở sẵn, vì yêu cầu hết hạn sau khoảng 2 phút. Nếu lỡ, hãy lưu lại ngân hàng để nhận yêu cầu mới ngay.

## Không thấy giao dịch

Kiểm tra:

- Ngân hàng đang bật và trạng thái không phải `error`.
- Tài khoản nhận, số tiền và nội dung `PAY...` đều đúng.
- Bản thân ngân hàng đã hiện giao dịch đó.
- Giới hạn thời gian và số lần kiểm tra trong `.env`.
- `get_transaction_day_limit` và `get_transaction_count_limit`.
