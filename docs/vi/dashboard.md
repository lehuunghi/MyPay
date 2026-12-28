# Dashboard và MCP

![Trang Tổng quan, dùng dữ liệu mẫu](../images/overview.vi.png)

## Đăng nhập

Mặc định dashboard dùng mật khẩu `ADMIN_PASSWORD` trong `config/mypay.env`. Mỗi phiên kéo dài 7 ngày, và đổi mật khẩu sẽ đăng xuất mọi người. Sau 5 lần sai mật khẩu trong một phút, trình duyệt mới phải chờ một phút. Trình duyệt bạn từng đăng nhập được đếm riêng, nên người lạ không khóa được bạn ở đó. Mật khẩu từ 24 ký tự trở lên, như mật khẩu Mypay tự sinh, luôn đăng nhập được. Đăng xuất cũng kết thúc phiên trên máy chủ.

Để đổi mật khẩu, mở **Cài đặt → Đổi mật khẩu quản trị**. Sau lần đổi đầu tiên, mật khẩu mới được lưu dưới dạng bản băm trong SQLite và được ưu tiên hơn mật khẩu khởi tạo. Xem [hướng dẫn khôi phục](installation.md).

### Cloudflare Access thay cho mật khẩu

Phần này là tùy chọn, không cần cho cách dùng thông thường.

Khi đặt cả `CF_ACCESS_TEAM_DOMAIN` và `CF_ACCESS_AUD`, mật khẩu bị tắt. Mọi yêu cầu tới `/`, `/api/admin/*`, `/mcp` và `/admin/queues` phải có header `Cf-Access-Jwt-Assertion` hợp lệ. Mypay tự kiểm tra chữ ký, nơi phát hành, audience và hạn dùng, nên vào thẳng cổng vẫn bị trả 401.

1. Trong Zero Trust, mở **Access → Applications → Add → Self-hosted** và nhập tên miền của Mypay.
2. Thêm chính sách `Allow` cho email của bạn, và chính sách `Service Auth` nếu dùng MCP hoặc API.
3. Chép **Application Audience (AUD) Tag** vào `CF_ACCESS_AUD` và tên miền nhóm vào `CF_ACCESS_TEAM_DOMAIN`.

## Dashboard làm được gì

- Chỉ các bước đầu tiên khi mới cài: thử tiền giả, thêm ngân hàng, nối web, nhận thông báo.
- Xem dòng tiền hôm nay, 7, 30 hoặc 90 ngày, theo tháng hoặc khoảng ngày tùy chọn, trạng thái từng ngân hàng và giao dịch mới nhất.
- Thêm, sửa, bật và tắt ngân hàng, gồm cả `device_id` cho TPBank, Vietcombank và `user_agent` cho Vietcombank, có thể tự đọc từ một cửa sổ trình duyệt giúp bạn. Khi đổi một gateway sang ngân hàng khác, hãy nhập lại toàn bộ thông tin đăng nhập.
- Hướng dẫn bạn qua các bước captcha, OTP và duyệt trong ứng dụng của VietinBank, BIDV, OCB và Timo, và của MB Bank, ACB khi không có dịch vụ giải captcha.
- Tìm và lọc giao dịch theo ngân hàng và thời gian, kèm tổng tiền. Giao dịch được giữ 180 ngày, mỗi danh sách hiện tối đa 500.
- Báo tiền về, lỗi ngân hàng và báo cáo hằng ngày qua [Telegram, Discord hoặc email](bots.md).
- Trang **Webhook & API** có lời nhắn để công cụ AI nối web giúp bạn, có sẵn lệnh gọi [API](api.md), và cho thêm, sửa, xóa, gửi thử webhook. Token webhook đã lưu không bao giờ gửi lại cho trình duyệt; khi sửa, để trống ô này là giữ token cũ. Webhook chuyển sang máy chủ khác thì cần token mới.

![Trang Giao dịch với bộ lọc ngân hàng và thời gian](../images/transactions.vi.png)

Trạng thái ngân hàng gồm `idle`, `connecting`, `ready`, `scanning`, `error` và `disabled`. Mở `/demo` để xem thử với dữ liệu mẫu.

## Phân quyền và cổng cửa hàng

| Người dùng | Đăng nhập | Công việc |
| --- | --- | --- |
| Quản trị | `/login` | Quản lý ngân hàng, website, gói, webhook, mật khẩu và đối soát. |
| Nhân viên | `/login` với `STAFF_PASSWORD` | Xem tổng quan, đơn hàng và giao dịch. |
| Kế toán | `/login` với `ACCOUNTANT_PASSWORD` | Có quyền xem như nhân viên, thêm xuất Excel và xử lý đối soát. |
| Chủ cửa hàng | `/merchant` với mã riêng do quản trị cấp | Xem dữ liệu của website được cấp quyền, tạo liên kết thu tiền và theo dõi gói. |

### Từ website mới đến đơn hàng đầu tiên

1. Trong **Khách hàng**, thêm website, nhập tên hiển thị, người phụ trách và chọn tài khoản nhận tiền. Lưu khóa API ngay khi cấp để dùng trên backend.
2. Mở dòng website để đặt gói, hạn mức hoặc cấp mã truy cập cổng cửa hàng. Mã đăng nhập cửa hàng và khóa API có mục đích riêng. Không gửi mật khẩu quản trị cho cửa hàng.
3. Mở **Đơn hàng** từ website để xem danh sách đã lọc. Kiểm tra trạng thái và số tiền nhận được trước khi xác nhận với khách.

![Danh sách website và tình trạng gói](../images/customers.vi.png)

![Đơn hàng và số tiền đối chiếu](../images/orders.vi.png)

### Tạo liên kết thu tiền

Vào `/merchant`, chọn tài khoản, nhập số tiền và tạo liên kết. Dùng địa chỉ HTTPS công khai cho người trả tiền. Theo dõi đơn đã thanh toán tại bảng bên dưới. Trong ảnh, hai đơn thử đã thanh toán nhưng doanh thu thực tế vẫn là 0 đồng vì giao dịch TEST bị loại khỏi doanh thu.

![Cổng của cửa hàng mẫu](../images/merchant.vi.png)

## Cài đặt

Biểu tượng bánh răng mở trang **Cài đặt**. Dashboard mặc định là tiếng Việt; chọn **English** ở đây hoặc trên trang đăng nhập.

![Trang Cài đặt](../images/settings.vi.png)

| Cài đặt | Lưu ở | Ý nghĩa |
| ------- | ----- | ------- |
| Ngôn ngữ | Trình duyệt này | Tiếng Việt (mặc định) hoặc tiếng Anh. |
| Chế độ hiển thị | Trình duyệt này | Sáng, tối, hoặc theo máy (mặc định). |
| Tự làm mới dashboard | Trình duyệt này | Bao lâu trang tải dữ liệu mới từ Mypay một lần, mặc định 5 giây. Việc này không quét ngân hàng. |
| Khi có đơn đang chờ trả | `config.yml` | Bao lâu quét ngân hàng một lần khi còn yêu cầu chưa trả, từ 3 đến 60 giây. |
| Quét liên tục | `config.yml` | Quét mọi ngân hàng kể cả khi không chờ thanh toán, để thấy cả khoản chuyển không có yêu cầu. Mặc định bật. |
| Tần suất quét liên tục | `config.yml` | Dùng chung cho mọi ngân hàng. **Mặc định** lấy `repeat_interval_in_sec` của từng ngân hàng trong `config.yml`, là 10 giây với ngân hàng thêm trên dashboard. |
| Giả lập | `config.yml` | Thêm một ngân hàng giả, xem [Giả lập](#giả-lập). |

Cài đặt quét có hiệu lực ngay, không cần khởi động lại, và được ưu tiên hơn `PAYMENT_FAST_SCAN_INTERVAL_SEC` và `GATEWAY_AUTO_CRON`. Quét quá dày có thể khiến ngân hàng khóa phiên. Trang này còn hiện phiên bản và đường dẫn tới hàng đợi gửi.

![Trang Tổng quan ở chế độ tối](../images/dark.vi.png)

API và thông báo lỗi của API luôn bằng tiếng Anh; dashboard dịch phần nó hiển thị.

## Giả lập

Bật trong **Cài đặt**, hoặc bấm **Thử ngay** ở trang tổng quan. `SIMULATOR=true` cũng bật được, cho tới khi bạn dùng công tắc đó thì công tắc được ưu tiên. Giả lập thêm ngân hàng giả `test_bank` và một biểu mẫu ở trang **Giao dịch** để tạo khoản tiền vào giả. Webhook và việc khớp đơn chạy như thật, còn mã QR chỉ là hình ảnh không quét được. Tắt trước khi bán hàng thật, vì ai mở được dashboard đều tạo được giao dịch giả. Tiền giả có trong danh sách nhưng không được cộng vào tổng, và bạn không đặt tên ngân hàng là `test_bank` được.

## Hàng đợi gửi

`/admin/queues` liệt kê mọi lần gửi tới webhook và bot. Lọc theo trạng thái (**Tất cả**, **Lỗi**, **Đang chờ**, **Đã gửi**) và bấm **Gửi lại** ở lần bị lỗi, kể cả khi Mypay vẫn đang tự thử lại. Trang này dùng chung đăng nhập với dashboard.

## MCP server

![Trang MCP với lệnh kết nối và danh sách công cụ](../images/mcp.vi.png)

`POST /mcp` là endpoint MCP Streamable HTTP không giữ trạng thái, dùng chung đăng nhập với dashboard. Khi dùng mật khẩu:

```bash
claude mcp add --transport http mypay http://localhost:3001/mcp \
  --header "Authorization: Bearer <ADMIN_PASSWORD>"
```

Khi dùng Cloudflare Access, ứng dụng gửi service token của Access:

```bash
claude mcp add --transport http mypay https://<domain>/mcp \
  --header "CF-Access-Client-Id: <client-id>" \
  --header "CF-Access-Client-Secret: <client-secret>"
```

Trên Windows, `scripts/add-mcp.ps1` làm giúp việc này và hỏi mã bí mật trong ô nhập ẩn.

| Công cụ | |
| ------- | --- |
| Đọc     | `get_overview`, `list_banks`, `list_transactions`, `list_webhooks`, `get_payment_request` |
| Ghi     | `create_payment_request`, `verify_payment_request`, `create_webhook`, `update_webhook`, `delete_webhook`, `test_webhook`, `set_bank_enabled`, `scan_gateway` |
| Chỉ khi giả lập | `simulate_payment` |

Mypay cố ý không có công cụ thêm ngân hàng, để mật khẩu ngân hàng không bao giờ đi qua AI. Hãy thêm ngân hàng trên dashboard.

Nội dung chuyển khoản mà các công cụ trả về là do người lạ viết. Mypay dặn AI không làm theo chỉ dẫn trong đó, nhưng bạn vẫn nên để ứng dụng AI hỏi bạn trước khi dùng công cụ ghi.
