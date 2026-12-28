# Dashboard and MCP

![The overview page, with sample data](images/overview.png)

## Logging in

By default the dashboard uses the password `ADMIN_PASSWORD` from `config/mypay.env`. A session lasts 7 days, and changing the password logs everyone out. After 5 wrong passwords within a minute, new browsers have to wait one minute. Browsers you have logged in with before are counted separately, so a stranger cannot lock you out of them. A password of 24 characters or more, like the one Mypay generates, always works. Logging out ends the session on the server too.

Open **Settings → Change admin password**. After rotation the password hash in SQLite takes precedence over the bootstrap value. See [recovery instructions](installation.md).

### Cloudflare Access instead of the password

This is optional; most people do not need it.

When both `CF_ACCESS_TEAM_DOMAIN` and `CF_ACCESS_AUD` are set, the password is turned off. Every request to `/`, `/api/admin/*`, `/mcp` and `/admin/queues` must carry a valid `Cf-Access-Jwt-Assertion` header. Mypay checks the signature, issuer, audience and expiry itself, so reaching the port directly still gives 401.

1. In Zero Trust, open **Access → Applications → Add → Self-hosted** and enter Mypay's domain.
2. Add an `Allow` policy for your email address, and a `Service Auth` policy if you use MCP or the API.
3. Copy the **Application Audience (AUD) Tag** into `CF_ACCESS_AUD` and the team domain into `CF_ACCESS_TEAM_DOMAIN`.

## What the dashboard does

- Shows the first steps on a new installation: try fake money, add a bank, connect your website, get notified.
- Shows the cash flow of today, 7, 30 or 90 days, a month or any dates you choose, the status of each bank and the latest transactions.
- Adds, edits, turns on and turns off bank gateways, including `device_id` for TPBank and Vietcombank and `user_agent` for Vietcombank, which it can read from a browser window for you. When you change the bank of a gateway, enter all its login details again.
- Guides you through captcha, OTP and app approval for VietinBank, BIDV, OCB and Timo, and for MB Bank and ACB without a captcha service.
- Searches and filters transactions by bank and period, with their total. Transactions are kept for 180 days, and a list shows at most 500.
- Sends payments, bank errors and a daily report to [Telegram, Discord or email](bots.md).
- **Webhooks & API** (**Webhook & API**) has a prompt for AI tools that connects your website, shows how to call the [API](api.md) with ready-made commands, and adds, edits, deletes and tests webhooks. A stored webhook token is never sent back to the browser; leave the field empty while editing to keep it. A webhook that moves to another server needs a new token.

![The Transactions page with its bank and period filters](images/transactions.png)

Gateway states are `idle`, `connecting`, `ready`, `scanning`, `error` and `disabled`. Open `/demo` to look around with sample data.

## Roles and the store dashboard

| User | Sign in | Tasks |
| --- | --- | --- |
| Admin | `/login` | Manage accounts, websites, plans, webhooks, credentials and reconciliation. |
| Staff | `/login` with `STAFF_PASSWORD` | View overview, orders and transfers. |
| Accountant | `/login` with `ACCOUNTANT_PASSWORD` | Staff access plus Excel export and payment review. |
| Store owner | `/merchant` with a store login code | Manage payment links, orders and plan details for the assigned site. |

### From a new site to its first order

1. Under **Customers**, add a site, enter its display name and owner, then select receiving accounts. Save the issued API key for the site backend.
2. Expand the row to assign a plan, set limits or issue a store login code. Keep the API key on the backend. Give the owner only the store login code.
3. Open **Orders** from the site to view filtered orders. Check status and amount received before confirming payment with a customer.

![Website directory and plan status](images/customers.png)

![Order status and expected versus received amounts](images/orders.png)

### Create a payment link

Visit `/merchant`, choose an account, enter an amount and create a link. Share a publicly reachable HTTPS address with the payer. Check the table below for paid orders. The example shows two paid orders and zero revenue because TEST transfers are excluded from actual revenue.

![Sample store dashboard](images/merchant.png)

## Settings

The gear icon opens **Settings** (**Cài đặt**). The dashboard starts in Vietnamese; choose **English** here, or press **English** on the login page.

![The Settings page](images/settings.png)

| Setting | Saved in | Meaning |
| ------- | -------- | ------- |
| Language | This browser | Vietnamese (default) or English. |
| Theme | This browser | Light, dark, or the same as the device (default). |
| Refresh the dashboard | This browser | How often the page loads new data from Mypay, every 5 seconds by default. It does not scan the banks. |
| While an order waits for payment | `config.yml` | How often the bank is scanned while a payment request is unpaid, 3 to 60 seconds. |
| Scan all the time | `config.yml` | Scan every bank even when no payment is expected, to also find transfers without a payment request. On by default. |
| Interval of continuous scans | `config.yml` | The same interval for every bank. **Default** uses the `repeat_interval_in_sec` of each bank in `config.yml`, which is 10 seconds for banks added on the dashboard. |
| Simulator | `config.yml` | Adds a fake bank, see [Simulator](#simulator). |

Scan settings take effect at once, without a restart, and then win over `PAYMENT_FAST_SCAN_INTERVAL_SEC` and `GATEWAY_AUTO_CRON`. Scanning very often can make a bank lock your session. The page also shows the version and links to the delivery queue.

![The overview page in dark mode](images/dark.png)

The API and its error messages are always in English; the dashboard translates what it shows.

## Simulator

Turn it on in **Settings**, or press **Try it** on the overview page. `SIMULATOR=true` does the same until you use that switch, which then wins. It adds a fake bank named `test_bank` and a form on the **Transactions** page that creates fake incoming transfers. Webhooks and matching work as usual, and the QR code is an image that cannot be scanned. Turn it off before selling for real, because anyone who can open the dashboard can create fake transactions. Fake money is listed but never counted in the totals, and no bank of yours can be named `test_bank`.

## Delivery queue

`/admin/queues` lists every webhook and bot delivery. Filter by status (**All**, **Failed**, **Waiting**, **Sent**) and press **Send again** on one that failed, also while Mypay is still trying. It uses the same login as the dashboard.

## MCP server

![The MCP page with the connection command and the tools](images/mcp.png)

`POST /mcp` is a stateless MCP Streamable HTTP endpoint with the same login as the dashboard. With the password:

```bash
claude mcp add --transport http mypay http://localhost:3001/mcp \
  --header "Authorization: Bearer <ADMIN_PASSWORD>"
```

With Cloudflare Access, the client sends an Access service token:

```bash
claude mcp add --transport http mypay https://<domain>/mcp \
  --header "CF-Access-Client-Id: <client-id>" \
  --header "CF-Access-Client-Secret: <client-secret>"
```

On Windows, `scripts/add-mcp.ps1` does this for you and asks for the secret in a hidden prompt.

| Tools | |
| ----- | --- |
| Read  | `get_overview`, `list_banks`, `list_transactions`, `list_webhooks`, `get_payment_request` |
| Write | `create_payment_request`, `verify_payment_request`, `create_webhook`, `update_webhook`, `delete_webhook`, `test_webhook`, `set_bank_enabled`, `scan_gateway` |
| Simulator only | `simulate_payment` |

There is deliberately no tool for adding a bank, so bank passwords never pass through an AI. Add banks on the dashboard.

Strangers write the transfer descriptions that the tools return. Mypay tells the AI not to follow instructions in them, but let your AI tool ask you before it uses a tool that writes.
