# API và webhook

## Một khoản thanh toán được xác nhận thế nào

### Khi đang chờ thanh toán

1. Kết nối ngân hàng trên dashboard. Với VietinBank, BIDV, OCB và Timo, bấm **Kết nối** để xác thực đăng nhập.
2. Backend của bạn gọi `GET /api/payment-requests/targets` và chọn một `gatewayName`.
3. Backend gửi `amount` và `gatewayName` tới `POST /api/payment-requests`, lưu `id` nhận được cùng đơn hàng và hiện ảnh `qrUrl` cho khách.
4. Khi yêu cầu chưa được trả, Mypay quét ngân hàng đó mỗi 5 giây theo mặc định. Nếu ngân hàng liên tục lỗi, khoảng nghỉ tăng dần tới 60 giây.
5. Backend đọc `GET /api/payment-requests/:id`. Trạng thái thành `success` khi có khoản chuyển khớp tất cả:
   - tài khoản nhận,
   - số tiền,
   - nội dung chuyển khoản,
   - thời gian không sớm hơn hai phút trước khi tạo yêu cầu. Nếu ngân hàng chỉ cho biết ngày thì tính cả ngày đó.

   Mỗi giao dịch chỉ thanh toán cho một yêu cầu.

Mọi lần gọi ở bước 2 đến 5 đều cần `Authorization: Bearer <GATEWAY_API_TOKEN>`. Chỉ gọi API từ backend và không bao giờ để lộ token này ra trình duyệt.

Mypay chuyển mọi giao dịch mới qua bộ lọc của webhook và bot, nên một thông báo có thể thuộc về đơn khác.

Yêu cầu hết hạn sau 15 phút (trạng thái thành `expired`). Máy chủ lưu đơn vào SQLite và quét tiếp đơn còn hạn sau khi khởi động lại. Bộ nhớ đệm giữ tối đa 20.000 yêu cầu và trả 429 khi vượt quá, nên đừng để robot tạo đơn trên web của bạn. Số tiền hợp lệ từ `2,000` đến `9,999,999,999,999` VND.

### Tạo đơn an toàn và đối soát

Khi tạo đơn, gửi thêm header `Idempotency-Key` gồm 1–128 ký tự ASCII hiển thị, không chứa khoảng trắng. Dùng một khóa riêng cho mỗi đơn trên toàn máy chủ. Khi gửi lại cùng khóa, số tiền và gateway, bạn nhận lại đơn cũ, kể cả khi đã hết hạn. Đổi số tiền hoặc gateway với khóa cũ sẽ trả HTTP 409.

Mở **Giao dịch → Đối soát thanh toán**. Đơn có thể có thêm trường `reviewReasons` với các lý do đang chờ xử lý. Các lý do gồm `underpaid` (thiếu), `overpaid` (thừa), `late_payment` (đến hoặc phát hiện sau hạn), `ambiguous` (nhiều mã), `invalid_time` (thời gian bất thường), `duplicate` (chuyển thêm). Chỉ khoản chuyển đúng ngân hàng, tài khoản và có mã đơn Mypay mới vào danh sách. Bật quét liên tục để phát hiện khoản chuyển sau khi đơn hết hạn.

- `GET /api/admin/reviews` trả tối đa 100 mục. Dùng `before=<id>` để xem mục cũ hơn và `history=true` để xem lịch sử.
- `POST /api/admin/reviews/:id` nhận `{"decision":"approve","note":"Đã kiểm tra sao kê"}` hoặc `dismiss`. Quản trị viên và kế toán có quyền xử lý. Bắt buộc nhập lý do từ 1 đến 500 ký tự. Lưu ý rằng duyệt khoản thiếu vẫn xác nhận toàn bộ đơn. Các khoản chuyển không tự cộng dồn.

Quyết định duyệt cập nhật trạng thái đơn Mypay thành `success` và ghi người xử lý, thời gian, lý do. Hệ thống không hoàn tiền hay gửi lại webhook khi duyệt. Kiểm tra đơn qua API và đồng bộ cửa hàng riêng. Đơn và nhật ký được giữ trong SQLite sau khi lịch sử giao dịch hết hạn 180 ngày. Khi bản ghi giao dịch gốc đã bị xóa, chỉ có thể bỏ qua mục đối soát.

### Quét liên tục

Mặc định mỗi gateway còn đọc lịch sử mỗi `repeat_interval_in_sec` (10 giây với ngân hàng thêm trên dashboard), nên khoản chuyển không có yêu cầu cũng được tìm thấy. Đổi tần suất hoặc tắt trong **Cài đặt** trên dashboard, hoặc bằng `GATEWAY_AUTO_CRON=false`. Ngân hàng đang cần bạn đăng nhập thì được để yên tới khi bạn đăng nhập.

### Khi web không gọi được vào Mypay

Web trên internet không gọi được vào Mypay trên máy cá nhân của bạn, nhưng Mypay gọi ra web thì được. Vì vậy hãy bỏ qua `POST /api/payment-requests`:

1. Web tự tạo mã cho đơn hàng, ví dụ `PAY7K2M9XQAB1`, và lưu cùng số tiền.
2. Web hiện ảnh QR có cả hai, dùng [mã BIN](banks.md#các-ngân-hàng-hỗ-trợ) và số tài khoản của bạn:

   ```text
   https://img.vietqr.io/image/970436-ACCOUNT_NUMBER-compact2.png?amount=50000&addInfo=PAY7K2M9XQAB1
   ```

3. Web chờ [webhook](#webhook), rồi tìm đơn theo mã và số tiền.

Giữ **Quét liên tục** bật trong **Cài đặt**, vì Mypay không biết lúc nào có đơn đang chờ. Trang **Webhook & API** trên dashboard có sẵn lời nhắn cho công cụ AI để làm hết các bước này, đã điền tài khoản của bạn.

## VietQR

`qrUrl` là một VietQR Quick Link:

```text
https://img.vietqr.io/image/<BANK_ID>-<ACCOUNT_NO>-qr_only.png
```

Khách phải chuyển đúng số tiền với đúng `description`. Muốn kiểm tra ngay, gọi `POST /api/payment-requests/:id/verify`. Các biến sau giới hạn tổng thời gian, khoảng nghỉ và số lần đọc của một lần xác nhận:

```dotenv
PAYMENT_CHECK_TIMEOUT_SEC=30
PAYMENT_CHECK_INTERVAL_SEC=15
PAYMENT_CHECK_MAX_ATTEMPTS=2
```

Nếu lần đọc đầu không thấy gì, Mypay chờ rồi đọc lại. Nếu chính ngân hàng bị lỗi, yêu cầu báo lỗi đó thay vì "không tìm thấy".

Mỗi lần `verify` ghi một dòng `PaymentCheck` vào nhật ký, gồm gateway, lần thử, số giao dịch đã đọc và có khớp hay không. Quét nhanh chỉ ghi khi có khoản khớp. Dòng này không bao giờ chứa mật khẩu, token hay nội dung chuyển khoản.

## API

Các địa chỉ này cần `Authorization: Bearer <GATEWAY_API_TOKEN>`, thiếu thì trả 401. Lỗi có dạng `{"message": "..."}`.

### Thanh toán

| Phương thức | Địa chỉ                         | Công dụng                                  |
| ------ | ---------------------------------- | ------------------------------------------ |
| `GET`  | `/payments`                        | Các giao dịch đã lưu, tối đa 500.          |
| `GET`  | `/api/payment-requests/targets`    | Các tài khoản nhận được tiền qua VietQR.   |
| `POST` | `/api/payment-requests`            | Tạo yêu cầu thanh toán.                    |
| `GET`  | `/api/payment-requests/:id`        | Đọc trạng thái một yêu cầu.                |
| `POST` | `/api/payment-requests/:id/verify` | Đọc lịch sử ngân hàng và kiểm tra yêu cầu. |

```bash
curl -X POST http://localhost:3001/api/payment-requests \
  -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"amount":50000,"gatewayName":"mb_bank_1"}'
```

### Gateway

Tạm dừng quét một gateway trong số giây cho trước:

```bash
curl -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  'http://localhost:3001/gateways/stop-gate?name=mb_bank_1&time_in_sec=600'
```

Lệnh này chỉ ảnh hưởng việc quét liên tục; các lần kiểm tra theo yêu cầu vẫn gọi ngân hàng. Hết giờ tạm dừng, gateway đó được quét lại kể cả khi `GATEWAY_AUTO_CRON=false`. Lần tạm dừng mới thay cho lần đang chạy.

Quét một gateway ngay:

```bash
curl -X POST -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' -d '{"name":"mb_bank_1"}' \
  http://localhost:3001/gateways/scan
```

Kết quả là `{"payments":[...]}`, 400 nếu thiếu tên, 404 nếu không có gateway đó, hoặc 429 kèm `retryAfterSeconds` nếu gọi lại trong vòng 15 giây, kể cả sau khi bị lỗi. Lệnh này chỉ trả về danh sách: không lưu gì và không gửi webhook.

## Webhook

![Trang Webhook & API](../images/webhooks.vi.png)

Thêm webhook trên dashboard hoặc trong `config/config.yml`:

```yml
webhooks:
  local_webhook:
    url: 'http://localhost:4000/api/payment/callback'
    token: 'local-webhook-token'
    conditions:
      content_regex: '.*'
      account_regex: '.*'
```

Webhook chỉ nhận giao dịch khớp cả hai regex. Nếu regex viết sai, Mypay không khởi động và ghi rõ regex đó trong log. Mypay gửi JSON này trong một yêu cầu `POST`:

```json
{
  "token": "local-webhook-token",
  "payment": {
    "transaction_id": "mbbank-FT26163080804748",
    "amount": 50000,
    "content": "PAYABC234XYZ",
    "date": "2026-06-12T12:00:00.000Z",
    "gate": "MBBANK",
    "account_receiver": "0123456789"
  }
}
```

Các lần gửi được lưu trong `config/mypay.db` và thử lại tới khi server của bạn trả về mã 2xx: 9 lần trong khoảng một ngày, giãn cách tăng dần từ 1 phút tới 12 giờ. Mypay không đi theo chuyển hướng, nên hãy nhập địa chỉ cuối cùng. Ngoài mạng nội bộ, hãy dùng `https://` vì token nằm trong yêu cầu. Hãy kiểm tra `token`, và bỏ qua `transaction_id` đã xử lý. Nếu ngân hàng dùng lại một mã tham chiếu cho giao dịch khác, Mypay thêm ngày và số tiền vào mã (`...#20261225-50000`) để mã không bị trùng. [AGENTS.md](../../AGENTS.md#webhook) có đủ quy tắc để nhận webhook an toàn.

### Thử webhook trên máy của bạn

Server Node.js nhỏ này in ra mọi webhook nhận được. Chỉ dùng để thử trên máy.

```bash
node -e "
const http = require('http');
http.createServer((req, res) => {
  let body = '';
  req.on('data', (data) => body += data);
  req.on('end', () => {
    console.log('WEBHOOK:', body);
    res.writeHead(200);
    res.end('OK');
  });
}).listen(4000, '0.0.0.0', () => console.log('Listening on port 4000'));
"
```

Để nó chạy và kiểm tra từ cửa sổ lệnh thứ hai:

```bash
curl -i -X POST http://localhost:4000/api/payment/callback \
  -H 'Content-Type: application/json' \
  -d '{"token":"local-webhook-token","payment":{"amount":20000,"content":"PAYTEST"}}'
```

Cửa sổ thứ nhất sẽ in ra:

```text
WEBHOOK: {"token":"local-webhook-token","payment":{"amount":20000,"content":"PAYTEST"}}
```

Địa chỉ webhook đúng tùy vào nơi mỗi bên chạy:

| Mypay chạy    | Nơi nhận chạy                  | Địa chỉ                                             |
| ------------- | ------------------------------ | --------------------------------------------------- |
| Trên máy      | Trên máy                       | `http://localhost:4000/...`                         |
| Trong Docker  | Trên máy                       | `http://host.docker.internal:4000/...`              |
| Trong Docker  | Cùng dự án Compose             | `http://<tên dịch vụ>:4000/...`                     |

Bên trong container, `localhost` là chính container đó. Các file Compose trong repo này đã khai báo sẵn `host.docker.internal` trên Linux. Sau khi sửa `config/config.yml`, chạy `docker compose restart app` (Docker) hoặc `./mypay install` (ứng dụng).

Token cần ít nhất 16 ký tự; nút **Tạo** trên dashboard sinh sẵn một token. Token ngắn hơn từ bản cũ vẫn dùng được, nhưng nên thay, vì ai cũng có thể thử token ở `/api/public/check`. Khi chuyển webhook sang máy chủ hoặc cổng khác, hãy nhập cả token mới.

## Nút "Đã thanh toán"

`POST /api/public/check` cho backend của bạn hỏi xem một đơn đã được trả chưa. Có hai lớp bảo vệ:

- Mypay: `Authorization: Bearer <token của webhook>`. Câu trả lời chỉ xét các giao dịch khớp `content_regex` và `account_regex` của webhook đó.
- Cloudflare Access, nếu bạn dùng: một ứng dụng riêng cho `/api/public` với chính sách Service Auth và service token cho bên bán (header `CF-Access-Client-Id` và `CF-Access-Client-Secret`). Token đó không mở được dashboard, API quản trị hay `/mcp`.

```bash
curl -X POST http://localhost:3001/api/public/check \
  -H "Authorization: Bearer $WEBHOOK_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"content":"PAY7K2M9XQAB","amount":50000}'
```

Mã đơn cần ít nhất 6 chữ cái hoặc chữ số. `DH1234` không bị nhầm với `DH12345`, nhưng vẫn nên đặt mọi mã dài bằng nhau, để không mã nào nằm trong mã khác. Giao dịch đã thanh toán cho một mã sẽ không được tính cho mã khác. Mypay tìm mã này trong nội dung đã chuẩn hóa của các khoản chuyển trong 24 giờ qua có đúng số tiền. Kết quả được dùng lại trong 10 giây. Sau mỗi lần gọi, Mypay quét thêm 5 phút (mặc định mỗi 5 giây), nên khoản chuyển tới muộn hơn vẫn kích hoạt webhook.

Câu trả lời là `{"paid": true, "payment": {...}}` hoặc `{"paid": false, "payment": null}`; 401 nếu sai token, 400 nếu dữ liệu không hợp lệ, 503 nếu chưa tìm thấy giao dịch và ít nhất một ngân hàng cần kiểm tra bị lỗi. Nếu dùng Cloudflare Access, `scripts/test-public-check.ps1` thử cả hai lớp mà không hiện token ra màn hình.

Máy chủ lưu mã đơn đã nhận giao dịch trong SQLite. Nội dung có nhiều mã QR Mypay khác nhau cần đối soát thủ công. API kiểm tra công khai dùng giới hạn 24 giờ theo dấu thời gian ngân hàng, kể cả khi chỉ có ngày.

## Quản lý đơn và báo cáo

Mở **Đơn hàng** để tra theo mã đơn, ID đơn, ID giao dịch đã ghi nhận hoặc tên cổng. Mỗi trang có tối đa 50 đơn. Chọn **Chờ đối soát** để lọc các đơn cần xử lý. Nhấn nhãn trên dòng tương ứng để mở giao dịch. Cột đã nhận hiển thị khoản đã gán cho đơn. Khoản chờ duyệt nằm trong phần đối soát.

- `GET /api/admin/orders` nhận `query`, `status`, `from`, `to`, `before`. Trạng thái có thể là `pending`, `success`, `failed`, `expired` hoặc `review`. Lọc ngày tạo theo giờ Việt Nam (YYYY-MM-DD). Trang API trả thêm dòng thứ 51 nếu còn dữ liệu. Dùng `cursor` của dòng thứ 50 làm `before` cho trang tiếp.
- `GET /api/admin/orders.xlsx` xuất tối đa 10.000 đơn theo bộ lọc, gồm cột phân biệt TEST và Live. Bỏ `before` để xuất từ đơn mới nhất. Biểu đồ dòng tiền dựa trên giao dịch thật theo ngày nhận nên có thể khác báo cáo đơn theo ngày tạo.
- `GET /api/admin/events` dùng SSE để báo có thay đổi. Trình duyệt tải lại dữ liệu qua API và tự kết nối lại. Tắt tự làm mới cũng tắt luồng này.
- Trong hàng đợi, quản trị viên có thể gửi lại webhook đã thành công đến đích hiện tại sau khi xác nhận. Kiểm tra đích và khả năng chống trùng của cửa hàng trước khi gửi lại.

### Chữ ký webhook

Đặt `WEBHOOK_SIGNING_KEYS` trên máy chủ thành một đối tượng JSON ánh xạ tên webhook tới khóa bí mật riêng, ví dụ `{"shop_1":"<khóa ngẫu nhiên riêng ít nhất 32 byte>"}`. Đặt cùng khóa vào `MYPAY_SIGNING_KEY` của cửa hàng. Không dùng token trong nội dung làm khóa ký. Khởi động lại sau khi đổi cấu hình.

Với webhook đã cấu hình khóa, Mypay gửi `X-Mypay-Timestamp` (giây Unix) và `X-Mypay-Signature` bằng `v1=` nối chuỗi hex chữ thường của HMAC-SHA256 trên dấu thời gian, dấu chấm và nguyên văn byte nội dung HTTP. Ba ví dụ cửa hàng kiểm tra chữ ký, độ lệch tối đa 300 giây, token và ID giao dịch. Thiếu khóa thì tiếp tục dùng cách xác thực cũ. Đồng bộ giờ máy chủ và dùng HTTPS.

## Website và liên kết thanh toán (bản thử nghiệm 0.6)

Quản trị viên mở **Khách hàng → Thêm website**. Cấp mã đăng nhập riêng cho chủ cửa hàng theo hướng dẫn bên dưới. Dashboard quản trị, nhân viên, kế toán, token API tổng và thông báo cho người vận hành có phạm vi toàn hệ thống. Chỉ cấp bộ khóa riêng cho từng website và giữ khóa trên máy chủ.

- Quản trị viên gọi `POST /api/admin/sites` với `{"title":"Shop A","owner":"Lan","gateways":["test_bank"],"limit":120}`. Có thể thêm `logo` dạng data URL PNG/JPEG tối đa 48 KiB sau giải mã và `webhook` HTTPS không chứa thông tin đăng nhập. Chỉ dùng trình mô phỏng khi thử nghiệm.
- Lưu ngay `apiKey`, `webhookToken` và `signingKey`. Chỉ khi tạo hoặc gọi `POST /api/admin/sites/:id/rotate` mới có thể xem bộ khóa mới. Đổi khóa thay cả ba, áp dụng cả cho lần gửi lại webhook tiếp theo. Hệ thống lưu giá trị băm của khóa API. Bảo vệ và sao lưu tệp cấu hình cùng cơ sở dữ liệu và khóa mã hóa.
- `GET /api/admin/sites` liệt kê website và tài khoản nhận tiền. `GET /api/admin/sites/:id` trả số liệu và 50 hoạt động gần nhất. Gọi POST đến `/api/admin/sites/:id/disable` hoặc `/enable` để tắt hoặc bật API, liên kết và việc gửi webhook. Hệ thống vẫn đối soát giao dịch của đơn đã tạo. Kiểm tra hàng đợi lỗi sau khi bật lại.
- Gửi `Authorization: Bearer <apiKey>` đến các API tạo và kiểm tra đơn. Quyền nhận tiền gắn với cổng, ngân hàng và số tài khoản. Mỗi website có phạm vi riêng cho Idempotency-Key. Giới hạn 1–600 yêu cầu trong mỗi cửa sổ 60 giây tính riêng theo website trên từng tiến trình, đặt lại khi khởi động. Nếu nhận HTTP 429, hãy chờ trước khi thử lại.
- `GET /api/site/orders`, `GET /api/site/orders.xlsx` và `GET /api/site/summary` luôn lấy dữ liệu của website gọi API. Báo cáo quản trị hỗ trợ `?site=<id>`. Số đơn đã thanh toán gồm cả đơn thử. Doanh thu tính theo số tiền thực nhận và loại giao dịch TEST.
- Tạo đơn bằng khóa website hoặc dùng quyền quản trị gửi amount và gatewayName đến `POST /api/admin/sites/:id/links`. Ghép `paymentPath` với tên miền HTTPS công khai của bạn. Dashboard dùng tên miền đang mở. Ai có liên kết đều xem được hướng dẫn thanh toán khi đơn còn hạn 15 phút. Proxy công khai chỉ cần cho phép GET `/pay/:link`, `/pay/:link/status` và `/pay.js`. QR thật có thể dùng img.vietqr.io với số tài khoản nhận, số tiền và nội dung chuyển khoản. Máy chủ cửa hàng phải kiểm tra lại trạng thái trước khi giao hàng.
- Chỉ giao dịch khớp tự động mới được đưa vào hàng đợi webhook riêng có chữ ký HMAC như trên. Giao dịch mang mã đơn website bỏ qua webhook tổng. Với đơn duyệt thủ công, hãy truy vấn lại trạng thái. Chống xử lý trùng theo mã giao dịch và từ chối giao dịch mô phỏng khi bán hàng thật.

## Dashboard chủ cửa hàng (bản thử nghiệm 0.7)

1. Bật xác thực quản trị viên và dùng HTTPS. Mở **Khách hàng**, chọn website đang bật rồi bấm **Cấp mã đăng nhập cửa hàng**. Có thể cấp mã cho website đã tạo từ bản 0.6. Mặc định chưa website nào có quyền đăng nhập.
2. Gửi địa chỉ `/merchant` và mã đăng nhập qua kênh riêng cho chủ cửa hàng. Mã dùng được nhiều lần nhưng chỉ hiện khi cấp. Chủ cửa hàng không cần mật khẩu quản trị hoặc khóa API của website. Nếu dùng proxy riêng, hãy mở `/merchant`, `/merchant.js`, `/prefs.js` và `/api/merchant/*` cùng các đường dẫn thanh toán nêu trên. Giới hạn truy cập các đường dẫn quản trị.
3. Mỗi website có một mã và một phiên đăng nhập kéo dài 8 giờ. Đăng nhập lại sẽ kết thúc phiên trước. Chủ cửa hàng có thể tạo liên kết thanh toán, lọc đơn, xuất Excel và xem doanh thu 7 ngày theo ngày chuyển khoản tại Việt Nam. Danh sách chỉ hiện các tài khoản nhận tiền đã cấp. Việc tạo liên kết dùng chung hạn mức API của website. Bộ lọc đơn không ảnh hưởng đến tổng doanh thu và biểu đồ.
4. Bấm **Thu hồi mã đăng nhập** để hủy mã và phiên hiện tại, hoặc cấp mã mới để thay thế cả hai. Khóa API và webhook được quản lý riêng. Tắt website sẽ chặn đăng nhập, bật lại cần đăng nhập lại. Sau khi thu hồi, API từ chối yêu cầu mới ngay. Tab đang hiển thị kiểm tra phiên mỗi 30 giây. Các tệp đã tải vẫn còn trên thiết bị.

Quản trị viên có thể gọi POST đến `/api/admin/sites/:id/owner-login` và `/api/admin/sites/:id/owner-revoke`. Lệnh cấp mã trả trường `password` một lần. SQLite chỉ lưu giá trị băm. Hãy bảo vệ bản sao lưu và thu hồi hoặc cấp lại mã sau khi khôi phục cơ sở dữ liệu cũ vì thao tác này có thể khôi phục quyền truy cập trước đây. Nhật ký ghi nhận việc cấp mã, thu hồi, đăng nhập, đăng xuất và tạo đơn.

## Xác thực hai lớp và gói dịch vụ (bản thử nghiệm 0.8)

Tại `/merchant`, mở **Xác thực hai lớp**, nhập mã đăng nhập cửa hàng và chọn **Thiết lập 2FA**. Quét QR bằng ứng dụng xác thực hoặc nhập khóa hiển thị. Xác nhận bằng mã 6 chữ số trong 10 phút. Đăng nhập lại sẽ hủy thiết lập chưa xác nhận. Cần đồng bộ đồng hồ máy chủ. Mỗi khoảng thời gian sinh mã chỉ được xác nhận một lần. Sau 5 lần nhập sai, hãy chờ 1 phút.

Gửi `{"password":"store_…","code":"123456"}` tới `POST /api/merchant/login`. Chỉ cần trường code khi đã bật 2FA. Để tắt, nhập mã đăng nhập và mã xác thực mới. Việc cấp lại mã đăng nhập vẫn giữ 2FA đã bật. Khi mất thiết bị, quản trị viên cần xác minh chủ cửa hàng, chọn **Đặt lại 2FA** trong **Khách hàng** rồi cấp mã đăng nhập mới. Lệnh `POST /api/admin/sites/:id/owner-reset-2fa` cũng thu hồi mã đăng nhập và phiên cũ. Tính năng này áp dụng cho chủ cửa hàng. Đăng nhập quản trị và khóa API được quản lý riêng.

Máy chủ tự tạo QR và mã hóa khóa TOTP trong SQLite bằng khóa bảo vệ cấu hình. Cần có khóa mã hóa khả dụng để thiết lập. Hãy sao lưu riêng khóa này. Trước khi hạ cấp về phiên bản chưa hỗ trợ 2FA và hạn mức, hãy chặn truy cập dành cho chủ cửa hàng và các đường tạo đơn.

Vào **Khách hàng → Gói dịch vụ** để nhập tên gói, số đơn mỗi tháng và ngày cuối cùng được sử dụng. Để trống hạn mức hoặc ngày để bỏ giới hạn tương ứng. Dùng GET và POST `/api/admin/sites/:id/plan` để đọc và thay thế gói. Ví dụ `{"name":"Starter","monthlyLimit":100,"validUntil":"2027-12-31"}`. Trường tùy chọn bị bỏ qua sẽ mất giá trị cũ.

- Website hiện có mặc định không giới hạn. Hệ thống tính tất cả đơn tạo từ đầu tháng theo giờ Việt Nam, kể cả đơn thử, hết hạn, chưa thanh toán và đơn có trước lúc gán gói. Đổi gói không đặt lại số đã dùng.
- Website gọi API, quản trị viên và chủ cửa hàng tạo đơn đều dùng chung hạn mức. Gửi lại cùng Idempotency-Key với cùng nội dung trả về đơn cũ. Khi hết lượt hoặc hết hạn, yêu cầu tạo đơn mới nhận HTTP 409. Liên kết cũ giữ thời hạn riêng, đơn vẫn được đối soát và báo cáo vẫn truy cập được.
- Quản trị viên gán gói thủ công. Hệ thống chưa thu phí hoặc gia hạn tự động.

## Gia hạn QR và báo cáo cửa hàng (bản thử nghiệm 0.9)

Trong **Khách hàng → Gói dịch vụ**, đặt ngày hết hạn, chọn tài khoản nhận phí của người vận hành, nhập giá và số ngày. Để trống tài khoản nếu muốn tắt gia hạn. Gửi đầy đủ thông tin gói bằng POST tới `/api/admin/sites/:id/plan`, ví dụ `{"name":"Starter","monthlyLimit":100,"validUntil":"2027-12-31","renewalGateway":"billing","renewalPrice":100000,"renewalDays":30}`. Đơn gia hạn đang chờ sẽ khóa chỉnh sửa gói tối đa 15 phút. Kiểm tra kỹ tài khoản trước khi lưu. Hệ thống ghi nhớ cả ngân hàng và số tài khoản.

- Dashboard cửa hàng nhắc hạn trong 7 ngày cuối. `GET /api/merchant/overview?group=day` nhận day, month hoặc year để xem doanh thu 7 ngày, 12 tháng hoặc 5 năm theo giờ Việt Nam. Số liệu tổng toàn thời gian giữ nguyên.
- Dùng phiên chủ cửa hàng gửi POST `{"revision":"…"}` với phiên bản gói hiện tại tới `/api/merchant/renew`. Mở lại đơn đang chờ sẽ nhận cùng QR. Kiểm tra trường appliedUntil tại `GET /api/merchant/renew/:id`. Giao dịch thật khớp chính xác chỉ gia hạn một lần, tính từ ngày tiếp theo sau ngày hết hạn cũ hoặc từ hôm nay nếu gói đã hết hạn. Hạn mức tháng không đặt lại.
- Chuyển khoản thử không gia hạn gói. Khoản đến trễ, có nhiều mã hoặc sai số tiền cần người vận hành đối soát và điều chỉnh gói thủ công. Kiểm tra tình trạng thanh toán trước khi điều chỉnh. Đơn gia hạn không tốn hạn mức đơn, không cộng vào doanh thu cửa hàng và không kích hoạt webhook cửa hàng. Báo cáo tổng của người vận hành vẫn tính tiền vào. Sao lưu SQLite cùng cấu hình và xử lý xong đơn đang chờ trước khi hạ phiên bản.

## Khách hàng và mẫu bảng giá (bản thử nghiệm 1.1)

Đăng nhập quản trị, mở **Khách hàng**. Mỗi website có một hồ sơ riêng dù tên chủ trùng nhau. Tìm theo chủ, tên website, gói hoặc ID, sắp xếp theo hạn dùng hoặc doanh thu tích lũy rồi mở hồ sơ để quản lý. Trạng thái đang hoạt động nghĩa là website được bật, còn hạn và còn lượt tạo đơn. Bộ lọc sắp hết hạn gồm hôm nay và 7 ngày tới. Các thẻ tổng hợp luôn tính trên toàn bộ website.

- `GET /api/admin/customers` trả về danh sách website, tài khoản nhận tiền và mẫu bảng giá. Số liệu gồm lần đăng nhập gần nhất của chủ cửa hàng, trạng thái 2FA, gói, mức sử dụng và số đơn đã thanh toán. Doanh thu loại trừ đơn thử. Gửi POST `{"title":"Shop A","owner":"Lan","limit":120}` tới `/api/admin/sites/:id/profile` để sửa ba trường này. Sửa tên chủ vẫn giữ quyền truy cập. Khi chuyển chủ, hãy thu hồi mã đăng nhập cũ, đặt lại 2FA, đổi bộ khóa và kiểm tra riêng webhook cùng tài khoản nhận tiền.
- Trong **Mẫu bảng giá**, lưu tên gói, hạn mức đơn tháng, phí và số ngày. Vào **Gói dịch vụ** của website, chọn mẫu, kiểm tra tài khoản thu phí và ngày cuối sử dụng rồi lưu. Hệ thống sao chép các điều khoản. Sửa hoặc xóa mẫu không thay đổi gói đã gán.
- Dùng GET hoặc POST `/api/admin/plan-templates`. Tạo mẫu với `{"name":"Starter","monthlyLimit":100,"price":100000,"days":30}`. Thêm id dạng số để sửa. Dùng `DELETE /api/admin/plan-templates/:id` để xóa.
- `GET /api/admin/sites/:id/renewals` và `GET /api/merchant/renewals` hiển thị 50 yêu cầu gần nhất. Phiên chủ cửa hàng chỉ xem được website của mình. Giao dịch thử không gia hạn gói. Lịch sử này chưa có chức năng xuất hóa đơn thuế.
