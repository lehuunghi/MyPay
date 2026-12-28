# Cấu hình

Ở lần chạy đầu, Mypay tạo `config/mypay.env` gồm mật khẩu dashboard, token API và công tắc giả lập. Phần lớn mọi người chỉ cần sửa file này rồi chạy `docker compose restart app` (Docker) hoặc `./mypay install` (ứng dụng).

Thứ tự ưu tiên: biến môi trường có sẵn, rồi `.env`, rồi `config/mypay.env`. Đặt các biến khác vào file `.env` trong thư mục `mypay`, rồi chạy `docker compose up -d` (Docker) hoặc `./mypay install` (ứng dụng).

Ngân hàng, webhook, bot và proxy được cài trong `config/config.yml` hoặc trên dashboard. Xem [Ngân hàng](banks.md), [API và webhook](api.md#webhook) và [Thông báo](bots.md).

| Biến                             | Mặc định            | Ý nghĩa |
| -------------------------------- | ------------------- | ------- |
| `PORT`                           | `3001`              | Cổng HTTP của Mypay. |
| `MYPAY_HOST`                     | `127.0.0.1`         | Địa chỉ IPv4 để nghe. `0.0.0.0` cho máy khác kết nối mà không mã hóa, nên giữ mặc định trừ khi một proxy trên máy khác cần đến. Image Docker đặt `0.0.0.0` và `docker-compose.yml` giới hạn lại trong máy này. |
| `GATEWAY_API_TOKEN`              | Tự tạo              | Token ít nhất 32 ký tự cho `/payments`, `/api/payment-requests` và `/gateways/*`. |
| `ADMIN_PASSWORD`                 | Tự tạo              | Mật khẩu dashboard, ít nhất 12 ký tự. Bị bỏ qua khi đã cấu hình Cloudflare Access. Sau khi đổi trong Cài đặt, bản băm trong SQLite được ưu tiên. Xem [khôi phục](installation.md). |
| `SIMULATOR`                      | `false`             | `true` thêm ngân hàng giả `test_bank`. Không bao giờ bật khi bán hàng thật. Công tắc trong **Cài đặt** trên dashboard được ưu tiên hơn. |
| `KEEP_AWAKE`                     | `true`              | Windows và macOS sau khi chạy `mypay install`: giữ cho máy không tự ngủ. |
| `GATEWAY_PRELOGIN`               | `true`              | Đăng nhập ngân hàng ngay khi Mypay khởi động. |
| `GATEWAY_AUTO_CRON`              | `true`              | Đọc lịch sử giao dịch liên tục, không chỉ khi đang chờ thanh toán. Lựa chọn trong **Cài đặt** trên dashboard được ưu tiên hơn. |
| `PAYMENT_FAST_SCAN_INTERVAL_SEC` | `5`                 | Khi một yêu cầu chưa được trả và chưa hết hạn (15 phút), quét ngân hàng của nó mỗi N giây, từ 3 đến 60. `0` là tắt. Lựa chọn trong **Cài đặt** trên dashboard được ưu tiên hơn. |
| `PAYMENT_CHECK_TIMEOUT_SEC`      | `30`                | Tổng thời gian cho một lần xác nhận. |
| `PAYMENT_CHECK_INTERVAL_SEC`     | `15`                | Thời gian cho mỗi lần kiểm tra, gồm cả lúc nghỉ trước lần sau. |
| `PAYMENT_CHECK_MAX_ATTEMPTS`     | `2`                 | Số lần đọc lịch sử tối đa trong một lần xác nhận. |
| `CAPTCHA_API_BASE_URL`           | Chưa đặt            | Địa chỉ dịch vụ giải captcha cho MB Bank và ACB (`POST {url}/resolver`). Không có thì bạn tự nhập captcha trên dashboard. Với Docker, đặt `CAPTCHA_API_BASE_URL_DOCKER` trong `.env`; nếu dịch vụ chạy cùng máy, dùng `http://host.docker.internal:<port>`. Captcha của Vietcombank được đọc ngay trên máy. |
| `CHROME_PATH`                    | Tự tìm              | Đường dẫn tới Chrome, Chromium hoặc Edge cho MB Bank, ACB và Techcombank. |
| `CHROME_SANDBOX`                 | `true`              | `false` chạy Chromium trên Linux không có sandbox. Image Docker tự đặt giá trị này ở nơi không dùng được sandbox. |
| `TECHCOMBANK_HEADLESS`           | `false`             | `true` ẩn trình duyệt Techcombank (Docker đặt `true`). `false` mở cửa sổ trình duyệt và chỉ chạy được ngoài Docker. |
| `TECHCOMBANK_LOGIN_TIMEOUT_MS`   | `300000`            | Thời gian chờ bạn duyệt đăng nhập Techcombank, tính bằng mili giây. Phía ngân hàng tự hủy yêu cầu sau khoảng 2 phút. |
| `ACB_MANUAL_LOGIN`               | `false`             | Mở trình duyệt ACB để tự xác thực. Cần có màn hình và chỉ chạy được ngoài Docker. |
| `SERVICE_DOMAIN`                 | Chưa đặt            | Tên miền HTTPS để Telegram gọi tới. Không đặt thì bot tự hỏi Telegram (polling). |
| `PAYMENT_CONFIG_PATH`            | `config/config.yml` | Đường dẫn file cài đặt YAML. `mypay.db` và `mypay.env` nằm cùng thư mục. |
| `MYPAY_KEY_FILE`                 | Tùy hệ điều hành    | File chứa khóa của [mật khẩu đã mã hóa](installation.md#mật-khẩu-được-mã-hóa). Chưa có thì Mypay tự tạo. |
| `CF_ACCESS_TEAM_DOMAIN`          | Trống               | Tên miền nhóm của Cloudflare Access, ví dụ `your-team.cloudflareaccess.com`. |
| `CF_ACCESS_AUD`                  | Trống               | Mã Application Audience (AUD) của ứng dụng Access. |
| `ADMIN_AUTH_DISABLED`            | `false`             | `true` bỏ đăng nhập dashboard. Chỉ dùng trên máy cá nhân, không bao giờ trên server công khai. Khi đó dashboard chỉ mở được qua `localhost`, địa chỉ IP, tên trong mạng nhà như `my-pc.local`, hoặc `SERVICE_DOMAIN`. |

Từ bản 0.2, giao dịch và hàng đợi gửi được lưu trong `config/mypay.db` (SQLite). Mypay bỏ qua `REDIS_HOST`, `REDIS_PORT`, `REDIS_PASSWORD`, `DISABLE_SYNC_REDIS` và `VCB_SIDECAR_URL` nếu chúng còn trong `.env` cũ.

## Vai trò và sao lưu từ 0.5.0

Khi đăng nhập bằng mật khẩu, đặt thêm `STAFF_PASSWORD` cho nhân viên và `ACCOUNTANT_PASSWORD` cho kế toán nếu cần. Dùng mật khẩu khác nhau, mỗi mật khẩu ít nhất 12 ký tự. Đăng nhập trên cùng màn hình. Mỗi vai trò dùng chung một tài khoản. Nhật ký ghi vai trò, không xác định từng nhân viên. Các mật khẩu này không dùng được khi bật Cloudflare Access hoặc tắt xác thực.

| Quyền | Nhân viên | Kế toán | Quản trị |
|---|---|---|---|
| Xem tổng quan, giao dịch, đơn hàng | Có | Có | Có |
| Duyệt đối soát, xuất Excel | Không | Có | Có |
| Quản lý ngân hàng, bot, webhook, hàng đợi, cài đặt và MCP | Không | Không | Có |

Đặt `MYPAY_BACKUP_DIR` là thư mục riêng có quyền ghi, gắn ổ lưu bền vững nếu dùng Docker. Khi khởi động và sau mỗi giờ, máy chủ kiểm tra và tạo tối đa một bản SQLite mỗi ngày theo giờ Việt Nam, tên `mypay-YYYY-MM-DD.db`. Hệ thống kiểm tra SQLite trước khi công bố bản sao. Không xóa bản cũ tự động. Hãy giới hạn quyền đọc, theo dõi dung lượng và lưu thêm một bản ngoài máy. Tệp này không gồm cấu hình, khóa mã hóa hoặc hồ sơ trình duyệt. Khi phục hồi, dừng máy chủ, sao lưu tệp hiện tại rồi thay `config/mypay.db` bằng bản đã kiểm tra. Kiểm tra hàng đợi và các giao dịch phát sinh sau thời điểm sao lưu trước khi giao hàng.

## 2FA cho quản trị viên và thông báo (bản thử nghiệm 0.9)

- Để bật TOTP cho quản trị viên đăng nhập bằng mật khẩu, tạo một khóa ngẫu nhiên riêng tại máy của bạn, gồm ít nhất 20 byte ngẫu nhiên mã hóa Base32. Nhập cùng khóa vào ứng dụng xác thực theo thời gian (SHA-1, 6 chữ số, 30 giây) và biến `ADMIN_TOTP_SECRET` trong cấu hình riêng trên máy chủ. Bảo vệ tệp, đồng bộ đồng hồ và khởi động lại. Kiểm tra đăng nhập khi bạn vẫn còn quyền truy cập máy chủ. Đổi cấu hình này làm mất hiệu lực cookie dashboard đã ký. Khi mất thiết bị, thay khóa trực tiếp trên máy chủ rồi khởi động lại.
- Khi bật, quản trị viên cần mã mới khi đăng nhập và cho mỗi yêu cầu dùng mật khẩu dạng Bearer, kể cả MCP. Trang đăng nhập gửi mã qua `X-Mypay-OTP`. Công cụ không gửi được mã mới sẽ mất quyền truy cập. Sau 5 lần sai mã, cần chờ 1 phút. Nhân viên, kế toán và khóa API vẫn dùng cách xác thực riêng. Để trống biến này khi dùng Cloudflare Access hoặc tắt xác thực.
- Bot Telegram đang bật cảnh báo nhận thông báo khi ngân hàng gặp lỗi và phục hồi. Quét nền thường báo sau 6 lỗi liên tiếp. Bật `PLAN_REMINDERS=true` để gửi thêm tên cửa hàng và ngày hết hạn đến **tất cả bot Telegram đang hoạt động có bật cảnh báo**. Hãy kiểm tra danh sách người nhận trước. Máy chủ kiểm tra mỗi 15 phút từ 8 giờ sáng theo giờ Việt Nam, lên lịch tối đa một lần cho mỗi website và ngày hết hạn ở các mốc còn 7, 3, 1 ngày và ngày hết hạn. Lịch được lưu trong SQLite. Hệ thống bỏ qua ngày máy chủ ngoại tuyến và không bảo đảm tin nhắn đến nơi.
