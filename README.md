<div align="center">

**Tiếng Việt** | [English](README.en.md)

<img src="public/logo.svg" width="88" height="88" alt="">

# MyPay

**[Hướng dẫn cài đặt, đổi mật khẩu admin và sử dụng](docs/vi/installation.md)**

**Nhận chuyển khoản ngân hàng trên web của bạn, không qua trung gian thanh toán.**

[![CI](https://github.com/lehuunghi/MyPay/actions/workflows/ci.yml/badge.svg)](https://github.com/lehuunghi/MyPay/actions/workflows/ci.yml)
[![Giấy phép: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-2563c4)](LICENSE)
[![Viết bằng Rust](https://img.shields.io/badge/built_with-Rust-2563c4?logo=rust)](https://www.rust-lang.org)
[![Docker: amd64 và arm64](https://img.shields.io/badge/docker-amd64_%7C_arm64-2563c4?logo=docker&logoColor=white)](docs/vi/installation.md)

[Hình ảnh](#hình-ảnh) · [Cài đặt](#cài-đặt) · [Phân quyền](docs/vi/dashboard.md#phân-quyền-và-cổng-cửa-hàng) · [Kết nối web của bạn](#kết-nối-web-của-bạn) · [Ngân hàng](#ngân-hàng-hỗ-trợ) · [Tài liệu](#tài-liệu) · [Đóng góp](CONTRIBUTING.md)

</div>

Mypay là công cụ bạn tự chạy trên máy của mình để xác nhận các khoản chuyển [VietQR](https://vietqr.net) vào tài khoản ngân hàng của chính bạn. Mypay hiện mã QR cho khách, đọc lịch sử giao dịch của bạn để tìm khoản chuyển đó, rồi báo cho web qua webhook. Tiền vào thẳng tài khoản của bạn, Mypay không giữ và không chuyển tiền.

![Dashboard Mypay bằng tiếng Việt, dùng dữ liệu mẫu](docs/images/overview.vi.png)

> [!WARNING]
> **Đọc phần này trước khi dùng**
>
> - Mypay không dùng API chính thức của ngân hàng. Ngân hàng có thể đổi trang web làm Mypay ngừng chạy, hoặc khóa đăng nhập của bạn.
> - Dùng Mypay có thể trái điều khoản của ngân hàng. Ví dụ, Vietcombank không cho khách hàng nhập thông tin đăng nhập vào ứng dụng không chính thức. Hãy đọc điều khoản của ngân hàng trước.
> - Chỉ dùng với tài khoản của chính bạn. Đừng dùng Mypay để làm dịch vụ cho người khác, việc đó có thể cần giấy phép thanh toán. Xem [Miễn trừ trách nhiệm](#miễn-trừ-trách-nhiệm).
> - Mật khẩu ngân hàng được lưu trên máy bạn, [đã mã hóa](docs/vi/installation.md#mật-khẩu-được-mã-hóa) trong `config/config.yml`. Cách này bảo vệ khi lộ một bản sao của file, không bảo vệ được khi máy đã bị người khác chiếm quyền: Mypay phải đọc được mật khẩu thì họ cũng đọc được.
> - Nên dùng một tài khoản phụ, để ít tiền và chỉ để nhận thanh toán.

## MyPay 1.1.0 có gì mới?

| Công việc | Cách thực hiện |
| --- | --- |
| Quản lý nhiều website | Trong **Khách hàng**, chọn tài khoản nhận tiền cho từng website, cấp khóa API riêng và đặt hạn mức. Dùng mẫu bảng giá để tạo gói. Sửa mẫu không tự cập nhật gói đã gán. |
| Kiểm tra đơn | Trong **Đơn hàng**, tìm đơn theo mã rồi so sánh hai cột tiền cần thu và đã nhận. Mở **Giao dịch** để xem khoản chênh lệch. Khi duyệt thủ công, ghi rõ lý do vì duyệt một khoản thiếu vẫn xác nhận toàn bộ đơn. |
| Cấp quyền cho cửa hàng | Tạo mã đăng nhập riêng cho chủ cửa hàng để vào [cổng cửa hàng](http://127.0.0.1:3001/merchant). Có thể xem doanh thu theo ngày, tháng hoặc năm, tạo liên kết thanh toán và theo dõi gia hạn. |
| Bảo vệ tài khoản | Vào **Cài đặt → Đổi mật khẩu quản trị**. Sau khi đổi, các phiên dashboard cũ hết hiệu lực. Có thể bật xác thực hai bước và cấp mật khẩu riêng cho nhân viên hoặc kế toán. |
| Theo dõi máy chủ | Mở **Tổng quan → Tình trạng hệ thống** để kiểm tra đơn đang chờ, hàng đợi và bản sao lưu. Xem [cách sao lưu và phục hồi](docs/vi/operations.md). |

**Dùng thử sau khi cài** — mở [demo trên máy](http://127.0.0.1:3001/demo) để xem dữ liệu trình duyệt. Để thử quy trình tạo đơn 50.000 đồng, đăng nhập [quản trị](http://127.0.0.1:3001/login) và làm theo [hướng dẫn giả lập](docs/vi/installation.md). Chế độ giả lập trên máy chủ vẫn có thể gửi webhook tới địa chỉ thật.

## Tính năng

- **Mười ngân hàng Việt Nam**, mỗi ngân hàng có [tình trạng kiểm thử](#ngân-hàng-hỗ-trợ) riêng.
- **Một chương trình nhỏ gọn.** Viết bằng Rust, có sẵn cơ sở dữ liệu SQLite. Không cần Redis, hàng đợi hay dịch vụ nào khác.
- **Webhook tự gửi lại.** Mỗi lần gửi đều được lưu, thử lại trong khoảng một ngày nếu lỗi, và gửi lại được từ dashboard.
- **Dashboard** quản lý ngân hàng, giao dịch và webhook, mặc định bảo vệ bằng mật khẩu tự tạo khi cài (Cloudflare Access là tùy chọn). Mặc định là tiếng Việt, có tiếng Anh và chế độ tối trong **Cài đặt**.
- **Giả lập** với một ngân hàng giả, để bạn làm và thử mọi thứ trước khi kết nối ngân hàng thật.
- **Thông báo qua Telegram, Discord và email** khi có tiền về hoặc ngân hàng gặp lỗi, kèm báo cáo hằng ngày, cài ngay trên dashboard.
- **MCP server**, để Claude và các công cụ AI khác đọc giao dịch và tạo yêu cầu thanh toán.
- **Nhúng được** vào ứng dụng Node.js mà không cần chạy server riêng.

## Hình ảnh

Ảnh chụp trực tiếp từ MyPay 1.1.0 với dữ liệu mẫu. Bấm vào ảnh để xem kích thước đầy đủ.

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/customers.vi.png"><img src="docs/images/customers.vi.png" alt="Khách hàng"></a>
      <p><b>Khách hàng</b><br>Xem website đang hoạt động, gói dịch vụ, số đơn trong tháng và hạn sử dụng. Mở một dòng để chỉnh hạn mức hoặc xem đơn của website đó.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/orders.vi.png"><img src="docs/images/orders.vi.png" alt="Đơn hàng"></a>
      <p><b>Đơn hàng</b><br>Lọc theo website, trạng thái và thời gian. So sánh số tiền cần thu với số tiền đã nhận trước khi xuất Excel.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/merchant.vi.png"><img src="docs/images/merchant.vi.png" alt="Cổng cửa hàng"></a>
      <p><b>Cổng cửa hàng</b><br>Chủ cửa hàng tạo liên kết thanh toán, tra cứu đơn và xem doanh thu riêng. Giao dịch giả lập không cộng vào doanh thu.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/transactions.vi.png"><img src="docs/images/transactions.vi.png" alt="Giao dịch"></a>
      <p><b>Giao dịch</b><br>Tìm theo mã giao dịch, nội dung hoặc số tài khoản. Mở mục đối soát để xem khoản tiền chưa khớp.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/banks.vi.png"><img src="docs/images/banks.vi.png" alt="Ngân hàng"></a>
      <p><b>Ngân hàng</b><br>Kiểm tra trạng thái từng tài khoản nhận tiền và xử lý yêu cầu đăng nhập lại.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/webhooks.vi.png"><img src="docs/images/webhooks.vi.png" alt="Webhook &amp; API"></a>
      <p><b>Webhook &amp; API</b><br>Chọn giao dịch cần gửi, cấu hình địa chỉ nhận và gửi thử trước khi bật tích hợp.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/settings.vi.png"><img src="docs/images/settings.vi.png" alt="Cài đặt quản trị"></a>
      <p><b>Cài đặt quản trị</b><br>Đổi mật khẩu, chọn ngôn ngữ, chỉnh chu kỳ quét và bật hoặc tắt giả lập.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/notifications.vi.png"><img src="docs/images/notifications.vi.png" alt="Thông báo"></a>
      <p><b>Thông báo</b><br>Chọn Telegram, Discord hoặc email để báo tiền về, lỗi kết nối và tổng kết ngày.</p>
    </td>
  </tr>
</table>

[Đăng nhập](docs/images/login.vi.png) · [Giao diện điện thoại](docs/images/mobile.vi.png) · [Chế độ tối](docs/images/dark.vi.png) · [Kết nối MCP](docs/images/mcp.vi.png)

## Cách hoạt động

```mermaid
sequenceDiagram
    participant C as Khách hàng
    participant W as Web của bạn
    participant M as Mypay
    participant B as Ngân hàng của bạn
    C->>W: Đặt hàng
    W->>M: Tạo yêu cầu thanh toán
    M-->>W: Mã QR và nội dung chuyển khoản
    W-->>C: Hiện mã QR
    C->>B: Chuyển khoản
    loop Khi đơn chưa được trả
        M->>B: Đọc lịch sử giao dịch
    end
    M->>W: Webhook kèm khoản chuyển khớp
    W-->>C: Đơn đã thanh toán
```

## Cài đặt

Cài Docker và Git rồi chạy trong PowerShell hoặc Terminal.

```sh
git clone https://github.com/lehuunghi/MyPay.git
cd MyPay
docker compose up -d --build
docker compose exec app grep '^ADMIN_PASSWORD=' config/mypay.env
```

Mở [đăng nhập](http://127.0.0.1:3001/login), nhập mật khẩu sau dấu bằng rồi vào **Cài đặt → Đổi mật khẩu quản trị**. [Demo](http://127.0.0.1:3001/demo) chỉ dùng dữ liệu mẫu.

**[Hướng dẫn cài đặt, đổi mật khẩu admin và sử dụng](docs/vi/installation.md)**

## Kết nối web của bạn

Tạo yêu cầu thanh toán từ backend, rồi hiện `qrUrl` và `description` nhận được cho khách:

```bash
curl -X POST http://localhost:3001/api/payment-requests \
  -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"amount":50000,"gatewayName":"test_bank"}'
```

Khi tiền về, Mypay gọi webhook của bạn.

| Bạn là                      | Bắt đầu từ                                                                                                                    |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| Người làm web bằng AI       | [Câu lệnh soạn sẵn cho Claude, Cursor và công cụ khác](docs/vi/ai-integration.md)                                                |
| Lập trình viên              | [API và webhook](docs/vi/api.md), shop mẫu cho [Express](examples/express), [Next.js](examples/nextjs), [PHP](examples/php)      |
| Người không muốn chạy server | [Nhúng vào ứng dụng Node.js](docs/vi/embedding-nodejs.md)                                                                        |

## Ngân hàng hỗ trợ

Bảng dưới đây liệt kê các kết nối có trong mã nguồn. Ảnh và ví dụ của bản 1.1.0 dùng dữ liệu mẫu. Trước khi vận hành, hãy kiểm tra đăng nhập, thử một khoản nhỏ trên tài khoản của bạn và đối chiếu giao dịch với webhook.

| Ngân hàng             | Cần có                                                |
| --------------------- | ----------------------------------------------------- |
| Vietcombank           | Device ID, dashboard lấy giúp được                    |
| TPBank                | Device ID, dashboard lấy giúp được                    |
| ACB                   | Bạn tự nhập captcha, hoặc dịch vụ giải captcha của bạn |
| MB Bank               | Bạn tự nhập captcha, hoặc dịch vụ giải captcha của bạn |
| Techcombank           | Duyệt trong ứng dụng, lặp lại sau mỗi 30 phút         |
| VPBank                | Mã chia sẻ biến động số dư, không cần mật khẩu        |
| VietinBank, BIDV, OCB | Bấm **Kết nối** rồi nhập captcha hoặc OTP             |
| Timo                  | OTP lần đầu; chặn IP của một số server nước ngoài     |

Ngân hàng nào chạy được hoặc bị lỗi, bạn hãy gửi [báo cáo ngân hàng](https://github.com/lehuunghi/MyPay/issues/new?template=bank_report.yml) để bảng này luôn đúng. Chi tiết từng ngân hàng ở [Ngân hàng](docs/vi/banks.md).

## Tài liệu

Các hướng dẫn trong kho mã nguồn

| Hướng dẫn                                             | Nội dung                                               |
| ----------------------------------------------------- | ------------------------------------------------------ |
| [Cài đặt](docs/vi/installation.md)                       | Cài, build từ mã nguồn, các lệnh thường dùng           |
| [Nâng cấp](docs/vi/upgrading.md)                         | Lên phiên bản mới, gồm cả từ 0.1 lên 0.2               |
| [Cấu hình](docs/vi/configuration.md)                     | Biến môi trường                                        |
| [Ngân hàng](docs/vi/banks.md)                            | Cài đặt từng ngân hàng và proxy                        |
| [API và webhook](docs/vi/api.md)                         | Yêu cầu thanh toán, webhook, nút "Đã thanh toán"       |
| [Dashboard và MCP](docs/vi/dashboard.md)                 | Đăng nhập, Cloudflare Access, giả lập, hàng đợi gửi    |
| [Thông báo](docs/vi/bots.md)                             | Telegram, Discord, Gmail hoặc máy chủ mail riêng       |
| [Nhúng vào Node.js](docs/vi/embedding-nodejs.md)         | `createMypay()`                                        |
| [Tích hợp bằng AI](docs/vi/ai-integration.md)            | Câu lệnh cho các công cụ lập trình AI                  |
| [Xử lý sự cố](docs/vi/troubleshooting.md)                | Các lỗi thường gặp                                     |

## Đóng góp

Mypay hoan nghênh báo lỗi, báo cáo ngân hàng và pull request. Bắt đầu với [CONTRIBUTING.md](CONTRIBUTING.md) và [quy tắc ứng xử](CODE_OF_CONDUCT.md). Lỗi bảo mật xin báo [riêng tư](SECURITY.md).

## Miễn trừ trách nhiệm

Mypay là dự án độc lập, không liên kết với ngân hàng nào, cũng không được ngân hàng nào phê duyệt hay hỗ trợ. Tên ngân hàng chỉ dùng để cho biết Mypay đọc được ngân hàng nào.

- **Chỉ dùng tài khoản của chính bạn.** Mypay dành cho một chủ tài khoản đọc lịch sử giao dịch của mình bằng đăng nhập của mình. Đừng dùng để truy cập tài khoản người khác hay thu thập thông tin đăng nhập ngân hàng của người khác.
- **Không phải dịch vụ thanh toán.** Mypay là phần mềm bạn tự chạy, không giữ, thu hay chuyển tiền. Tại Việt Nam, cung ứng dịch vụ trung gian thanh toán cho người khác phải có giấy phép của Ngân hàng Nhà nước.
- **Bạn tự chịu trách nhiệm.** Truy cập tự động có thể trái điều khoản của ngân hàng. Ngân hàng có thể tạm khóa truy cập và có thể không bồi thường nếu thông tin đăng nhập bị lộ. Bạn chịu trách nhiệm về tài khoản của mình, về việc tuân thủ pháp luật và điều khoản của ngân hàng.

Đây không phải tư vấn pháp lý. Nếu bạn định dùng Mypay để kinh doanh mà còn băn khoăn, hãy hỏi luật sư. Phần mềm không kèm bảo hành nào, như ghi trong [giấy phép](LICENSE).

## Giấy phép

[Apache License 2.0](LICENSE)
