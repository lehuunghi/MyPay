# Vận hành Mypay 1.0 trên VPS

Chạy trong thư mục mã nguồn đã giải nén trên Linux có Docker và Compose. Script giữ nguyên tệp cấu hình đã có. Kiểm tra `.env.vps` sau bước init. Trước khi nâng cấp, sao lưu riêng cấu hình, khóa và dữ liệu hiện tại.

```sh
sh scripts/vps.sh init
sh scripts/vps.sh check
sh scripts/vps.sh up
sh scripts/vps.sh status
```

Dịch vụ chỉ mở cổng `127.0.0.1:3001` trên VPS. Dùng đường hầm SSH để vào quản trị. Mật khẩu tạo lần đầu nằm trong `config/mypay.env`. Tệp này còn chứa khóa API, hãy giữ kín. Compose VPS luôn yêu cầu xác thực. Tắt mô phỏng trước khi nhận tiền thật. Ví dụ Caddy cho phép trang thanh toán và đường quét đã có. Bỏ đường quét nếu không dùng. Khi gửi liên kết cho khách, dùng tên miền HTTPS công khai với đường dẫn `/pay/...` thay cho địa chỉ nội bộ.

## Theo dõi

Mở Tổng quan → Tình trạng hệ thống bằng quyền quản trị. Kiểm tra thời điểm sao lưu, ngân hàng sẵn sàng, giao dịch chờ đối soát và hàng đợi lỗi. `GET /api/admin/health` chỉ dành cho quản trị viên. `GET /readyz` trả 200 khi máy chủ đọc được SQLite, 503 nếu không thể đọc hoặc quá thời gian. Kiểm tra này không xác nhận ngân hàng đang hoạt động hay đĩa còn ghi được. Docker đánh dấu trạng thái unhealthy khi kiểm tra lỗi liên tục. Chỉ riêng trạng thái này không khởi động lại container.

## Sao lưu và phục hồi

Mẫu VPS mới bật bản sao hằng ngày trong `config/backups`. Máy chủ kiểm tra lại bản cùng ngày sau mỗi giờ. Không tự xóa bản cũ. Theo dõi dung lượng, lưu bản ngoài máy và giữ riêng `config/config.yml`, `config/mypay.env`, `.env.vps` cùng khóa `.browser-data/config.key` và hồ sơ trình duyệt. Bản SQLite không gồm các tệp này.

```sh
sh scripts/vps.sh backup
```

Để diễn tập, thay tên tệp ví dụ bằng bản sao tin cậy. Dùng thư mục hỗ trợ liên kết cứng. Tệp đích phải chưa tồn tại. Lệnh phục hồi kiểm tra dữ liệu và tạo tệp mới, không thay cơ sở dữ liệu đang chạy.

```sh
dc() { GATEWAY_ENV_FILE=.env.vps docker compose --env-file .env.vps -f docker-compose.vps.yml "$@"; }
dc exec -T app mypay backup-check config/manual-YYYYMMDDTHHMMSSZ.db
owner=$(dc exec -T app stat -c %u:%g /app/config/mypay.db)
dc exec -T --user "$owner" app mypay restore-backup config/manual-YYYYMMDDTHHMMSSZ.db config/recovered.db
dc exec -T app mypay backup-check config/recovered.db
```

Nếu máy chủ không khởi động được, dùng `dc run --rm --no-deps app mypay restore-backup config/manual-YYYYMMDDTHHMMSSZ.db config/recovered.db` với cấu hình đã khôi phục. Khi chuyển sang bản phục hồi, ngừng nhận đơn, dừng dịch vụ bằng `dc stop app`, giữ lại bản gốc cùng mọi tệp phụ SQLite trong thư mục riêng rồi đặt bản đã kiểm tra tại `config/mypay.db`. Khôi phục đúng cấu hình và khóa tương ứng. Khởi động bằng `sh scripts/vps.sh up`. Không chạy hai bản cùng quét ngân hàng.

Sau phục hồi, đăng nhập quản trị lại và cấp lại mã chủ cửa hàng. 2FA đã kích hoạt được giữ theo bản sao. Kiểm tra thay đổi quyền, khóa và gói phát sinh từ lúc sao lưu. Các thông báo đang chờ được chuyển sang trạng thái lỗi để kiểm tra trước khi gửi lại. Đối chiếu mã giao dịch với ngân hàng và lịch sử giao hàng, nhất là phần sau thời điểm sao lưu. Hàng đợi lỗi có thời hạn lưu 30 ngày.
