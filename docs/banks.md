# Banks and gateway settings

The easiest way is to press **Add bank** on the dashboard. This page is for people who edit `config/config.yml` directly or need details about one bank.

![The Banks page](images/banks.png)

![The Add bank dialog](images/add-bank.png)

## Supported gateways

| Gateway     | Login                  | History       | Needs |
| ----------- | ---------------------- | ------------- | ----- |
| Vietcombank | Encrypted API          | Encrypted API | `device_id` and `user_agent` from the same browser |
| TPBank      | API                    | API           | A verified `device_id` |
| MB Bank     | Chrome + captcha       | API           | Chrome or Chromium; you type the captcha, or use a captcha service |
| ACB         | Chrome + captcha       | HTTP session  | You type the captcha, or use a captcha service; a SafeKey for a new device |
| Techcombank | Chrome session         | Web API       | Approval in the mobile app |
| VPBank      | Share code + PIN       | API           | No bank password |
| VietinBank  | API + captcha          | API           | Press **Connect** on the dashboard |
| BIDV        | API + captcha          | Encrypted API | First login approved in the BIDV app |
| OCB         | API + OTP or approval  | API           | Press **Connect** on the dashboard |
| Timo        | API + OTP once         | API           | Press **Connect** on the dashboard |

You can manage all of them on the dashboard.

## Settings file

The default file is `config/config.yml`. It contains your bank logins and is ignored by Git. Write a password as plain text, Mypay [encrypts it](installation.md#encrypted-passwords) at the next start. That also removes the comments in the file.

```yml
bots: {}
webhooks: {}
proxies: {}
gateways: {}
```

### Gateway fields

| Field                         | Required                    | Meaning |
| ----------------------------- | --------------------------- | ------- |
| `type`                        | Yes                         | Gateway type. |
| `enabled`                     | No                          | `false` keeps the gateway off. Default `true`. |
| `login_id`                    | Except Techcombank          | Internet Banking username, or the KeyShare for VPBank. Recommended for Techcombank on a server. |
| `password`                    | Except Techcombank          | Bank password, or the sharing PIN for VPBank. Recommended for Techcombank on a server. |
| `account`                     | Yes                         | Receiving account number. |
| `account_name`                | No                          | Account holder shown on the dashboard and in the VietQR. |
| `bank_id`                     | No                          | Bank BIN used for the VietQR. |
| `device_id`                   | TPBank, Vietcombank         | ID of the verified browser or device. |
| `user_agent`                  | Recommended for Vietcombank | Must match the browser that `device_id` came from. |
| `proxy`                       | No                          | Name of an entry under `proxies`. |
| `repeat_interval_in_sec`      | Yes                         | Polling interval, 1 to 120 seconds. |
| `get_transaction_day_limit`   | No                          | Days of history to read, default 14. |
| `get_transaction_count_limit` | No                          | Maximum number of records, default 100. |

Default BINs on the dashboard:

| Bank        | BIN      |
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

`login_id` is the phone number you registered with VCB Digibank. `device_id` and `user_agent` must come from the same browser, verified by Vietcombank. Mypay uses that User-Agent for the captcha, the login and the history.

On the dashboard, the **Add bank** dialog shows these steps when you press **Show me step by step, with pictures**:

![Six steps: open the window, log in, enter the OTP, save the browser, save the bank, or use the Console on a server](../public/guide/vietcombank.svg)

1. Press **Get the Device ID for me**. Mypay opens a browser window on its computer. This needs a screen, so with Docker or on a server open <https://vcbdigibank.vietcombank.com.vn/auth> in your own browser instead.
2. Log in there with your registered phone number.
3. Enter the OTP if Vietcombank asks for it. If it comes from the VCB Digibank app, update that app to its newest version first.
4. When asked to save the browser, press **Lưu** (Save).
5. Save the bank on the dashboard. Mypay fills in the `device_id` and `user_agent` of that window.
6. Only with Docker or on a server: get the `device_id` by hand, as described below.

If Vietcombank says that web logins are off, turn them on in the VCB Digibank app first.

To get the `device_id` by hand:

1. If you change your User-Agent, do it before opening Vietcombank.
2. Log in at <https://vcbdigibank.vietcombank.com.vn/auth>.
3. Complete the OTP or Safe OTP step if asked.
4. Choose to save the browser.
5. On that same page, open DevTools → Console and run:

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

The module IDs on the Vietcombank website can change. If the script fails after an update of their website, the page bundle has to be checked again.

Error `20231` usually means the browser was not verified or not saved, or `device_id` does not match `user_agent`.

How this gateway works:

- A bundled ONNX model reads the captcha locally. The image never leaves your machine.
- It calls the bank's API directly with Chrome's TLS fingerprint, through `proxy` if one is set.
- `X-Lim-ID` is `sha256(username + "6q93-@u9")` and `X-Request-ID` ends with `crc16(username)`, like the bank's own web client. Before login, `username` is the string `"undefined"`.
- A wrong captcha (`0111`) is tried 3 times at most, to avoid locking the account.
- An expired session (`108`, `917`) triggers one new login.
- All history pages are read (`nextIndex == 1`, 20 at most) and duplicates are removed.
- Vietcombank only returns 30 days of history. A `get_transaction_day_limit` above 30 fails with error `030`.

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

On the dashboard, press **Get the Device ID for me** while adding the bank and log in in the window that opens (not with Docker or on a server). By hand: log in at <https://ebank.tpb.vn/retail/vX/>, open DevTools → Console and run:

```js
localStorage.deviceId;
```

If the history API answers `401`, Mypay drops the access token, logs in again and retries once. TPBank sometimes returns a date without a time; for today's transactions Mypay then uses the time of the scan, so a transfer that just arrived is not rejected as too old.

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

MB Bank logs in through Chrome or Chromium, which is included in the Docker image or found through `CHROME_PATH`. After saving the bank on the dashboard, type the captcha yourself. The session lives in memory: press **Connect** again after a restart, or when MB Bank ends it. Mypay then shows an error and tells you through your [notifications](bots.md).

To log in without you, run a captcha service: the image is then sent to `CAPTCHA_API_BASE_URL` (with Docker: `CAPTCHA_API_BASE_URL_DOCKER`). The service must answer `POST {url}/resolver` with `OK|<text>`.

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

Like MB Bank, you type the captcha on the dashboard, or run a captcha service. The browser profile is kept in `.browser-data/acb-<gateway name>`. When ACB reports a new device, the dashboard also asks for the six SafeKey digits.

With a captcha service, Mypay logs in by itself, but a new device or browser still needs you once: press **Connect** and type the SafeKey.

Outside Docker, on a machine with a display, `ACB_MANUAL_LOGIN=true` opens a browser window instead. When a session expires and a captcha service is set, Mypay logs in again and retries the history once. Without one, press **Connect** again.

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

Mypay opens the Techcombank login in Chrome or Chromium, fills in the username and password, then waits for you to approve the request in Techcombank Mobile. It then reads the history through the bank's web API and keeps the incoming (`CRDT`) transactions of the configured account. The browser profile is kept in `.browser-data/techcombank-<gateway name>`.

Your `login_id` is not your phone number. The **Add bank** dialog shows how to find it and how to approve the login when you press **Show me step by step, with pictures**:

![Six steps in the Techcombank Mobile app: from the menu to the account name, then allowing the login](../public/guide/techcombank.svg)

1. Update the Techcombank Mobile app to its newest version, open it and tap the circle with your initials.
2. Choose **Cài đặt** (Settings).
3. Choose **Thông tin cá nhân** (Personal information).
4. Use **Tên tài khoản** (account name) as `login_id`. `password` is the one of the app.
5. Keep the app open and save the bank in Mypay. Tap the message that appears in the app.
6. Press **Cho phép đăng nhập** (allow the login).

The request ends after about 2 minutes. Mypay then waits 5 minutes before it sends a new one, and longer each time you miss it; save the bank again to get one at once. You approve a login each time Mypay restarts or you save this bank.

The bank's page logs out after 5 minutes without a hand on it, so Mypay scrolls it a little at every scan. Keep **Scan all the time** on, with an interval under 5 minutes, or you have to approve a new login much more often. The bank ends every session 30 minutes after the login, whatever Mypay does: Mypay then logs in again by itself, and you approve it in the app. Transfers that arrive in between are found after that. While the session is open, whoever controls the machine can look into your account.

If you do not want to store the password, run Mypay outside Docker on a machine with a display (`TECHCOMBANK_HEADLESS=false`) and remove the `login_id` and `password` lines completely, rather than leaving them as `''`. Mypay then opens the browser and you log in yourself.

On a server without a display:

1. Set `login_id` and `password`.
2. Set `TECHCOMBANK_HEADLESS=true` (Docker already does).
3. Start Mypay and approve the login in Techcombank Mobile.
4. Wait for the `ready` status on the dashboard.

If the bank changes its login or blocks hidden browsers, log in once with a visible browser outside Docker (or through VNC or Xvfb) to create the browser profile again.

## VPBank, VietinBank, BIDV, OCB and Timo

These gateways follow the banks' web APIs and have not been tried with a real account yet. Add them on the **Banks** page of the dashboard.

- **VPBank:** turn on balance-change sharing in VPBank NEO. `login_id` is the share code (KeyShare) and `password` is the sharing PIN. This only gives access to balance notifications.
- **VietinBank, BIDV, OCB, Timo:** save the bank, press **Connect**, then enter the captcha or OTP or approve in the app. These gateways do not log in by themselves while scanning, so failed logins cannot lock your account. Only Timo does it, once, when its session ends and the device is already trusted. If Timo itself does not answer then, Mypay tries again at a later scan.
- After connecting, Mypay scans every 2 minutes to keep the session alive. Sessions live in memory: press **Connect** again after a restart or after editing the gateway.
- **BIDV:** `login_id` is your phone number. Opening the BIDV app ends the web session. The approved browser is remembered in `.browser-data/bidv-<name>.json`.
- **Timo:** blocks the IP addresses of some cloud providers (Oracle Cloud gets HTTP 403), so Mypay must run on a network that is not blocked. The trusted device is remembered in `.browser-data/timo-<name>.json`.

## Proxies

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

If `change_url` is set, Mypay calls it every `change_interval_in_sec` seconds to ask the provider for a new IP address. Restart Mypay after changing `proxies`.

`schema` is `http`, `https`, `socks4` or `socks5`. With any other value the bank is not called at all, so that it never sees your own address.

MB Bank, ACB and Techcombank use a browser, which always talks plain HTTP to the proxy, also with `schema: 'https'`. The username and password of the proxy are then not encrypted on the way to it; the connection to the bank is.
