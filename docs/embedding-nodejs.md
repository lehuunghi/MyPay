# Embedding in a Node.js app

Use `createMypay()` in a backend with Node.js 20.12 or later. The npm package runs `mypay embed` for you: no HTTP port, no `config.yml`. The embedded version has no dashboard, MCP, webhooks or bots. Your app must run continuously, so this does not work on serverless hosts.

## Install

Download the `mypay-<version>.tgz` file from a [GitHub Release](https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases), put it in your app's folder and run:

```bash
npm install ./mypay-1.1.0.tgz
```

With Next.js, add `serverExternalPackages: ['mypay']` to the Next.js configuration and only import the package on the server.

## Try it without a bank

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

## Use it in your app

Create one instance when the app starts. Several processes logging in at once can end each other's bank session. Never turn on `simulator` when selling for real.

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

Show `request.qrUrl` to the customer and read the status with `await mypay.getPaymentRequest(request.id)`. When the app shuts down, call `await mypay.stop()` so received transactions are handled and stored first.

- **`onPayment`** receives newly seen transfers, including older ones on the first scan. If it throws, Mypay retries after 250 ms and then 1 second. After three failures the transfer is excluded from saved snapshots so a restart can replay it if still in bank history. Deduplicate by `transaction_id`.
- **`store`** remembers reported transactions across restarts. Pass an object with async `get(key)` and `set(key, value)`; Mypay reads and writes a JSON string under the key `payments`. Payment requests still live in memory only.
- **`autoScan: true`** scans all the time. By default Mypay only scans while a request is waiting.
- **`solveCaptcha(base64)`** lets MB Bank and ACB log in by themselves. It must return the text in the image. Without it, log in to these two like VietinBank below, and again when the session ends. Vietcombank captchas are read locally.
- **Browser:** MB Bank, ACB and Techcombank need Chrome or Chromium. Set `CHROME_PATH` if it is not found. Techcombank opens a window; without a display, set `TECHCOMBANK_HEADLESS=true`. With Techcombank, use `autoScan: true`, or the bank logs out after 5 minutes. To verify a new ACB device, call `startLogin()` and answer with the SafeKey, or set `ACB_MANUAL_LOGIN=true` and use the browser window. Keep `.browser-data/` private and add it to `.gitignore`.
- **VietinBank, BIDV, OCB and Timo:** call `await mypay.startLogin(name)`, then `await mypay.getLoginState(name)`. For a captcha or OTP, call `await mypay.answerLogin(name, challenge.id, value)`. For `approve`, approve in the bank app.

All types are in [index.d.ts](../npm/index.d.ts).

## From 0.1 to 0.2

Every method now returns a `Promise`. Add `await` to each call, including `getTargets()`, `getPaymentRequest()`, `getStatus()` and `stop()`. Read a status with `(await mypay.getPaymentRequest(id)).status`. Vietcombank no longer needs `solveCaptcha`.

## Pack it from source

1. Install the [build tools](installation.md#building-it-yourself) and run `cargo build --release` in the root folder.
2. Create `npm/bin/` and copy `target/release/mypay` (Windows: `mypay.exe`) into it as `mypay-<process.platform>-<process.arch>`, with `.exe` on Windows: for example `mypay-linux-x64`, `mypay-darwin-arm64` or `mypay-win32-x64.exe`. To see the right name, run `node -p "process.platform + '-' + process.arch"` on the machine that will use the package.
3. In `npm/`, run `npm pack` and install the resulting file as above.

Set `MYPAY_BINARY` to the absolute path of a `mypay` program to use that one instead of the bundled file.
