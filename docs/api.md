# API and webhooks

## How a payment is confirmed

### While a payment is expected

1. Connect a bank on the dashboard. For VietinBank, BIDV, OCB and Timo, press **Connect** to verify the login.
2. Your backend calls `GET /api/payment-requests/targets` and picks a `gatewayName`.
3. It sends `amount` and `gatewayName` to `POST /api/payment-requests`, stores the returned `id` with the order and shows the `qrUrl` image to the customer.
4. While a request is unpaid, Mypay scans that bank every 5 seconds by default. If the bank keeps failing, the pause grows up to 60 seconds.
5. Your backend reads `GET /api/payment-requests/:id`. The status becomes `success` when a transfer matches all of these:
   - the receiving account,
   - the amount,
   - the transfer description,
   - a time no earlier than two minutes before the request was created. If the bank only gives the date, the whole day counts.

   One transfer pays for one request only.

Every call in steps 2 to 5 needs `Authorization: Bearer <GATEWAY_API_TOKEN>`. Call the API from your backend only and never expose this token to a browser.

Mypay passes every new transaction it finds to the webhook and bot filters, so a notification can belong to a different order.

A request expires after 15 minutes (its status becomes `expired`). The server stores orders in SQLite and resumes unexpired orders on restart. The memory cache holds up to 20,000 requests and answers 429 above that, so do not let a robot create orders on your website. Valid amounts are `2,000` to `9,999,999,999,999` VND.

### Idempotent creation and review

Optionally send an `Idempotency-Key` header of 1–128 visible ASCII characters without spaces. Use a server-wide unique key per order. Repeating the key with the same amount and gateway returns the original order, even after expiry. A changed amount or gateway returns HTTP 409.

Open **Transactions → Payment review**. The optional `reviewReasons` array lists open exceptions. Reasons include `underpaid`, `overpaid`, `late_payment` (received or detected after expiry), `ambiguous` (multiple codes), `invalid_time` and `duplicate` (additional transfer). Only transfers matching the bank, account and a Mypay order code enter the queue. Keep continuous polling on to detect payments after expiry.

- `GET /api/admin/reviews` returns up to 100 entries. Use `before=<id>` for older items and `history=true` for decisions.
- `POST /api/admin/reviews/:id` accepts `{"decision":"approve","note":"Statement checked"}` or `dismiss`. An administrator or accountant must give a reason of 1–500 characters. Approving a short payment settles the whole order. Transfers are never summed automatically.

Approval marks the Mypay order as `success` and records the operator, timestamp and reason. It issues no refund and sends no additional webhook. Query the order API and update the shop separately. SQLite retains orders and review history beyond the 180-day transfer retention period. Once the source transfer is deleted, its review can only be dismissed.

### Continuous polling

By default each gateway also reads its history every `repeat_interval_in_sec` (10 seconds for banks added on the dashboard), so transfers without a payment request are found too. Choose another interval or turn it off in **Settings** on the dashboard, or with `GATEWAY_AUTO_CRON=false`. Banks that need you to log in are left alone until you do.

### When your website cannot reach Mypay

Mypay on your own computer cannot be called by a website on the internet, but it can call the website. So leave out `POST /api/payment-requests`:

1. Your website makes its own code for the order, for example `PAY7K2M9XQAB1`, and stores it with the amount.
2. It shows a QR image with both, using your bank's [BIN](banks.md#supported-gateways) and account number:

   ```text
   https://img.vietqr.io/image/970436-ACCOUNT_NUMBER-compact2.png?amount=50000&addInfo=PAY7K2M9XQAB1
   ```

3. It waits for the [webhook](#webhooks), and finds the order by the code and the amount.

Keep **Scan all the time** on in **Settings**, because Mypay does not know when an order is waiting. The **Webhooks & API** page of the dashboard has a prompt for AI tools that builds all of this with your account filled in.

## VietQR

`qrUrl` is a VietQR Quick Link:

```text
https://img.vietqr.io/image/<BANK_ID>-<ACCOUNT_NO>-qr_only.png
```

The customer must transfer the exact amount with the exact `description`. To check right away, call `POST /api/payment-requests/:id/verify`. These variables limit the total time, the pause and the number of reads of one verification:

```dotenv
PAYMENT_CHECK_TIMEOUT_SEC=30
PAYMENT_CHECK_INTERVAL_SEC=15
PAYMENT_CHECK_MAX_ATTEMPTS=2
```

If the first read finds nothing, Mypay waits and reads again. If the bank itself fails, the request reports that error instead of "not found".

Each `verify` attempt writes a `PaymentCheck` log line with the gateway, the attempt, the number of transactions read and whether one matched. Fast scans only write it when a transfer matches. The line never contains passwords, tokens or transfer descriptions.

## API

These routes need `Authorization: Bearer <GATEWAY_API_TOKEN>` and answer 401 without it. Errors look like `{"message": "..."}`.

### Payments

| Method | Route                              | Purpose                                    |
| ------ | ---------------------------------- | ------------------------------------------ |
| `GET`  | `/payments`                        | Stored payments, 500 at most.              |
| `GET`  | `/api/payment-requests/targets`    | Accounts that can receive money by VietQR. |
| `POST` | `/api/payment-requests`            | Create a payment request.                  |
| `GET`  | `/api/payment-requests/:id`        | Read the status of a request.              |
| `POST` | `/api/payment-requests/:id/verify` | Read the bank history and check a request. |

```bash
curl -X POST http://localhost:3001/api/payment-requests \
  -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"amount":50000,"gatewayName":"mb_bank_1"}'
```

### Gateways

Pause the polling of a gateway for a number of seconds:

```bash
curl -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  'http://localhost:3001/gateways/stop-gate?name=mb_bank_1&time_in_sec=600'
```

This only affects continuous polling; on-demand checks still reach the bank. When the pause ends, polling of that gateway starts even if `GATEWAY_AUTO_CRON=false`. A new pause replaces the running one.

Scan a gateway now:

```bash
curl -X POST -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' -d '{"name":"mb_bank_1"}' \
  http://localhost:3001/gateways/scan
```

It returns `{"payments":[...]}`, 400 without a name, 404 for an unknown gateway, or 429 with `retryAfterSeconds` when called again within 15 seconds, also after an error. It only returns the list: nothing is stored and no webhook is sent.

## Webhooks

![The Webhooks & API page](images/webhooks.png)

Add webhooks on the dashboard or in `config/config.yml`:

```yml
webhooks:
  local_webhook:
    url: 'http://localhost:4000/api/payment/callback'
    token: 'local-webhook-token'
    conditions:
      content_regex: '.*'
      account_regex: '.*'
```

A webhook only receives transactions that match both regexes. With a regex that is not valid, Mypay does not start and names it in the log. Mypay sends this JSON in a `POST` request:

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

Deliveries are stored in `config/mypay.db` and tried again until your server answers with a 2xx status: 9 times within about a day, with pauses that grow from 1 minute to 12 hours. Redirects are not followed, so enter the final address. Use `https://` outside your own network, because the token is part of the request. Check the `token`, and ignore a `transaction_id` you have already handled. If a bank uses a reference again for another transfer, Mypay adds the day and the amount to it (`...#20261225-50000`), so the id stays unique. [AGENTS.md](../AGENTS.md#webhook) lists the full rules for a safe receiver.

### Try webhooks on your own machine

This small Node.js server prints every webhook it receives. It is for local tests only.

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

Leave it running and check it from a second terminal:

```bash
curl -i -X POST http://localhost:4000/api/payment/callback \
  -H 'Content-Type: application/json' \
  -d '{"token":"local-webhook-token","payment":{"amount":20000,"content":"PAYTEST"}}'
```

The first terminal prints:

```text
WEBHOOK: {"token":"local-webhook-token","payment":{"amount":20000,"content":"PAYTEST"}}
```

The right webhook URL depends on where each side runs:

| Mypay runs    | Your receiver runs             | URL                                                 |
| ------------- | ------------------------------ | --------------------------------------------------- |
| On the host   | On the host                    | `http://localhost:4000/...`                         |
| In Docker     | On the host                    | `http://host.docker.internal:4000/...`              |
| In Docker     | In the same Compose project    | `http://<service name>:4000/...`                    |

Inside a container, `localhost` is the container itself. The Compose files in this repository already map `host.docker.internal` on Linux. After editing `config/config.yml`, run `docker compose restart app` (Docker) or `./mypay install` (app).

A token needs at least 16 characters; **Generate** on the dashboard makes one. Shorter ones from an older installation keep working, but replace them, because anyone may try tokens at `/api/public/check`. When you move a webhook to another server or port, enter a new token too.

## "I have paid" button

`POST /api/public/check` lets your backend ask whether an order has been paid. Two layers protect it:

- Mypay: `Authorization: Bearer <webhook token>`. The answer only covers transactions that match that webhook's `content_regex` and `account_regex`.
- Cloudflare Access, if you use it: a separate application for `/api/public` with a Service Auth policy and a service token for the merchant (`CF-Access-Client-Id` and `CF-Access-Client-Secret` headers). That token cannot open the dashboard, the admin API or `/mcp`.

```bash
curl -X POST http://localhost:3001/api/public/check \
  -H "Authorization: Bearer $WEBHOOK_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"content":"PAY7K2M9XQAB","amount":50000}'
```

The order code needs at least 6 letters or digits. `DH1234` is not found in `DH12345`, but give all codes the same length anyway, so that no code is part of another one. A transfer that has paid for one code is not counted for another. Mypay looks for it in the normalized description of transfers from the last 24 hours with the exact amount. Results are reused for 10 seconds. After each call Mypay keeps scanning for 5 more minutes (every 5 seconds by default), so a transfer that arrives later still triggers the webhook.

The answer is `{"paid": true, "payment": {...}}` or `{"paid": false, "payment": null}`; 401 for a wrong token, 400 for invalid data, 503 when no match is found and at least one eligible bank could not be read. Behind Cloudflare Access, `scripts/test-public-check.ps1` tries both layers without showing your tokens.

The server stores transfer claims in SQLite. Transfers naming multiple distinct Mypay QR codes require manual review. Public checks use a strict 24-hour cutoff on the bank timestamp, including date-only records.

## Orders and reporting

Open **Orders** to search by code, order ID, settled transaction ID or gateway. Each page shows up to 50 orders. Filter by **Needs review** and select the badge to open the relevant payments. Received amounts refer to settled transfers. Unassigned amounts appear in the review panel.

- `GET /api/admin/orders` accepts `query`, `status`, `from`, `to` and `before`. Status options are `pending`, `success`, `failed`, `expired` and `review`. Dates use creation time in Vietnam (YYYY-MM-DD). An extra 51st row indicates more data. Pass the 50th row’s `cursor` as `before` for the next page.
- `GET /api/admin/orders.xlsx` exports up to 10,000 matching orders with a TEST or Live column. Omit `before` to start with the latest record. The cash flow chart uses real transfers by receipt date so its totals can differ from orders by creation date.
- `GET /api/admin/events` sends SSE change notifications. The browser fetches fresh data through the API and reconnects automatically. Disabling auto-refresh also disables the stream.
- Administrators can confirm a replay of a completed webhook from the queue. Check its current destination and the shop's duplicate protection before replaying.

### Webhook signatures

Set `WEBHOOK_SIGNING_KEYS` on the server to a JSON object mapping each webhook name to an independent secret, for example `{"shop_1":"<independent random key of at least 32 bytes>"}`. Set the matching key as `MYPAY_SIGNING_KEY` in the shop. Never use the body token as the key. Restart after changing these settings.

For configured webhooks, Mypay sends `X-Mypay-Timestamp` (Unix seconds) and `X-Mypay-Signature` containing `v1=` followed by lowercase hexadecimal HMAC-SHA256 over the timestamp, a period and the raw HTTP body bytes. All three example shops check the signature, a 300-second clock window, token and transaction ID. Without keys the existing token check remains in effect. Synchronize clocks and use HTTPS.

## Websites and payment links (0.6 preview)

An operator creates a website under **Customers → Add website**. Issue a separate store login for the owner as described below. The operator dashboard, staff, accounting, global API token and operator notifications remain deployment-wide. Give a merchant only its website credentials. Keep secrets on the backend.

- Admin `POST /api/admin/sites` accepts `{"title":"Shop A","owner":"Lan","gateways":["test_bank"],"limit":120}`. Optional `logo` is a PNG/JPEG data URL up to 48 KiB decoded. Optional `webhook` is an HTTPS URL without embedded credentials. Use the simulator only in development.
- Save `apiKey`, `webhookToken` and `signingKey` immediately. Only creation and `POST /api/admin/sites/:id/rotate` return them. Rotation replaces all three, including those used on subsequent delivery attempts. The API key is stored as a digest. Protect the configuration file and back it up with the database and encryption key.
- Admin `GET /api/admin/sites` lists websites and targets. `GET /api/admin/sites/:id` includes totals and the latest 50 activities. POST to `/api/admin/sites/:id/disable` or `/enable` to suspend or resume site API access, links and webhook delivery. Settlement continues for existing transfers. Check failed deliveries after reactivation.
- Use `Authorization: Bearer <apiKey>` on the payment request endpoints above. Account access is pinned to gateway, bank and account number. Idempotency keys are scoped per website. The fixed 60-second request window allows 1–600 requests per website per process and resets on restart. Wait before retrying HTTP 429.
- `GET /api/site/orders`, `GET /api/site/orders.xlsx` and `GET /api/site/summary` always use the caller's website. Admin reports accept `?site=<id>`. Paid counts include simulated orders. Revenue excludes TEST and uses the actual settled amounts.
- Create a request with the website key or POST the same amount and gatewayName to `/api/admin/sites/:id/links` as admin. Append the returned `paymentPath` to a trusted public HTTPS origin. The dashboard uses its own origin. Anyone with this link can view payment instructions for the 15-minute order. Expose only GET `/pay/:link`, `/pay/:link/status` and `/pay.js` on a public checkout proxy. Real QR images can use img.vietqr.io with the receiving account, amount and reference. Recheck status from your backend before fulfilling an order.
- Only an exact automatic match queues the website's signed webhook, using the HMAC format above. Site-coded payments bypass global webhooks. Manual decisions require checking order status. Deduplicate transaction IDs and reject simulated payments in production.

## Merchant dashboard (0.7 preview)

1. Enable administrator authentication and use HTTPS. Go to **Customers**, select an enabled website and choose **Issue store login**. This works with existing 0.6 sites. No store has login access by default.
2. Send the owner the `/merchant` address and the generated login code through a private channel. This reusable code is displayed only when issued. A store owner needs neither the administrator password nor the website API key. A reverse proxy for the dashboard needs `/merchant`, `/merchant.js`, `/prefs.js` and `/api/merchant/*`, in addition to the checkout routes above. Keep admin routes private.
3. Each website has one login and one active eight-hour session. Signing in again replaces the previous session. The owner can create payment links, filter orders, export Excel and view seven days of revenue by transfer date in Vietnam. The account dropdown only shows approved accounts. Link creation shares the website API limit. The dashboard displays totals across all dates even when the order list is filtered.
4. Choose **Revoke store login** to cancel the code and session, or issue another code to replace both. API and webhook keys are independent. Suspension blocks login, and reactivation requires a fresh session. After revocation, requests fail immediately and an open dashboard checks every 30 seconds while visible. Previously downloaded files stay on the device.

Admin POST endpoints `/api/admin/sites/:id/owner-login` and `/api/admin/sites/:id/owner-revoke` manage access. The first returns `password` once. Only digests are stored in SQLite. Protect backups and revoke or replace codes after restoring an older database, since this can restore earlier access. The activity log records issuance, revocation, login, logout and order creation.

## Merchant two-factor authentication and service plans (0.8 preview)

On `/merchant`, open **Two-factor authentication**, enter the store login code and choose **Set up 2FA**. Scan the QR code with an authenticator app or type the displayed secret. Confirm with a six-digit code within ten minutes. A fresh login cancels pending setup. Keep the server clock synchronized. Each accepted time step can be used once. After five incorrect attempts, wait one minute.

Merchant login accepts `{"password":"store_…","code":"123456"}` at `POST /api/merchant/login`. The code is required only after activation. To disable 2FA, enter the login code and a fresh authenticator code. Reissuing a store login retains its active second factor. For a lost device, verify the owner's identity, use **Reset 2FA** under **Customers** and issue a new login. The reset endpoint `POST /api/admin/sites/:id/owner-reset-2fa` also revokes the old login and session. This feature applies to store owners. Operator login and API credentials are independent.

The server generates the QR locally and encrypts the TOTP secret in SQLite using the configuration vault. Setup requires a usable encryption key. Back up the key separately. Before rolling back to a version that ignores 2FA and quotas, block merchant and order-creation access.

Under **Customers → Service plan**, enter a name, monthly order count and last valid date. A blank limit or date means unlimited or no expiry. GET and POST `/api/admin/sites/:id/plan` read and replace the plan. A sample request is `{"name":"Starter","monthlyLimit":100,"validUntil":"2027-12-31"}`. Omitted optional fields clear their previous values.

- Existing sites start unlimited. Usage counts all new orders including test, expired and unpaid orders since the start of the current calendar month in Vietnam, including orders created before assignment. Changing plans preserves the count.
- Creating an order from the website API, administrator or store dashboard uses the same allowance. Retrying a matching Idempotency-Key returns the original order. New orders over the limit or past expiry receive HTTP 409. Existing links retain their own expiry and can still settle. Reporting remains available.
- Plans are assigned manually. There is no automatic billing or renewal.

## QR renewal and merchant reports (0.9 preview)

Under **Customers → Service plan**, set an expiry date, select the operator's receiving account and enter a fee and number of days. Leave the account blank to disable renewal. POST the complete plan to `/api/admin/sites/:id/plan`, for example `{"name":"Starter","monthlyLimit":100,"validUntil":"2027-12-31","renewalGateway":"billing","renewalPrice":100000,"renewalDays":30}`. A pending renewal locks edits for up to 15 minutes. Confirm the selected account before saving. Its bank and account number are pinned.

- The merchant dashboard warns during the last seven days. `GET /api/merchant/overview?group=day` accepts day, month and year for 7 days, 12 months or 5 years of revenue in Vietnam time. All-time totals remain unchanged.
- From the merchant session, POST `{"revision":"…"}` with the current plan revision to `/api/merchant/renew`. Reopening a pending invoice returns the same QR. Check `GET /api/merchant/renew/:id` for appliedUntil. A matching live transfer extends the plan once, starting the day after its current last day or today if already expired. The monthly allowance does not reset.
- Test transfers cannot extend plans. Late, ambiguous or incorrect transfers require operator review and manual plan adjustment. Check for existing settlement before adjusting. Billing orders do not consume merchant quota, contribute to store revenue or trigger store webhooks. Global operator reports still include incoming funds. Back up SQLite and configuration together. Resolve pending invoices before downgrading.

## Customers and pricing templates (1.1 preview)

Open **Customers** as administrator. Each website has a separate profile even when the owner labels match. Search by owner, title, plan or ID, sort by expiry or lifetime revenue and expand a profile to manage it. Active means enabled, unexpired and below the order limit. The expiry filter includes today and the next seven days. Filters apply to the list. The totals above it cover all websites.

- `GET /api/admin/customers` returns sites, targets and templates. The site stats include the most recent merchant login, 2FA status, plan, usage and paid count. Revenue excludes test orders. POST `{"title":"Shop A","owner":"Lan","limit":120}` to `/api/admin/sites/:id/profile` to update these three fields. Changing the owner label preserves access. When transferring ownership, revoke the previous login, reset its 2FA, rotate credentials and review the configured callback and bank account separately.
- Open **Pricing templates** to save a name, monthly order limit, fee and duration. Under **Service plan**, choose the template, verify the receiving account and final valid day, then save. Applying copies the terms. Editing or deleting a template leaves existing plans unchanged.
- GET or POST `/api/admin/plan-templates`. Create with `{"name":"Starter","monthlyLimit":100,"price":100000,"days":30}`. Include the numeric id to update. Delete with `DELETE /api/admin/plan-templates/:id`.
- `GET /api/admin/sites/:id/renewals` and `GET /api/merchant/renewals` show the latest 50 requests. The merchant session selects its own website. A test payment does not extend a plan. The history lists requests only. Tax invoices are outside this feature.
