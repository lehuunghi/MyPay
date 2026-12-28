# Mypay: guide for AI agents

- **Working on Mypay itself** (this repository): read `CLAUDE.md` and skip the rest of this file.
- **Adding Mypay to another application**: follow this file. Working samples are in `examples/` (Express, Next.js, PHP).

## What Mypay does

Mypay reads the shop owner's bank history, matches incoming transfers with payment requests and sends webhooks. Money goes straight to the owner's bank account. Mypay never holds money and cannot make refunds.

## Environment variables of the application

| Variable              | Value                                                                     |
| --------------------- | ------------------------------------------------------------------------- |
| `MYPAY_URL`           | `http://localhost:3001` on the same machine                               |
| `MYPAY_API_TOKEN`     | `GATEWAY_API_TOKEN` from Mypay's `config/mypay.env`                       |
| `MYPAY_WEBHOOK_TOKEN` | Token chosen when the webhook was added on the dashboard, 16 characters or more |
| `MYPAY_GATEWAY`       | `test_bank` while testing, the bank's name on the dashboard in production |

Never expose these tokens to the browser and never commit them. Never ask the user for a bank password; they enter it on the Mypay dashboard themselves.

## Create a payment request (backend only)

```http
POST {MYPAY_URL}/api/payment-requests
Authorization: Bearer {MYPAY_API_TOKEN}
Content-Type: application/json

{"amount": 50000, "gatewayName": "test_bank"}
```

Answers 201:

```json
{
  "id": "uuid",
  "amount": 50000,
  "description": "PAY7K2M9XQAB",
  "status": "pending",
  "qrUrl": "https://img.vietqr.io/...",
  "expiresAt": "2026-12-25T08:15:00.000Z"
}
```

- `amount` is a whole number of VND, at least 2000.
- `description` is the required transfer description. Store it with the order and show it to the customer.
- Use `qrUrl` directly as an image `src`. For `test_bank` it is a `data:` image that cannot be scanned.
- Errors look like `{"message": "..."}` with status 400 (invalid data) or 401 (wrong token).

`GET /api/payment-requests/:id` with the same header returns the status `pending`, `checking`, `success`, `failed` or `expired`. Requests expire after 15 minutes, live in memory only and are lost when Mypay restarts. **Your application's database must hold the state of an order**, and the webhook is the main confirmation.

## When the application cannot reach Mypay

Mypay often runs on the owner's computer while the application is hosted elsewhere. Mypay can still call the application, so use the webhook alone and skip `POST /api/payment-requests`, `MYPAY_URL` and `MYPAY_API_TOKEN`:

1. Create the `description` yourself: `PAY` followed by 10 random characters from `A-Z0-9`, unique per order.
2. Show `https://img.vietqr.io/image/{BANK_BIN}-{ACCOUNT_NUMBER}-compact2.png?amount={amount}&addInfo={description}` as the QR image. Ask the user for the BIN and account number; both are on the Mypay dashboard.
3. Handle the webhook as below. Expire old orders in your own database.
4. Tell the user to keep **Scan all the time** on in the **Settings** of the Mypay dashboard, because Mypay does not know when an order is waiting.

The "I have paid" button is not available this way.

## Webhook

The user adds a webhook on the dashboard. Mypay sends every incoming transaction that matches its conditions:

```json
{
  "token": "{MYPAY_WEBHOOK_TOKEN}",
  "payment": {
    "transaction_id": "vcbbank-5213 - 12345",
    "content": "CK PAY7K2M9XQAB thanks",
    "amount": 50000,
    "date": "2026-12-25T08:03:00.000Z",
    "gate": "VCBBANK",
    "account_receiver": "0123456789"
  }
}
```

The token is in the body, not in a header. Until it gets a 2xx status, Mypay tries again for about a day (9 times, with pauses that grow from 1 minute to 12 hours). It does not follow redirects, so register the final address, with `https://` outside your own network.

Required:

1. Compare `token` with `MYPAY_WEBHOOK_TOKEN` in constant time and answer 401 if it is wrong.
2. Find a pending order with exactly the same `amount` whose `description` is contained in `content`. Before comparing, convert `content` to upper case and remove everything except `A-Z0-9`.
3. Store `transaction_id` with a `UNIQUE` constraint. Mark the order as paid with a single `UPDATE ... WHERE status = 'pending'`, and deliver only if that statement really changed a row.
4. Answer 200 even if no order matches or the transaction was already handled.
5. Never mark an order as paid because the browser says so.

When Mypay runs in Docker and the application runs on the same machine, the webhook URL is `http://host.docker.internal:<port>/...`, not `localhost`.

## "I have paid" button (optional)

```http
POST {MYPAY_URL}/api/public/check
Authorization: Bearer {MYPAY_WEBHOOK_TOKEN}
Content-Type: application/json

{"content": "PAY7K2M9XQAB", "amount": 50000}
```

Returns `{"paid": true, "payment": {...}}` or `{"paid": false, "payment": null}`. Pass `payment` to the same function that handles the webhook, so nothing is delivered twice.

## Test without a bank

1. Turn on **Simulator** in **Settings** on the Mypay dashboard.
2. Create an order with the gateway `test_bank`.
3. On the **Transactions** page of the Mypay dashboard, create a fake transaction with the order's `description` and exact amount.
4. The order must become paid. Send the same webhook again; the order must not be handled twice.

Before selling for real, turn the simulator off and change `MYPAY_GATEWAY`.

## Node.js without a Mypay server

Use the `createMypay()` library, see `docs/embedding-nodejs.md`. It needs a process that keeps running, so do not use it on serverless hosts (Vercel, Lambda).
