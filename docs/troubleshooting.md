# Troubleshooting

## Mypay does not start

Read the end of `mypay.log` (app) or run `docker compose logs --tail 50 app` (Docker). The line that starts with `Mypay could not start:` says what to fix.

- **`localhost:3001` does not open:** with the app, run `./mypay install` again. With Docker, check that Docker Desktop is running, then run `docker compose ps`. If another program uses port 3001, add `PORT=3002` to `.env` and run `./mypay install` or `docker compose up -d` again.
- **`Could not decrypt ... in config.yml`:** the key is missing or belongs to another computer. See [Encrypted passwords](installation.md#encrypted-passwords).
- **Forgotten dashboard password:** open `config/mypay.env`, or run `docker compose exec app cat config/mypay.env`.
- **Too many wrong passwords:** wait one minute, or use a browser you have logged in with before.
- **Webhooks do not reach a website on the same machine:** inside Docker, `localhost` is the container itself. Use `http://host.docker.internal:<port>/...`.

## Cannot connect to the Docker daemon

Open Docker Desktop, wait for the engine to start, then check:

```bash
docker info
```

The `Server` section must show daemon details, not `Cannot connect to the Docker daemon`.

## Chrome or Chromium was not found

MB Bank, ACB and Techcombank need Chrome, Chromium or Edge. Outside Docker, install one of them or set `CHROME_PATH` to the browser's executable.

## Mypay stopped logging in to the bank

The bank refused the login. Mypay does not send a wrong password again, so that the bank does not lock the account. Check that you can log in on the bank's own website, then edit the bank on the dashboard, correct the login details and save. If the bank's answer was unclear, Mypay tries again by itself after 5 minutes, then after 30 minutes, 2 hours and 6 hours.

## Wrong captcha

Press **Connect** again and type the new image. A captcha service (`CAPTCHA_API_BASE_URL`, with Docker `CAPTCHA_API_BASE_URL_DOCKER`) misreads an image now and then. Vietcombank captchas are read locally. Avoid very short scan intervals, which can cause many logins.

## ACB history cannot be read the first time

Press **Connect** and enter the SafeKey, and the captcha when Mypay asks for it. Outside Docker, on a machine with a display, `ACB_MANUAL_LOGIN=true` opens a browser window instead. Mypay keeps the verified browser in `.browser-data`. With a captcha service, it logs in again when an old session expires and retries the history once.

## TPBank received the money but the payment is not confirmed

Call `POST /api/payment-requests/:id/verify`, then look for `PaymentCheck` in the log:

- `payments=0`: the API has not returned the transaction yet, or the wrong account is being read.
- `payments` above `0` but `matched=false`: check the amount, the `PAY...` description and the receiving account.
- If TPBank answers `401`, Mypay logs in again and retries once.

## Mypay cannot get the Device ID

Mypay opens the window on the computer it runs on, so look there, not on your phone. With Docker or on a server there is no window: follow **Or get the Device ID by hand** in the form. If the window stays open and nothing is found, the bank may have changed its page; the manual steps then fail too, so please [open an issue](https://github.com/lehuunghi/MyPay/issues).

## Vietcombank reports `20231`

Check that:

- You verified the browser with Vietcombank and chose to save it.
- `device_id` was read on the Vietcombank website itself.
- `user_agent` in the settings is the User-Agent used for that verification.
- The browser profile and anti-fingerprinting settings have not changed since.

## Vietcombank reports `030`

Vietcombank only returns the last 30 days. Set `get_transaction_day_limit` to 30 or less.

## Techcombank history cannot be read

Check that:

- The Chromium window opened by Mypay is logged in and the login was approved in Techcombank Mobile.
- `login_id` and `password` are correct if Mypay runs headless or on a server.
- `account` is the receiving account in Techcombank.
- `TECHCOMBANK_LOGIN_TIMEOUT_MS` gives you enough time to approve on your phone.
- If no request reaches your phone, log in at `onlinebanking.techcombank.com.vn` yourself. When the page asks you to download and register Techcombank Mobile, this login is not registered in the app on your phone. Most often `login_id` is the phone number instead of the **Tên tài khoản** (account name): see [where to find it](banks.md#techcombank).
- After a session expires, you approve the new login request in Techcombank Mobile. Mypay sends it by itself when `login_id` and `password` are set. Update the app to its newest version and open it first: the request ends after about 2 minutes. If you missed it, save the bank again to get a new one at once.

## A transaction does not show up

Check:

- The gateway is on and its status is not `error`.
- The receiving account, the amount and the `PAY...` description are right.
- The bank itself already shows the transaction.
- The time limits and number of checks in `.env`.
- `get_transaction_day_limit` and `get_transaction_count_limit`.
