# Ngân hàng và cài đặt gateway

Cách dễ nhất là bấm **Thêm ngân hàng** trên dashboard. Trang này dành cho người sửa trực tiếp `config/config.yml` hoặc cần chi tiết về một ngân hàng.

![Trang Ngân hàng](../images/banks.vi.png)

![Hộp thoại Thêm ngân hàng](../images/add-bank.vi.png)

## Các ngân hàng hỗ trợ

| Ngân hàng   | Đăng nhập                 | Lịch sử      | Cần có |
| ----------- | ------------------------- | ------------ | ------ |
| Vietcombank | API mã hóa                | API mã hóa   | `device_id` và `user_agent` từ cùng một trình duyệt |
| TPBank      | API                       | API          | `device_id` đã xác thực |
| MB Bank     | Chrome + captcha          | API          | Chrome hoặc Chromium; bạn tự nhập captcha, hoặc dùng dịch vụ giải captcha |
| ACB         | Chrome + captcha          | Phiên HTTP   | Bạn tự nhập captcha, hoặc dùng dịch vụ giải captcha; SafeKey khi dùng thiết bị mới |
| Techcombank | Phiên Chrome              | API web      | Duyệt trong ứng dụng điện thoại |
| VPBank      | Mã chia sẻ + PIN          | API          | Không cần mật khẩu ngân hàng |
| VietinBank  | API + captcha             | API          | Bấm **Kết nối** trên dashboard |
| BIDV        | API + captcha             | API mã hóa   | Lần đầu duyệt trong ứng dụng BIDV |
| OCB         | API + OTP hoặc duyệt      | API          | Bấm **Kết nối** trên dashboard |
| Timo        | API + OTP một lần         | API          | Bấm **Kết nối** trên dashboard |

Tất cả đều quản lý được trên dashboard.

## File cài đặt

File mặc định là `config/config.yml`. File này chứa thông tin đăng nhập ngân hàng và không được Git theo dõi. Bạn cứ ghi mật khẩu dạng chữ thường, Mypay sẽ [mã hóa](installation.md#mật-khẩu-được-mã-hóa) ở lần khởi động sau. Việc này cũng xóa các ghi chú trong file.

```yml
bots: {}
webhooks: {}
proxies: {}
gateways: {}
```

### Các trường của gateway

| Trường                        | Bắt buộc                    | Ý nghĩa |
| ----------------------------- | --------------------------- | ------- |
| `type`                        | Có                          | Loại gateway. |
| `enabled`                     | Không                       | `false` là tắt. Mặc định `true`. |
| `login_id`                    | Trừ Techcombank             | Tên đăng nhập Internet Banking, hoặc KeyShare với VPBank. Nên có với Techcombank trên server. |
| `password`                    | Trừ Techcombank             | Mật khẩu ngân hàng, hoặc PIN chia sẻ với VPBank. Nên có với Techcombank trên server. |
| `account`                     | Có                          | Số tài khoản nhận tiền. |
| `account_name`                | Không                       | Tên chủ tài khoản hiện trên dashboard và trong VietQR. |
| `bank_id`                     | Không                       | BIN ngân hàng dùng cho VietQR. |
| `device_id`                   | TPBank, Vietcombank         | ID của trình duyệt hoặc thiết bị đã xác thực. |
| `user_agent`                  | Nên có với Vietcombank      | Phải khớp với trình duyệt đã lấy `device_id`. |
| `proxy`                       | Không                       | Tên một mục trong `proxies`. |
| `repeat_interval_in_sec`      | Có                          | Khoảng cách giữa các lần quét, 1 đến 120 giây. |
| `get_transaction_day_limit`   | Không                       | Số ngày lịch sử cần đọc, mặc định 14. |
| `get_transaction_count_limit` | Không                       | Số giao dịch tối đa, mặc định 100. |

BIN mặc định trên dashboard:

| Ngân hàng   | BIN      |
| ----------- | -------- |
| MB Bank     | `970422` |
| ACB         | `970416` |
| TPBank      | `970423` |
| Vietcombank | `970436` |
| Techcombank | `970407` |
| VPBank      | `970432` |
| VietinBank  | `970415` |
| BIDV        | `970418` |
| OCB         | `970448` |
| Timo        | `963388` |

## Vietcombank

```yml
gateways:
  vietcombank_1:
    type: 'VCBBANK'
    enabled: true
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    account_name: 'ACCOUNT HOLDER'
    bank_id: '970436'
    device_id: 'VERIFIED_DEVICE_ID'
    user_agent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.7727.56 Safari/537.36'
    repeat_interval_in_sec: 10
    get_transaction_day_limit: 14
    get_transaction_count_limit: 100
```

`login_id` là số điện thoại bạn đăng ký VCB Digibank. `device_id` và `user_agent` phải lấy từ cùng một trình duyệt đã được Vietcombank xác thực. Mypay dùng User-Agent đó cho captcha, đăng nhập và lịch sử.

Trên dashboard, hộp thoại **Thêm ngân hàng** hiện các bước này khi bạn bấm **Xem hướng dẫn từng bước có hình**:

![Sáu bước: mở cửa sổ, đăng nhập, nhập OTP, lưu trình duyệt, lưu ngân hàng, hoặc dùng Console khi chạy trên server](../../public/guide/vietcombank.svg)

1. Bấm **Lấy Device ID giúp tôi**. Mypay mở một cửa sổ trình duyệt trên máy đang chạy nó. Cách này cần máy có màn hình, nên với Docker hoặc server, hãy tự mở <https://vcbdigibank.vietcombank.com.vn/auth> bằng trình duyệt của bạn.
2. Đăng nhập ở đó bằng số điện thoại bạn đã đăng ký.
3. Nhập mã OTP nếu Vietcombank hỏi. Nếu lấy mã từ app VCB Digibank, hãy cập nhật app đó lên bản mới nhất trước.
4. Khi được hỏi lưu trình duyệt, bấm **Lưu**.
5. Lưu ngân hàng trên dashboard. Mypay tự điền `device_id` và `user_agent` của cửa sổ đó.
6. Chỉ khi dùng Docker hoặc server: tự lấy `device_id` theo hướng dẫn bên dưới.

Nếu Vietcombank báo đăng nhập trên web đang tắt, hãy bật mục đó trong ứng dụng VCB Digibank trước.

Cách tự lấy `device_id`:

1. Nếu bạn đổi User-Agent, hãy đổi trước khi mở Vietcombank.
2. Đăng nhập tại <https://vcbdigibank.vietcombank.com.vn/auth>.
3. Hoàn tất bước OTP hoặc Safe OTP nếu được hỏi.
4. Chọn lưu trình duyệt.
5. Ngay trên trang đó, mở DevTools → Console và chạy:

```js
(async () => {
  let vcbRequire;
  window.webpackChunkremotes_authentication.push([
    [Date.now()],
    {},
    (require) => {
      vcbRequire = require;
    },
  ]);

  await Promise.all([vcbRequire.e(4742), vcbRequire.e(5540)]);
  const FingerprintJS = vcbRequire(65540);
  const fingerprint = await FingerprintJS.load({ monitoring: false });
  const { visitorId } = await fingerprint.get({});

  console.log('VCB device_id:', visitorId);
  prompt('VCB device_id - copy this text', visitorId);
})().catch(console.error);
```

Mã module trên trang Vietcombank có thể thay đổi. Nếu đoạn mã lỗi sau khi trang được cập nhật, cần xem lại bộ mã của trang.

Lỗi `20231` thường có nghĩa là trình duyệt chưa được xác thực hoặc chưa lưu, hoặc `device_id` không khớp `user_agent`.

Cách gateway này hoạt động:

- Mô hình ONNX đi kèm đọc captcha ngay trên máy. Ảnh không rời khỏi máy bạn.
- Mypay gọi thẳng API của ngân hàng với dấu vân tay TLS của Chrome, qua `proxy` nếu có đặt.
- `X-Lim-ID` là `sha256(username + "6q93-@u9")` và `X-Request-ID` kết thúc bằng `crc16(username)`, giống trang web của ngân hàng. Trước khi đăng nhập, `username` là chuỗi `"undefined"`.
- Sai captcha (`0111`) được thử tối đa 3 lần, để không làm khóa tài khoản.
- Phiên hết hạn (`108`, `917`) thì đăng nhập lại một lần.
- Mypay đọc mọi trang lịch sử (`nextIndex == 1`, tối đa 20) và bỏ giao dịch trùng.
- Vietcombank chỉ trả về 30 ngày lịch sử. `get_transaction_day_limit` trên 30 sẽ báo lỗi `030`.

## TPBank

```yml
gateways:
  tp_bank_1:
    type: 'TPBANK'
    enabled: true
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    account_name: 'ACCOUNT HOLDER'
    bank_id: '970423'
    device_id: 'VERIFIED_DEVICE_ID'
    repeat_interval_in_sec: 10
    get_transaction_day_limit: 14
    get_transaction_count_limit: 100
```

Trên dashboard, khi thêm ngân hàng hãy bấm **Lấy Device ID giúp tôi** và đăng nhập trong cửa sổ vừa mở (không dùng được với Docker hay máy chủ). Tự lấy: đăng nhập tại <https://ebank.tpb.vn/retail/vX/>, mở DevTools → Console và chạy:

```js
localStorage.deviceId;
```

Nếu API lịch sử trả `401`, Mypay bỏ access token, đăng nhập lại và thử thêm một lần. TPBank đôi khi trả về ngày mà không có giờ; với giao dịch hôm nay, Mypay dùng giờ lúc quét, để khoản chuyển vừa tới không bị coi là quá cũ.

## MB Bank

```yml
gateways:
  mb_bank_1:
    type: 'MBBANK'
    enabled: true
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    account_name: 'ACCOUNT HOLDER'
    bank_id: '970422'
    repeat_interval_in_sec: 10
    get_transaction_day_limit: 14
```

MB Bank đăng nhập qua Chrome hoặc Chromium, có sẵn trong image Docker hoặc tìm theo `CHROME_PATH`. Lưu ngân hàng trên dashboard xong, bạn tự nhập captcha. Phiên nằm trong bộ nhớ: bấm **Kết nối** lại sau khi khởi động lại, hoặc khi MB Bank kết thúc phiên. Lúc đó Mypay hiện lỗi và báo qua [thông báo](bots.md) của bạn.

Muốn tự đăng nhập không cần bạn, hãy chạy dịch vụ giải captcha: ảnh sẽ được gửi tới `CAPTCHA_API_BASE_URL` (với Docker: `CAPTCHA_API_BASE_URL_DOCKER`). Dịch vụ phải trả lời `POST {url}/resolver` bằng `OK|<chữ trong ảnh>`.

## ACB

```yml
gateways:
  acb_bank_1:
    type: 'ACBBANK'
    enabled: true
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    account_name: 'ACCOUNT HOLDER'
    bank_id: '970416'
    repeat_interval_in_sec: 10
    get_transaction_day_limit: 14
```

Giống MB Bank, bạn nhập captcha trên dashboard, hoặc chạy dịch vụ giải captcha. Hồ sơ trình duyệt được lưu trong `.browser-data/acb-<tên gateway>`. Khi ACB báo thiết bị mới, dashboard hỏi thêm 6 số SafeKey.

Khi dùng dịch vụ giải captcha, Mypay tự đăng nhập, nhưng thiết bị hoặc trình duyệt mới vẫn cần bạn xác thực một lần: bấm **Kết nối** rồi nhập SafeKey.

Ngoài Docker, trên máy có màn hình, `ACB_MANUAL_LOGIN=true` mở cửa sổ trình duyệt để bạn tự làm. Khi phiên hết hạn và có dịch vụ giải captcha, Mypay đăng nhập lại và thử đọc lịch sử thêm một lần. Không có dịch vụ đó thì bấm **Kết nối** lại.

## Techcombank

```yml
gateways:
  techcombank_1:
    type: 'TECHCOMBANK'
    enabled: true
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    account_name: 'ACCOUNT HOLDER'
    bank_id: '970407'
    repeat_interval_in_sec: 10
    get_transaction_day_limit: 14
    get_transaction_count_limit: 100
```

Mypay mở trang đăng nhập Techcombank trong Chrome hoặc Chromium, điền tên đăng nhập và mật khẩu, rồi chờ bạn duyệt trong Techcombank Mobile. Sau đó Mypay đọc lịch sử qua API web của ngân hàng và giữ lại các giao dịch tiền vào (`CRDT`) của tài khoản đã cài. Hồ sơ trình duyệt được lưu trong `.browser-data/techcombank-<tên gateway>`.

`login_id` không phải số điện thoại. Hộp thoại **Thêm ngân hàng** chỉ cách lấy và cách duyệt đăng nhập khi bạn bấm **Xem hướng dẫn từng bước có hình**:

![Sáu bước trong ứng dụng Techcombank Mobile: từ menu tới tên tài khoản, rồi cho phép đăng nhập](../../public/guide/techcombank.svg)

1. Cập nhật ứng dụng Techcombank Mobile lên bản mới nhất, mở ứng dụng rồi bấm vào vòng tròn có chữ viết tắt tên bạn.
2. Chọn **Cài đặt**.
3. Chọn **Thông tin cá nhân**.
4. Dùng **Tên tài khoản** làm `login_id`. `password` là mật khẩu của ứng dụng.
5. Để ứng dụng mở sẵn rồi lưu ngân hàng trong Mypay. Bấm vào thông báo hiện trong ứng dụng.
6. Bấm **Cho phép đăng nhập**.

Yêu cầu hết hạn sau khoảng 2 phút. Khi đó Mypay chờ 5 phút mới gửi yêu cầu mới, và mỗi lần bạn lỡ thì chờ lâu hơn; lưu lại ngân hàng để nhận yêu cầu mới ngay. Mỗi lần Mypay khởi động lại hoặc bạn lưu ngân hàng này, bạn phải duyệt lại.

Trang của ngân hàng tự đăng xuất sau 5 phút không có ai thao tác, nên Mypay cuộn nhẹ trang ở mỗi lần quét. Hãy bật **Quét liên tục** với tần suất dưới 5 phút, nếu không bạn sẽ phải duyệt đăng nhập lại thường xuyên hơn nhiều. Dù vậy, ngân hàng luôn ngắt phiên 30 phút sau khi đăng nhập, Mypay không kéo dài được: Mypay tự đăng nhập lại và bạn duyệt trong ứng dụng. Giao dịch đến trong lúc chờ vẫn được tìm thấy sau đó. Trong lúc phiên còn mở, ai điều khiển được máy thì xem được tài khoản của bạn.

Nếu không muốn lưu mật khẩu, hãy chạy Mypay ngoài Docker trên máy có màn hình (`TECHCOMBANK_HEADLESS=false`) và xóa hẳn dòng `login_id` và `password`, đừng để `''`. Mypay sẽ mở trình duyệt để bạn tự đăng nhập.

Trên server không có màn hình:

1. Đặt `login_id` và `password`.
2. Đặt `TECHCOMBANK_HEADLESS=true` (Docker đã đặt sẵn).
3. Khởi động Mypay và duyệt đăng nhập trong Techcombank Mobile.
4. Chờ trạng thái `ready` trên dashboard.

Nếu ngân hàng đổi cách đăng nhập hoặc chặn trình duyệt ẩn, hãy đăng nhập một lần bằng trình duyệt hiện cửa sổ ngoài Docker (hoặc qua VNC, Xvfb) để tạo lại hồ sơ trình duyệt.

## VPBank, VietinBank, BIDV, OCB và Timo

Các gateway này làm theo API web của ngân hàng và chưa được thử với tài khoản thật. Thêm chúng ở trang **Ngân hàng** trên dashboard.

- **VPBank:** bật chia sẻ biến động số dư trong VPBank NEO. `login_id` là mã chia sẻ (KeyShare) và `password` là PIN chia sẻ. Cách này chỉ đọc được thông báo biến động số dư.
- **VietinBank, BIDV, OCB, Timo:** lưu ngân hàng, bấm **Kết nối**, rồi nhập captcha hoặc OTP hay duyệt trong ứng dụng. Các gateway này không tự đăng nhập khi quét, nên không thể làm khóa tài khoản vì đăng nhập sai. Riêng Timo tự đăng nhập lại đúng một lần khi phiên kết thúc và thiết bị đã được tin cậy. Nếu lúc đó chính Timo không trả lời, Mypay thử lại ở lần quét sau.
- Sau khi kết nối, Mypay quét mỗi 2 phút để giữ phiên. Phiên nằm trong bộ nhớ: bấm **Kết nối** lại sau khi khởi động lại hoặc sửa gateway.
- **BIDV:** `login_id` là số điện thoại của bạn. Mở ứng dụng BIDV sẽ kết thúc phiên web. Trình duyệt đã duyệt được nhớ trong `.browser-data/bidv-<tên>.json`.
- **Timo:** chặn IP của một số nhà cung cấp đám mây (Oracle Cloud bị HTTP 403), nên Mypay phải chạy ở mạng không bị chặn. Thiết bị đã tin cậy được nhớ trong `.browser-data/timo-<tên>.json`.

## Proxy

```yml
proxies:
  proxy_1:
    schema: 'http'
    ip: '127.0.0.1'
    port: '60000'
    username: ''
    password: ''
    change_url: ''
    change_interval_in_sec: 1800

gateways:
  mb_bank_1:
    type: 'MBBANK'
    login_id: 'USERNAME'
    password: 'PASSWORD'
    account: 'ACCOUNT_NUMBER'
    proxy: 'proxy_1'
    repeat_interval_in_sec: 10
```

Nếu đặt `change_url`, Mypay gọi địa chỉ này mỗi `change_interval_in_sec` giây để xin nhà cung cấp đổi IP. Khởi động lại Mypay sau khi sửa `proxies`.

`schema` là `http`, `https`, `socks4` hoặc `socks5`. Với giá trị khác, Mypay không gọi ngân hàng nữa, để ngân hàng không bao giờ thấy địa chỉ thật của bạn.

MB Bank, ACB và Techcombank dùng trình duyệt, vốn luôn nói HTTP thường với proxy, kể cả khi đặt `schema: 'https'`. Khi đó tên đăng nhập và mật khẩu của proxy không được mã hóa trên đường tới proxy; kết nối tới ngân hàng thì vẫn được mã hóa.
