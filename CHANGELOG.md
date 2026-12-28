# Changelog

## Unreleased

- Added responsive dashboard navigation, a recent transfer table, administrator password rotation, session invalidation and offline password recovery.
- Documented installation from the lehuunghi/MyPay source tree and simulated order verification.

This file follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

### 1.1.0 preview

- Add a searchable customer directory with plan status, monthly usage, revenue, access details and direct links to filtered orders.
- Manage reusable pricing templates and edit website labels and request limits without replacing credentials.
- Show the latest 50 renewal requests in both dashboards, with separate test and applied statuses.

### 1.0.0 release candidate

- Add a database readiness probe and admin health panel covering open orders, review volume, queues and snapshot checks.
- Validate existing daily snapshots. Add backup-now, backup-check and restore-backup. Restoring writes a new file, invalidates dashboard sessions, removes store login codes and pauses waiting deliveries.
- Add a concurrent multi-store regression test, VPS helper and log rotation. Require administrator authentication in the VPS Compose configuration.

### 0.9.0 preview

- Add optional TOTP verification to administrator password login and administrator Bearer authentication.
- Offer QR plan renewal with a pinned receiving account, single-use settlement and separate billing records.
- Show merchant revenue by day, month or year and warn about expiring plans. Add opt-in Telegram plan reminders.

### 0.8.0 preview

- Add optional TOTP authentication for merchant logins, local QR generation and administrator recovery that also revokes the old login.
- Manage per-website plan names, inclusive expiry dates and monthly order limits across all three order creation channels.
- Existing websites start without limits. Existing orders continue through reconciliation after expiry.

### 0.7.0 preview

- Issue and revoke independent store login codes under Webhooks & API.
- Add a merchant dashboard at `/merchant` with site-scoped reporting, a seven-day revenue chart, filtered XLSX downloads and payment link creation.
- Check merchant sessions on each API request and clear the dashboard when access expires or is revoked.
- Preserve the payment page's no-referrer policy when adding shared response headers.

### 0.6.0 preview

- Register websites under Webhooks & API. Assign receiving accounts, issue scoped keys, rotate secrets and suspend websites.
- Generate branded Vietnamese checkout links and view per-site order reports, revenue and activity.
- Route exact site matches to their own signed webhook. Hold ambiguous and mismatched site transfers for review.

### 0.5.0 preview

- Browse and filter orders, export Excel, group cash flow by week or month and refresh via SSE.
- Add optional staff and accountant passwords, daily SQLite backups, per-webhook HMAC signatures and explicit replay of completed webhook deliveries.

### 0.4.0 preview

- Persist HTTP checkout orders and claims in SQLite and resume pending scans on startup. Support Idempotency-Key on order creation.
- Reconcile incoming transfers atomically with notifications. Review exceptions and record decisions under Transactions.
- Check expiry and canonical payment details, report incomplete scans, and retry failed Node.js callbacks twice. See the upgrade notes before using the sample shops.

## [0.3.0] - 2026-12-28

The first start encrypts the passwords in `config.yml`, which removes the comments in that file. To go back to 0.2.3 or earlier afterwards, run `mypay decrypt-config` first.

### Security

- Bank logins, webhook and bot tokens and proxy passwords in `config.yml` are now encrypted (AES-256-GCM), so a leaked copy of the file is useless. The key is protected by Windows or the keychain of macOS, and is a separate file on Linux and in Docker. See [Encrypted passwords](docs/installation.md#encrypted-passwords).

### Added

- `mypay decrypt-config` writes the passwords as plain text again, to move to another computer. `MYPAY_KEY_FILE` chooses another file for the key.

## [0.2.3] - 2026-12-26

If you use Timo, press **Connect** after the update and enter one more OTP.

### Security

- Timo: the id by which the bank knows this device is now random. Before, it could be computed from the name of the gateway and the login, so someone who also had the password could log in without an OTP.
- The log never holds what Mypay sends to Chrome, whatever `RUST_LOG` asks for. With `RUST_LOG=trace` the bank passwords could end up in it.
- Mypay warns when it starts with `ADMIN_AUTH_DISABLED=true`.
- The published Docker image is built without a cache that other workflows can write to.

### Fixed

- On the **Overview** page, large amounts no longer run into the little charts beside them on windows of 1180 to 1440 pixels and on phones.

## [0.2.2] - 2026-12-26

### Changed

- The dashboard and the guides say that Techcombank asks for a new approval every 30 minutes. The bank ends every session then, whatever Mypay does.

### Fixed

- The first login to ACB on a new device could fail when Mypay pressed a button while the bank's page was still loading.
- The login to ACB on a new device failed when Google Chrome found the password in a list of leaked ones: Chrome opened a box of its own, which took every click on the page. The browser of Mypay no longer asks Google about the passwords of the banks.
- The tab of the browser shows the logo of Mypay.

## [0.2.1] - 2026-12-26

If you use a proxy, check its `schema` in `config/config.yml` before you update: with a wrong one the bank is no longer called.

### Added

- The **Add bank** dialog shows step by step, with pictures, how to connect Vietcombank and Techcombank. The guides have the same steps.

### Changed

- The SafeKey that ACB asks for on a new device is typed on the dashboard with a captcha service too: press **Connect**.
- The library that talks to the banks is now a stable version (`wreq` 0.16) instead of a release candidate. The banks see the same browser as before.
- With `SERVICE_DOMAIN`, Telegram calls `/bot/telegram`. The address held the token of the bot before, which some proxies write to their logs.
- The log of the container says so when Chromium runs without its sandbox.

### Fixed

- A proxy with a blank or misspelled `schema` was left out without a word, so the bank saw the address of this computer. The bank is no longer called then, and the dashboard says why.
- A refusal that names both the password and the captcha ("wrong password or code") no longer makes every scan send the password again. Mypay waits before the next login.
- IPv6 addresses and a password without a username work for proxies, and the log says why the address of a proxy could not be changed.
- The embedded library no longer ends the whole app when the program writes a line that is not JSON.
- Logins of 5 to 7 characters are hidden completely on the dashboard.
- Vietcombank gets the right browser details with the User-Agent of a phone.
- OCB renews a refused session once before it asks you to log in again, and Timo no longer takes an answer without a session for a login.
- A bank named `TEST_BANK` in any spelling keeps the simulator off.
- The types of the embedded library say which banks `startLogin()` is for, and name every state of a gateway.
- When Techcombank says that the login is not registered in Techcombank Mobile, the dashboard shows that at once. Mypay used to wait for an approval that could not come.
- The first scan right after a Techcombank login no longer fails because the bank's page loads itself again at that moment.
- Techcombank no longer logs Mypay out after 5 minutes. Mypay scrolls the bank's page a little at every scan, so keep **Scan all the time** on. In our test the bank still ended the session after about 30 minutes, and you then approve a new login.
- New Techcombank transfers are found at the next scan. The bank keeps an old list until someone opens the history, so Mypay now asks it to look for new transfers first, as the bank's own page does.

### Removed

- `ACB_SAFEKEY_CONSOLE`, which asked for the SafeKey in the terminal, and `docker attach` for it.

## [0.2.0] - 2026-12-26

The first public release.

### Added

- `/admin/queues`, a built-in page for webhook and bot deliveries with a **Send again** button.
- A **Settings** page on the dashboard: Vietnamese or English, light or dark mode, automatic refresh, and how often the banks are scanned. Scan settings apply without a restart.
- A **Notifications** page that sends payments, bank errors and a daily report to Telegram, Discord or email (Gmail or your own domain). Telegram finds the chat by itself and answers `/today`, `/week`, `/latest` and `/banks`.
- The webhook page also explains the API, with commands ready to copy. The MCP page is only about AI tools.
- The cash flow and the transactions can be shown for a day, a week, a month or any dates.
- Program files for Linux, macOS and Windows, so Docker is optional. The one-command installer asks which one you want.
- `mypay install` keeps Mypay running: it starts with the computer and again after a crash, on Windows, macOS and Linux, without administrator rights. `mypay uninstall` turns that off. An update that does not start gives way to the version before it. The Docker version is always on too.
- The README and all guides are also in Vietnamese, with pictures of the dashboard, and can be built as a documentation site.
- The installer adds a **Mypay** icon that opens the dashboard in its own window, and uses the next free port if another program already uses 3001. On Windows it can also be started with a double click on `Mypay-Setup.cmd`.
- A **Get started** box for new installations, and a switch for the simulator in **Settings**. It no longer needs a change in `mypay.env` and a restart.
- Mypay can get the Device ID of Vietcombank and TPBank from a browser window in which you log in, instead of the developer tools.
- MB Bank and ACB work without a captcha service: you type the captcha (and the ACB SafeKey) on the dashboard.
- A prompt on the **Webhooks & API** page that lets an AI tool connect a website which cannot reach Mypay, with your account filled in.
- After `mypay install`, Windows and macOS do not go to sleep by themselves. Turn that off with `KEEP_AWAKE=false`.
- The documentation site has a demo of the dashboard.

### Changed

- Mypay is now a single Rust program (`mypay`). The server no longer needs Node.js, Redis or `vcb-sidecar`.
- Outside Docker, Mypay uses port 3001 instead of 3000 and only accepts connections from the same machine, unless `MYPAY_HOST` says otherwise.
- Transactions and the delivery queue are stored in SQLite (`config/mypay.db`) instead of Redis.
- Vietcombank captchas are read by a bundled ONNX model, and requests use Chrome's TLS fingerprint, with `proxy` support.
- MB Bank, ACB and Techcombank use the Chrome, Chromium or Edge already on the machine (or `CHROME_PATH`) instead of Playwright.
- Invalid bank settings on the dashboard answer `400` with a reason instead of `500`.
- Every method of the embedded `createMypay()` returns a `Promise`, including `stop()`. Vietcombank no longer needs `solveCaptcha`.
- The dashboard is blue instead of green, with less rounded corners and a new logo. The layout
  follows the browser zoom from 50% to 300%, and the side bar stays in place while scrolling and shows the name of each button when you point at it.
- Banks are scanned all the time by default, not only while a payment is expected. Turn it off in **Settings** or with `GATEWAY_AUTO_CRON=false`.
- Bank errors are reported once per outage, also when continuous scans are off or a bank needs you to log in again.
- The login page has a new layout for computers, tablets and phones, and can show the password.
- API messages, logs and documentation are in English. The dashboard stays in Vietnamese by default and can be switched to English.

- A failed webhook or bot message is tried again for about a day (9 times) instead of 3 times in 3 minutes, and **Send again** also works while it waits.
- Webhooks do not follow redirects. Enter the final address.
- The Docker image runs Mypay as a normal user instead of root. The files of an older installation are handed over at the first start.
- New webhook tokens need at least 16 characters. Shorter ones keep working.
- Fake transfers of the simulator no longer count in the totals of the dashboard and the bots.
- `ADMIN_AUTH_DISABLED=true` only opens the dashboard at `localhost`, an IP address, a name of the home network or `SERVICE_DOMAIN`.

### Fixed

- A login that the bank refuses is no longer repeated every few seconds, which could lock the bank account. Mypay stops until you correct the login details, or waits longer each time if the reason is unclear.
- One transfer can no longer pay for two orders.
- A transfer is no longer dropped when the bank uses its reference again on another day.
- Money leaving an MB Bank account is no longer reported as an incoming transfer of 0 đ.
- Transfers for which the bank only gives the date now match their order.
- On the dashboard, Escape or a click beside a form asks before it discards what you entered, one failed request no longer keeps the other lists from updating, and an older search answer no longer replaces a newer one.
- A stranger who keeps entering wrong passwords no longer locks the owner out of a browser that was logged in before, nor an AI tool that uses a password of 24 characters or more.
- A scan that waited for a refused login no longer sends the same password a second time, and **Connect** does not repeat a wrong password either.
- After an error, further requests within 10 seconds get the same error instead of asking the bank again.
- An order code such as `DH1234` is no longer found in the transfer for `DH12345`, and a code of your own no longer takes a transfer that belongs to a payment request of Mypay.
- A transfer that could not be stored no longer confirms an order at `/api/public/check`.
- Pausing the scans twice no longer ends the longer pause early.
- Changing a gateway to another bank no longer keeps the login details of the old one, and turning a bank on or off needs an explicit `enabled`.
- With MCP, empty fields of `update_webhook` keep their value instead of matching every transaction.
- A real bank named `test_bank` is no longer replaced by the simulator.
- The login and Device ID windows of the dashboard survive a short loss of the connection, and two open pages no longer disturb each other.
- Folders of the browser that a crash left behind are removed.
- A bank that is down for a moment no longer costs a new login, nor another captcha or OTP from you. **Connect** logs in again when the last scan failed.
- Bank alerts: saving a bank during an outage no longer sends the alert twice or loses the "works again" message, and a mistyped OTP sends none.
- Banks start side by side, so one that waits for its login no longer holds up the others.
- Two transfers with the same reference to two accounts at one bank are both reported.
- A webhook that does not answer no longer holds up the others, and deliveries to a deleted webhook or bot stop at once.
- Fields that a request to change a webhook or a notification leaves out keep their value.
- With `SERVICE_DOMAIN`, Mypay keeps trying until Telegram accepts its address.
- One damaged row in `mypay.db`, or a strange number for `change_interval_in_sec`, no longer stops Mypay.
- `mypay uninstall` on Windows can no longer end another program that got the number of an old Mypay process.
- A login that the bank refused is not repeated after a restart either.
- A gateway whose `proxy` is missing in `config.yml` reports an error instead of calling the bank without it.
- A transfer without a readable date is skipped and logged instead of getting the time of the scan, and one that comes back without a time is no longer reported twice.
- You hear that a login is needed also after an outage, a bot that cannot be reached gets the alert later, and the daily report is not lost while the computer sleeps.
- Messages longer than Telegram or Discord allow are shortened instead of failing.
- Bot commands and reports only show the payments that the notification is meant for.
- The dashboard counts days in Vietnam's time in every time zone, finds older transactions when you search, and a slow save no longer closes another form.
- The delivery queue finds old failed deliveries when you filter by status.
- `mypay install` refuses a second installation in another folder instead of turning the first one off, stops the running version only when the new one is ready next to it, is not left with half a program by a power cut, and always starts the version before when the new one fails.
- The installer no longer stops when `config/mypay.env` does not exist, and says so when the app does not run on an old system.
- Techcombank keeps working when its page renews the session by itself, and an ACB login that did not help is not repeated in the same scan.
- Timo and OCB no longer lose the session or a transfer when the bank answers with an error page or an unreadable time.
- Two banks that share a proxy no longer use it while its address changes.
- One email address that does not exist no longer keeps the others from getting the message.
- A webhook or bot in `config.yml` with an invalid regex stops Mypay at the start with a message, like any other wrong entry, instead of never getting a payment.
- `/gateways/scan` and the MCP tool `scan_gateway` show the same transfer IDs as the webhooks.
- A pause that starts while a bank is still logging in is no longer lost.
- With Cloudflare Access, the dashboard says that your session has expired instead of "Mypay does not answer".
- With Docker, settings in `.env` that only fit the app (`MYPAY_HOST`, `CHROME_PATH`, `TECHCOMBANK_HEADLESS`, `ACB_MANUAL_LOGIN`) no longer break Mypay, and the health check no longer creates files that Mypay cannot read.

### Security

- The webhook token is not sent on to an address that the webhook redirects to, and the dashboard warns about `http://` addresses outside your own network.
- Chromium runs with its own sandbox in Docker Compose.
- Logging out ends the session on the server, so a copied cookie stops working. Other websites can no longer log you out or use up your login attempts.
- A webhook that moves to another server or port needs a new token, so the old one is not sent there.
- The description of a transfer can no longer put links or other formatting into Discord messages.
- `failureReason` of a payment request no longer shows the error of the bank.
- `mypay.env` and `mypay.db` are closed to other accounts of the computer even if they existed before, and a failed change of `config.yml` leaves no copy behind.
- On Linux, `sudo mypay install` refuses a folder of another account, which could otherwise replace the program that root runs.
- `install.sh` does not install the app as root unless you ask for it with `MYPAY_MODE=app`, and keeps the transactions it moves from version 0.1 closed to other accounts.
- On Windows, a new data folder outside your own (`MYPAY_DIR`) is closed to the other accounts of the computer, and `Mypay-Setup.cmd` never runs a program that lies beside it.
- The dashboard sends a content security policy, and requests from other websites are also refused where the browser does not label them.
- Mypay keeps at most 20,000 payment requests in memory.
- MCP clients are told that strangers write the transfer descriptions, and which tools change something.
- Connecting another Telegram chat takes the right to `/pause` away from the owner of the old one, and a connection code works once.
- Answers with payments and settings are not kept in the cache of the browser, and **Back** after logging out does not show the dashboard again.
- The release and test workflows use fixed commits of the GitHub Actions they need.

### Removed

- The USDT gateways (`TRON_USDT_BLOCKCHAIN`, `BEP20_USDT_BLOCKCHAIN`). A USDT transfer carries no order code, so it could never confirm an order. Delete them from `config.yml`, or Mypay will not start.
- Redis, BullMQ, Bull Board, `vcb-sidecar`, Playwright and `docker-compose.dev.yml`.
- The variables `DISABLE_SYNC_REDIS`, `REDIS_HOST`, `REDIS_PORT`, `REDIS_PASSWORD` and `VCB_SIDECAR_URL` are ignored.

### Upgrading

- Move your transactions from Redis to `config/mypay.db`. The one-command installer does it for you. See [From 0.1 to 0.2](docs/upgrading.md#from-01-to-02).
- If you embed Mypay in Node.js, add `await` to every call. See [the embedding guide](docs/embedding-nodejs.md#from-01-to-02).
- If your code compares the text of error messages, use the HTTP status instead, because the messages are now in English.

## 0.1.0 (never published)

The first version, written in NestJS. It ran on the author's own server before the source code was prepared for release.

### 2026-12-25

- One-command installation, and automatic creation of `config.yml`, the dashboard password and the API token.
- Password login, with Cloudflare Access as an option.
- `SIMULATOR=true` with the fake bank `test_bank`.
- Embeddable `createMypay()` for Node.js.
- Sample shops for Express, Next.js and PHP, and `AGENTS.md` for AI tools.

### 2026-12-24

- VPBank, VietinBank, BIDV, OCB and Timo, with a **Connect** button for banks that ask for a captcha or OTP. Tested on sample data only.
- The `/demo` page with sample data.

### 2026-12-12

- First use on a real server, with a login to a real Vietcombank account.
- The project takes the name Mypay.
- A new dashboard behind Cloudflare Access, with webhooks edited and tested from the page.
- The MCP server at `POST /mcp`.
- Fast scans while a payment request is waiting, and `POST /api/public/check` for an "I have paid" button.

[Unreleased]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/compare/v0.3.0...main
[0.3.0]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases/tag/v0.3.0
[0.2.3]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases/tag/v0.2.3
[0.2.2]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases/tag/v0.2.2
[0.2.1]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases/tag/v0.2.1
[0.2.0]: https://github.com/NamHuynh208/Mypay-qr-payment-checker/releases/tag/v0.2.0
