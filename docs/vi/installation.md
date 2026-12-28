# Cài đặt

## Cài và sử dụng MyPay từ GitHub

### 1. Chuẩn bị máy

Cài Git và Docker Desktop (Windows hoặc macOS, chế độ Linux containers) hoặc Docker Engine kèm Compose v2 trên Linux. Mở PowerShell hoặc Terminal, chạy từng lệnh. Nếu `docker info` báo lỗi, mở Docker và chờ dịch vụ khởi động trước khi tiếp tục.

```sh
git --version
docker info
docker compose version
git clone https://github.com/lehuunghi/MyPay.git
cd MyPay
docker compose config --quiet
docker compose up -d --build
docker compose ps
docker compose exec app mypay healthcheck
```

Lần đầu Docker cần tải thư viện và biên dịch Rust. Chờ ứng dụng khởi động. Nếu cổng 3001 bận, tạo hoặc sửa dòng `PORT=3002` trong tệp `.env` ngay cạnh `docker-compose.yml`, chạy lại `docker compose up -d --build` rồi thay 3001 bằng 3002 trong địa chỉ trình duyệt. Để xem lỗi, dùng `docker compose logs --tail 80 app`. Không đăng công khai log có dữ liệu cá nhân.

### 2. Đăng nhập quản trị lần đầu

```sh
docker compose exec app grep '^ADMIN_PASSWORD=' config/mypay.env
```

Mở [trang đăng nhập](http://127.0.0.1:3001/login). Nhập phần sau dấu bằng, không cần tên tài khoản. Nếu bạn đã tự đặt `ADMIN_PASSWORD` trong môi trường triển khai, dùng giá trị đó cho lần đầu. Không gửi mật khẩu hay khóa API qua chat. [Trang demo](http://127.0.0.1:3001/demo) chỉ dùng dữ liệu mẫu trên trình duyệt và không có chức năng đổi mật khẩu.

### 3. Đổi mật khẩu và phân quyền

1. Mở **Cài đặt → Đổi mật khẩu quản trị**. Nhập mật khẩu hiện tại.
2. Nhập mật khẩu mới hai lần, tối thiểu 12 ký tự, không có khoảng trắng đầu/cuối. Không dùng lại mật khẩu hiện tại, mật khẩu nhân viên, kế toán hoặc khóa API. Nếu đã bật xác thực hai bước, chờ mã mới sau lần đăng nhập rồi điền mã sáu chữ số.
3. Chọn **Đổi mật khẩu và đăng xuất**. Đăng nhập lại bằng mật khẩu mới. Cập nhật các ứng dụng MCP dùng mật khẩu quản trị. Khóa tích hợp website không thay đổi.

Chỉ quản trị viên đăng nhập bằng mật khẩu mới thấy biểu mẫu. Các phiên dashboard cũ hết hiệu lực. MyPay lưu bản băm có salt trong `config/mypay.db`. Sau khi đổi, giá trị trong SQLite được ưu tiên kể cả khi khởi động lại. Giữ nguyên cấu hình `ADMIN_PASSWORD` để bật chế độ đăng nhập này. Tệp `config/mypay.env` vẫn chứa mật khẩu khởi tạo. Bảo vệ cả tệp này và bản sao lưu. Khôi phục SQLite từ bản sao cũ cũng khôi phục trạng thái mật khẩu tại thời điểm sao lưu.

Để tạo quyền giới hạn, đặt `STAFF_PASSWORD` hoặc `ACCOUNTANT_PASSWORD` riêng trong `.env`, sau đó chạy `docker compose up -d --force-recreate`. Nhân viên chỉ xem dữ liệu được phép. Kế toán có thêm quyền xuất đơn và xử lý đối soát. Xem [cấu hình xác thực](configuration.md).

**Quên mật khẩu** — người có quyền quản lý máy chủ đặt một giá trị `ADMIN_PASSWORD` mới trong `.env`, sao lưu dữ liệu, rồi chạy tại thư mục dự án khi không có giao dịch đang xử lý.

```sh
docker compose stop app
docker compose run --rm --no-deps app mypay reset-admin-password --confirm
docker compose up -d --force-recreate
```

Lệnh này xóa bản băm tùy chỉnh, vô hiệu hóa phiên cũ và dùng lại mật khẩu cấu hình. Xác thực hai bước vẫn giữ nguyên. Với VPS, dùng đúng tệp Compose và môi trường VPS cho cả ba lệnh. Không xóa cơ sở dữ liệu.

### 4. Thử một đơn hàng trước khi nhận tiền

1. Dùng môi trường thử riêng. Mở **Cài đặt → Giả lập** và bật. Tắt webhook và thông báo trỏ tới hệ thống thật vì giao dịch giả vẫn có thể kích hoạt chúng.
2. Từ backend thử nghiệm, dùng khóa `GATEWAY_API_TOKEN` của bản cài. Ví dụ PowerShell dưới đây đọc khóa tự sinh từ container mà không in khóa ra màn hình.

```powershell
$token = (docker compose exec -T app grep '^GATEWAY_API_TOKEN=' config/mypay.env) -replace '^GATEWAY_API_TOKEN=', ''
$headers = @{ Authorization = "Bearer $token" }
$api = 'http://127.0.0.1:3001/api/payment-requests'
$order = Invoke-RestMethod -Method Post -Uri $api -Headers $headers -ContentType 'application/json' -Body '{"amount":50000,"gatewayName":"test_bank"}'
$order | Select-Object id, description, amount
```

3. Vào **Giao dịch** và tạo giao dịch giả 50.000 đồng với nội dung đúng bằng `description` vừa nhận. Không chuyển tiền thật. Mở **Đơn hàng** để kiểm tra. Có thể xác minh ngay trong cùng cửa sổ PowerShell.

```powershell
Invoke-RestMethod -Method Post -Uri "$api/$($order.id)/verify" -Headers $headers -ContentType 'application/json' -Body 'null'
Remove-Variable token, headers
```

Kết quả mong đợi là `status` bằng `success`. Nếu đơn còn chờ, đối chiếu nội dung, số tiền, thời hạn và ngân hàng. Xem [API và webhook](api.md) để tích hợp từ máy chủ. Không nhúng token vào JavaScript trên trình duyệt.

### 5. Vận hành

- Tắt giả lập. Vào **Ngân hàng → Thêm ngân hàng**, chọn ngân hàng của bạn và làm theo [hướng dẫn từng ngân hàng](banks.md). Kiểm tra trạng thái sẵn sàng tại **Tổng quan**.
- Trong **Khách hàng**, tạo website, chọn tài khoản nhận tiền, thiết lập gói và hạn mức. Lưu khóa riêng của từng website ngay khi cấp. Chỉ giao khóa riêng cho backend tương ứng. Theo dõi đơn tại **Đơn hàng**, tra cứu theo mã hoặc tài khoản tại **Giao dịch**.
- Cấu hình điểm nhận tại **Webhook & API**. Kiểm tra hàng đợi từ **Tổng quan → Tình trạng hệ thống**. Chỉ ghi nhận đơn một lần sau khi backend kiểm tra trạng thái và số tiền.
- Dừng bằng `docker compose stop`, chạy lại bằng `docker compose start`. Trước khi nâng cấp, sao lưu `config/`, `.browser-data/` và các tệp môi trường khi đã dừng dịch vụ. Lưu riêng khóa giải mã. Chạy `git pull --ff-only` rồi `docker compose up -d --build`. Kiểm tra lại bằng `docker compose ps`.
- Khi triển khai VPS, làm theo [hướng dẫn vận hành, sao lưu và khôi phục](operations.md). Cổng quản trị mặc định chỉ nghe trên máy cục bộ. Có thể dùng `ssh -L 3002:127.0.0.1:3001 user@your-server` từ máy cá nhân và mở <http://127.0.0.1:3002> trong lúc SSH đang chạy.

## Cài từ mã nguồn

### Bằng Docker

1. Tải mã nguồn (**Code → Download ZIP** trên GitHub, hoặc `git clone`) rồi mở cửa sổ lệnh trong thư mục đó.
2. Chạy:

   ```bash
   docker compose up -d --build
   ```

   Lần build đầu có thể mất vài phút.

3. Đọc mật khẩu dashboard ở dòng `ADMIN_PASSWORD`:

   ```bash
   docker compose exec app cat config/mypay.env
   ```

4. Mở <http://localhost:3001> và đăng nhập.

### Tự build

Để chạy Mypay không cần Docker, bạn cần:

- Rust stable
- CMake, trình biên dịch C/C++ và `clang` (`libclang`)
- Trên Windows, thêm [NASM](https://www.nasm.us/)
- Chrome, Chromium hoặc Edge, nếu dùng MB Bank, ACB hoặc Techcombank

```bash
cp .env.example .env
cargo run --release
```

Mở <http://localhost:3001> và đăng nhập. Mật khẩu dashboard nằm trong `config/mypay.env`. Toàn bộ cài đặt có trong [config.example.yml](../../config/config.example.yml).

Muốn Mypay chạy mà không cần mở cửa sổ lệnh, hãy dừng nó rồi chạy `cargo run --release -- install`.

## Dữ liệu và các lệnh thường dùng

Dữ liệu nằm trong thư mục `mypay`: `config/` (`config.yml`, `mypay.env`, `mypay.db`) và `.browser-data/`. Hãy giữ kín cả hai, vì chúng chứa mật khẩu, lịch sử giao dịch và phiên đăng nhập ngân hàng. Chạy các lệnh dưới đây trong thư mục đó.

Nếu máy này còn có tài khoản của người khác, hãy dùng bản Docker cho MB Bank, ACB và Techcombank. Khi không dùng Docker, chương trình của họ có thể truy cập vào Chrome mà Mypay đang điều khiển trong lúc nó mở.

### Mật khẩu được mã hóa

Mypay mã hóa thông tin đăng nhập ngân hàng, token và mật khẩu proxy trong `config.yml` khi khởi động và mỗi lần bạn lưu trên dashboard. Người chỉ có được một bản sao của file đó thì không đọc được. Khóa nằm ở chỗ khác:

| Nơi chạy Mypay       | Khóa |
| -------------------- | ---- |
| Ứng dụng trên Windows | `config/config.key`, chỉ tài khoản Windows của bạn trên máy này mở được |
| Ứng dụng trên macOS  | Trong keychain của bạn, tên là Mypay |
| Ứng dụng trên Linux  | `~/.config/mypay/config.key` |
| Docker               | `.browser-data/config.key` |

- **Docker:** bản sao lưu có cả `config/` lẫn `.browser-data/` thì cũng có luôn khóa. Hãy cất riêng hai thư mục, hoặc đặt `MYPAY_KEY_FILE` tới một file trong thư mục khác mà bạn gắn vào container. Thư mục đó phải còn nguyên khi container được thay.
- **Mất khóa:** Mypay không khởi động và báo giá trị nào không đọc được. Hãy trả khóa về chỗ cũ, hoặc ghi lại mật khẩu và token trong `config.yml`.
- **Chuyển sang máy khác, quay về bản cũ, hoặc đổi giữa ứng dụng và Docker:** trước tiên hãy đưa mật khẩu về dạng chữ thường. Tắt ứng dụng bằng `./mypay uninstall`, rồi chạy `./mypay decrypt-config`. Với Docker, chạy `docker compose down`, rồi `docker compose run --rm app mypay decrypt-config`. Lần khởi động sau sẽ mã hóa lại. Bản 0.2.3 trở về trước không khởi động được với file đã mã hóa.

### Bản ứng dụng

| Việc cần làm                               | Lệnh                  |
| ------------------------------------------ | --------------------- |
| Áp dụng thay đổi trong `config/` hoặc `.env` | `./mypay install`   |
| Tắt, và không tự chạy nữa                  | `./mypay uninstall`   |
| Bật lại                                    | `./mypay install`     |

Nhật ký nằm trong `mypay.log`. Lệnh `uninstall` giữ lại dữ liệu; muốn xóa hết thì xóa cả thư mục và biểu tượng Mypay. Mypay tự đăng ký với systemd (Linux), launchd (macOS) hoặc Task Scheduler (Windows), không cần quyền quản trị. Trên Linux, trong thư mục của tài khoản mình thì chạy lệnh này không kèm `sudo`. Nếu Mypay báo sẽ dừng khi bạn đăng xuất, hãy chạy lệnh `sudo loginctl enable-linger` mà nó hiện ra. Lệnh `install` không hỗ trợ Linux không có systemd. Mypay chỉ đọc cài đặt từ `.env` và `config/`, không đọc biến trong cửa sổ lệnh của bạn.

### Bản Docker

| Việc cần làm                                  | Lệnh                                          |
| --------------------------------------------- | --------------------------------------------- |
| Xem nhật ký                                   | `docker compose logs -f app`                  |
| Áp dụng thay đổi trong `config/`              | `docker compose restart app`                  |
| Áp dụng thay đổi trong `.env`                 | `docker compose up -d`                        |
| Tắt, và không tự chạy nữa                     | `docker compose down`                         |

Sau khi sửa mã nguồn, chạy `docker compose up -d --build` để dùng bản mới.

Trong container, Mypay chạy bằng người dùng thường, không phải root: chủ của thư mục `config`, hoặc người dùng 10001 nếu chủ là root. Trên Linux, các file trong `config/` khi đó thuộc về người dùng này, nên có thể bạn cần `sudo` để sửa.

Trên Windows và macOS, lệnh cài đặt còn cho Docker Desktop tự chạy khi bạn đăng nhập. Muốn bỏ, tắt **Docker Desktop for Mypay** trong Task Manager > Startup apps, hoặc trên macOS xóa `~/Library/LaunchAgents/io.github.namhuynh208.mypay.docker.plist`.

## Thử trước khi kết nối ngân hàng

Trên dashboard, bấm **Thử ngay** trong khung **Bắt đầu**, hoặc bật **Giả lập** trong **Cài đặt**. Sau đó tạo một giao dịch giả ở trang **Giao dịch**.

Nhớ tắt giả lập trước khi bán hàng thật.

## Cho máy khác truy cập Mypay

Đa số web không cần phần này. Mypay tự gọi tới web khi có tiền về, nên web đặt ở đâu cũng [chỉ cần webhook](api.md#khi-web-không-gọi-được-vào-mypay). Bạn chỉ cần phần này để gọi API từ máy khác, hoặc mở dashboard khi không ở nhà.

Mypay chỉ nghe trên chính máy đang chạy nó (đổi bằng `MYPAY_HOST`). Nếu web của bạn đặt ở nơi khác, hãy đưa Mypay ra ngoài qua HTTPS bằng Cloudflare Tunnel hoặc reverse proxy như Caddy, Nginx. Đừng mở cổng 3001 ra internet: mật khẩu và token sẽ đi qua HTTP không mã hóa. Proxy phải giữ header `Host` hoặc gửi `X-Forwarded-Host`; Cloudflare Tunnel và Caddy tự làm việc này, Nginx cần `proxy_set_header Host $host;`.

Muốn bảo vệ chặt hơn, dùng [Cloudflare Access thay cho mật khẩu](dashboard.md#cloudflare-access-thay-cho-mật-khẩu).
