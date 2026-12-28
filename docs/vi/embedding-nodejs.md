# Nhúng vào ứng dụng Node.js

Dùng `createMypay()` trong backend chạy Node.js 20.12 trở lên. Gói npm tự chạy `mypay embed` cho bạn: không mở cổng HTTP, không cần `config.yml`. Bản nhúng không có dashboard, MCP, webhook hay bot. Ứng dụng của bạn phải chạy liên tục, nên không dùng được trên nền tảng serverless.

## Cài đặt

Tải file `mypay-<version>.tgz` từ [GitHub Release](https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases), đặt vào thư mục ứng dụng rồi chạy:

```bash
npm install ./mypay-1.1.0.tgz
```

Với Next.js, thêm `serverExternalPackages: ['mypay']` vào cấu hình Next.js và chỉ import gói này ở phía server.

## Thử khi chưa có ngân hàng

```js
import { createMypay } from 'mypay';

const mypay = await createMypay({ gateways: [], simulator: true });
try {
  const request = await mypay.createPaymentRequest({
    amount: 50000,
    gatewayName: 'test_bank',
  });
  await mypay.simulatePayment({ amount: request.amount, content: request.description });
  const result = await mypay.verifyPaymentRequest(request.id);
  console.log(result.status);
} finally {
  await mypay.stop();
}
```

## Dùng trong ứng dụng

Tạo một instance duy nhất khi ứng dụng khởi động. Nhiều tiến trình cùng đăng nhập có thể làm mất phiên ngân hàng của nhau. Không bao giờ bật `simulator` khi bán hàng thật.

```js
import { createMypay } from 'mypay';

const mypay = await createMypay({
  gateways: [
    {
      name: 'tpbank_1',
      type: 'TPBANK',
      login_id: process.env.TPBANK_USER,
      password: process.env.TPBANK_PASSWORD,
      device_id: process.env.TPBANK_DEVICE_ID,
      account: 'ACCOUNT_NUMBER',
    },
  ],
  onPayment: async (payment) => {
    // Deliver only if an order matches and transaction_id is new.
  },
});

const request = await mypay.createPaymentRequest({
  amount: 50000,
  gatewayName: 'tpbank_1',
});
```

Hiện `request.qrUrl` cho khách và đọc trạng thái bằng `await mypay.getPaymentRequest(request.id)`. Khi ứng dụng tắt, gọi `await mypay.stop()` để các giao dịch đã nhận được xử lý và lưu xong.

- **`onPayment`** nhận từng giao dịch mới, kể cả giao dịch cũ ở lần quét đầu. Nếu có lỗi, Mypay thử lại sau 250 ms rồi 1 giây. Sau ba lần thất bại, giao dịch bị loại khỏi dữ liệu đã xử lý để có thể thử lại khi khởi động lại nếu ngân hàng vẫn trả giao dịch đó. Chống xử lý trùng bằng `transaction_id`.
- **`store`** nhớ các giao dịch đã báo qua những lần khởi động lại. Truyền vào một object có hàm async `get(key)` và `set(key, value)`; Mypay đọc và ghi một chuỗi JSON dưới khóa `payments`. Yêu cầu thanh toán vẫn chỉ nằm trong bộ nhớ.
- **`autoScan: true`** quét liên tục. Mặc định Mypay chỉ quét khi có yêu cầu đang chờ.
- **`solveCaptcha(base64)`** giúp MB Bank và ACB tự đăng nhập. Hàm phải trả về chữ trong ảnh. Không có hàm này thì đăng nhập hai ngân hàng đó giống VietinBank ở dưới, và làm lại khi hết phiên. Captcha của Vietcombank được đọc ngay trên máy.
- **Trình duyệt:** MB Bank, ACB và Techcombank cần Chrome hoặc Chromium. Đặt `CHROME_PATH` nếu không tìm thấy. Techcombank mở một cửa sổ; không có màn hình thì đặt `TECHCOMBANK_HEADLESS=true`. Với Techcombank, hãy đặt `autoScan: true`, nếu không ngân hàng sẽ đăng xuất sau 5 phút. Để xác thực thiết bị ACB mới, gọi `startLogin()` rồi trả lời bằng mã SafeKey, hoặc đặt `ACB_MANUAL_LOGIN=true` và dùng cửa sổ trình duyệt. Giữ kín `.browser-data/` và thêm vào `.gitignore`.
- **VietinBank, BIDV, OCB và Timo:** gọi `await mypay.startLogin(name)`, rồi `await mypay.getLoginState(name)`. Khi cần captcha hoặc OTP, gọi `await mypay.answerLogin(name, challenge.id, value)`. Khi là `approve`, hãy duyệt trong ứng dụng ngân hàng.

Toàn bộ kiểu dữ liệu nằm trong [index.d.ts](../../npm/index.d.ts).

## Từ 0.1 lên 0.2

Mọi hàm giờ trả về `Promise`. Thêm `await` vào từng lần gọi, kể cả `getTargets()`, `getPaymentRequest()`, `getStatus()` và `stop()`. Đọc trạng thái bằng `(await mypay.getPaymentRequest(id)).status`. Vietcombank không cần `solveCaptcha` nữa.

## Đóng gói từ mã nguồn

1. Cài [công cụ build](installation.md#tự-build) và chạy `cargo build --release` ở thư mục gốc.
2. Tạo `npm/bin/` và chép `target/release/mypay` (Windows: `mypay.exe`) vào đó với tên `mypay-<process.platform>-<process.arch>`, thêm `.exe` trên Windows: ví dụ `mypay-linux-x64`, `mypay-darwin-arm64` hoặc `mypay-win32-x64.exe`. Muốn biết tên đúng, chạy `node -p "process.platform + '-' + process.arch"` trên máy sẽ dùng gói.
3. Trong `npm/`, chạy `npm pack` rồi cài file tạo ra như ở trên.

Đặt `MYPAY_BINARY` là đường dẫn tuyệt đối tới một chương trình `mypay` để dùng nó thay cho file đi kèm.
