# Nâng cấp

Đọc [nhật ký thay đổi](../../CHANGELOG.md) và sao lưu `config/`, `.browser-data/` trước khi nâng cấp. Hãy để đơn cũ hoàn tất trước lần nâng cấp lên 0.4.0 vì bản cũ chỉ lưu yêu cầu trong RAM. Từ 0.4.0, máy chủ tự tạo bảng đơn và đối soát trong SQLite. Khi khởi động lại, máy chủ tiếp tục quét đơn còn hạn.

Sau bản 0.2.3, Mypay mã hóa mật khẩu trong `config.yml`. Muốn quay về 0.2.3 trở về trước, hãy [giải mã trước](installation.md#mật-khẩu-được-mã-hóa).

Máy chủ tự tạo bảng `payment_claims` khi mở SQLite. Bảng chỉ ghi các lượt xác nhận từ khi nâng cấp. Hãy giữ ràng buộc duy nhất cho `transaction_id` ở cửa hàng. Với các ứng dụng mẫu, sao lưu `shop.db` và đối soát đơn đang chờ trước khi nâng cấp. Đơn cũ thiếu thời hạn sẽ chuyển sang hết hạn khi tra cứu. Với Node.js, hãy bảo đảm gọi lại `onPayment` không giao hàng hai lần.

## Từ 0.1 lên 0.2

Mypay chuyển từ Redis sang SQLite (`config/mypay.db`). `config.yml` và `mypay.env` giữ nguyên. **Nếu bạn bỏ qua bước nhập giao dịch**, lần quét đầu tiên sẽ báo lại các khoản chuyển gần đây tới webhook và bot. Web của bạn phải bỏ qua `transaction_id` đã xử lý để không giao hàng hai lần.

Chỉ lịch sử giao dịch được nhập sang. Webhook còn chờ trong Redis thì không, nên hãy để chúng gửi xong trước. Mypay không xóa volume Redis cũ, nên bạn vẫn quay lại 0.1 được.

**Cài bằng một lệnh:** cứ để các container cũ chạy và chạy lại [lệnh cài đặt](installation.md). Bộ cài tự nhập giao dịch, bạn bỏ qua các bước dưới đây.

**Tự dựng bằng Docker Compose:** mở cửa sổ lệnh trong thư mục cài đặt và để các container cũ chạy. Lưu một bản `docker-compose.yml` cũ thành `docker-compose.0.1.yml`, rồi chạy `git pull` hoặc tải `docker-compose.yml` mới. Tải phiên bản mới bằng `docker compose pull app`. **Chưa chạy `up` hay `down`.**

1. Xuất giao dịch cũ ra `payments.json`, rồi nhập vào **trước khi khởi động server**. Chạy từng lệnh một, lệnh nào lỗi thì dừng lại.

   macOS, Linux:

   ```bash
   docker compose exec -T redis redis-cli --raw get payments > payments.json
   docker compose run --rm -T app mypay import-payments < payments.json
   ```

   Windows PowerShell không hỗ trợ `<`, còn `>` có thể làm hỏng chữ có dấu. Dùng `cmd /c` cho cả hai lệnh:

   ```powershell
   cmd /c "docker compose exec -T redis redis-cli --raw get payments > payments.json"
   cmd /c "docker compose run --rm -T app mypay import-payments < payments.json"
   ```

   Nếu Compose không tìm thấy dịch vụ `redis`, thay `docker compose exec` trong lệnh xuất bằng `docker compose -f docker-compose.0.1.yml exec` rồi xuất lại. Lệnh nhập vẫn dùng file mới.

2. Khi thấy dòng `Imported ... transactions`, chạy:

   ```bash
   docker compose up -d --remove-orphans
   ```

3. Kiểm tra giao dịch trên dashboard. Sau đó xóa `payments.json`, vì file này chứa lịch sử chuyển khoản của bạn: `rm payments.json` (macOS, Linux) hoặc `Remove-Item payments.json` (PowerShell).

**Chạy 0.1 bằng pnpm:** trước khi `git pull`, để Redis chạy và xuất giao dịch:

```bash
docker compose -f docker-compose.dev.yml exec -T redis redis-cli --raw get payments > payments.json
```

Dừng Mypay, chạy `git pull`, cài [công cụ build](installation.md#tự-build), rồi nhập trước lần chạy đầu tiên:

```bash
cargo run --release -- import-payments < payments.json
cargo run --release
```

Trên Windows PowerShell, bọc các lệnh có `<` hoặc `>` trong `cmd /c "..."` như ở trên.

**Chạy `docker-compose.vps.yml`:** thêm `-f docker-compose.vps.yml` vào mọi lệnh `docker compose` ở trên, và dùng `build app` thay cho `pull app`.

Các biến Redis cũ trong `.env`, kể cả `DISABLE_SYNC_REDIS`, không còn tác dụng và có thể xóa. Nếu bạn nhúng Mypay vào Node.js, xem [cách chuyển sang `await`](embedding-nodejs.md#từ-01-lên-02).

## Các lần nâng cấp sau

- Cài bằng một lệnh: chạy lại [lệnh cài đặt](installation.md).
- Dùng image có sẵn: cập nhật `docker-compose.yml`, rồi chạy `docker compose pull app` và `docker compose up -d`.
- Build từ mã nguồn: dừng Mypay, chạy `git pull` và `cargo build --release`. Khởi động bản mới trong đúng thư mục cũ để Mypay tìm thấy dữ liệu. Nếu từng dùng `mypay install`, chạy `cargo run --release -- install`.
