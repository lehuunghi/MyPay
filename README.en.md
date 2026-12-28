<div align="center">

[Tiếng Việt](README.md) | **English**

<img src="public/logo.svg" width="88" height="88" alt="">

# MyPay

**[Installation, admin passwords and usage](docs/installation.md)**

**Accept Vietnamese bank transfers on your website, with no payment intermediary.**

[![CI](https://github.com/lehuunghi/MyPay/actions/workflows/ci.yml/badge.svg)](https://github.com/lehuunghi/MyPay/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-2563c4)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built_with-Rust-2563c4?logo=rust)](https://www.rust-lang.org)
[![Docker: amd64 and arm64](https://img.shields.io/badge/docker-amd64_%7C_arm64-2563c4?logo=docker&logoColor=white)](docs/installation.md)

[Screenshots](#screenshots) · [Install](#install) · [Roles](docs/dashboard.md#roles-and-the-store-dashboard) · [Connect your website](#connect-your-website) · [Banks](#supported-banks) · [Documentation](#documentation) · [Contributing](CONTRIBUTING.md)

</div>

Mypay is a self-hosted tool that confirms [VietQR](https://vietqr.net) transfers to your own bank account. It shows your customer a QR code, reads your own bank history to find the transfer, and tells your website through a webhook. The money goes straight to your bank account; Mypay never holds or moves it.

![Mypay dashboard in English, with sample data](docs/images/overview.png)

> [!WARNING]
> **Read this before you use it**
>
> - Mypay does not use an official bank API. A bank can change its website and break Mypay, or lock your login.
> - Using it may break your bank's terms of service. Vietcombank, for example, does not let customers enter their login details in unofficial apps. Read your bank's terms first.
> - Use it only with your own accounts. Do not run it as a service for other people: that may need a payment license. See the [disclaimer](#disclaimer).
> - Bank passwords are stored on your machine, [encrypted](docs/installation.md#encrypted-passwords) in `config/config.yml`. That protects a leaked copy of the file, not a machine that someone else controls: Mypay must be able to read the passwords, and so can they.
> - Use a secondary account that holds little money and only receives payments.

## What’s new in MyPay 1.1.0?

| Task | Where to start |
| --- | --- |
| Manage multiple websites | Under **Customers**, assign receiving accounts, issue separate API keys and set limits. Editing a pricing template leaves assigned plans unchanged. |
| Reconcile orders | Find an order by code and compare expected and received amounts. Review differences under **Transactions**. Record the reason for any manual approval because approving an underpayment confirms the entire order. |
| Give a store access | Issue a separate code for the [store dashboard](http://127.0.0.1:3001/merchant). Owners can view daily, monthly or annual revenue, create payment links and follow renewals. |
| Manage credentials | Go to **Settings → Change admin password**. Rotation invalidates existing dashboard sessions. Configure two-factor login and separate staff and accountant passwords as needed. |
| Monitor the server | Check pending orders, queued deliveries and snapshots under **Overview → System health**. See [backup and recovery](docs/operations.md). |

**Try it after installation** — open the [local demo](http://127.0.0.1:3001/demo) to explore browser-only data. For a simulated 50,000 VND order, [sign in](http://127.0.0.1:3001/login) and follow the [installation guide](docs/installation.md). The server simulator can still deliver webhooks to live endpoints.

## Features

- **Ten Vietnamese banks**, each with its own [status](#supported-banks).
- **One small program.** Written in Rust with a built-in SQLite database. No Redis, no message queue, no extra services.
- **Webhooks with retries.** Deliveries are stored, tried again for about a day if they fail, and can be sent again from the dashboard.
- **Dashboard** for banks, transactions and webhooks, protected by a password created during installation (Cloudflare Access is optional). In Vietnamese by default, with English and dark mode in **Settings**.
- **Simulator** with a fake bank, so you can build and test everything before connecting a real one.
- **Telegram, Discord and email** notifications for payments and bank errors, with a daily report, set up on the dashboard.
- **MCP server**, so Claude and other AI tools can read transactions and create payment requests.
- **Embeddable** in a Node.js app, without running a server.

## Screenshots

Captured in MyPay 1.1.0 with sample data. Select any image to view it at full size.

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/customers.png"><img src="docs/images/customers.png" alt="Customers"></a>
      <p><b>Customers</b><br>Check the active plan, monthly order usage and expiration for each site. Expand a row to edit limits or see that site’s orders.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/orders.png"><img src="docs/images/orders.png" alt="Orders"></a>
      <p><b>Orders</b><br>Filter by site, status and date. Compare expected and received amounts before exporting to Excel.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/merchant.png"><img src="docs/images/merchant.png" alt="Store dashboard"></a>
      <p><b>Store dashboard</b><br>Store owners create payment links and track their own orders and revenue. Simulated transfers are excluded from revenue.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/transactions.png"><img src="docs/images/transactions.png" alt="Transactions"></a>
      <p><b>Transactions</b><br>Search by reference, description or account. Open the review panel to investigate unmatched amounts.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/banks.png"><img src="docs/images/banks.png" alt="Banks"></a>
      <p><b>Banks</b><br>Check each receiving account and resolve sign-in requests.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/webhooks.png"><img src="docs/images/webhooks.png" alt="Webhooks &amp; API"></a>
      <p><b>Webhooks &amp; API</b><br>Choose which transfers to deliver, configure the destination and send a test.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/images/settings.png"><img src="docs/images/settings.png" alt="Admin settings"></a>
      <p><b>Admin settings</b><br>Rotate the password, choose a language, set scan intervals and control the simulator.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/images/notifications.png"><img src="docs/images/notifications.png" alt="Notifications"></a>
      <p><b>Notifications</b><br>Configure Telegram, Discord or email alerts for incoming transfers, connection errors and daily summaries.</p>
    </td>
  </tr>
</table>

[Sign in](docs/images/login.png) · [Mobile view](docs/images/mobile.png) · [Dark mode](docs/images/dark.png) · [MCP setup](docs/images/mcp.png)

## How it works

```mermaid
sequenceDiagram
    participant C as Customer
    participant W as Your website
    participant M as Mypay
    participant B as Your bank
    C->>W: Places an order
    W->>M: Create a payment request
    M-->>W: QR code and transfer code
    W-->>C: Shows the QR code
    C->>B: Transfers the money
    loop While the request is unpaid
        M->>B: Reads the transaction history
    end
    M->>W: Webhook with the matching transfer
    W-->>C: Order paid
```

## Install

Install Docker and Git, then run these commands in PowerShell or a terminal.

```sh
git clone https://github.com/lehuunghi/MyPay.git
cd MyPay
docker compose up -d --build
docker compose exec app grep '^ADMIN_PASSWORD=' config/mypay.env
```

Open [login](http://127.0.0.1:3001/login), enter the value after the equals sign and select **Settings → Change admin password**. The [demo](http://127.0.0.1:3001/demo) uses sample data.

**[Installation, admin passwords and usage](docs/installation.md)**

## Connect your website

Create a payment request from your backend and show the returned `qrUrl` and `description` to the customer:

```bash
curl -X POST http://localhost:3001/api/payment-requests \
  -H "Authorization: Bearer $GATEWAY_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"amount":50000,"gatewayName":"test_bank"}'
```

When the money arrives, Mypay calls your webhook.

| You are                       | Start with                                                                                                                      |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Building your site with AI    | [Ready-made prompts for Claude, Cursor and others](docs/ai-integration.md)                                                      |
| A developer                   | [API and webhooks](docs/api.md), sample shops for [Express](examples/express), [Next.js](examples/nextjs), [PHP](examples/php) |
| Not planning to run a server  | [Embedding in a Node.js app](docs/embedding-nodejs.md)                                                                          |

## Supported banks

These connectors are included in the source. The 1.1.0 screenshots and examples use sample data. Before going live, test sign-in and a small transfer to your own account and compare the bank record with the webhook.

| Bank                  | Needs                                                  |
| --------------------- | ------------------------------------------------------ |
| Vietcombank           | Device ID, which the dashboard can get for you         |
| TPBank                | Device ID, which the dashboard can get for you         |
| ACB                   | You type the captcha, or your own captcha service      |
| MB Bank               | You type the captcha, or your own captcha service      |
| Techcombank           | Approval in the app, again every 30 minutes            |
| VPBank                | Balance-change share code, no bank password            |
| VietinBank, BIDV, OCB | Press **Connect**, then enter a captcha or OTP         |
| Timo                  | OTP the first time; blocks some foreign server IPs     |

Did a bank work for you, or fail? Please send a [bank report](https://github.com/lehuunghi/MyPay/issues/new?template=bank_report.yml) so this table stays accurate. Details for each bank are in [Banks](docs/banks.md).

## Documentation

Guides in this repository

| Guide                                            | About                                                |
| ------------------------------------------------ | ---------------------------------------------------- |
| [Installation](docs/installation.md)             | Install, build from source, everyday commands        |
| [Upgrading](docs/upgrading.md)                   | Move to a new version, including 0.1 to 0.2          |
| [Configuration](docs/configuration.md)           | Environment variables                                |
| [Banks](docs/banks.md)                           | Settings for each bank and proxies                   |
| [API and webhooks](docs/api.md)                  | Payment requests, webhooks, "I have paid" button     |
| [Dashboard and MCP](docs/dashboard.md)           | Login, Cloudflare Access, simulator, delivery queue  |
| [Notifications](docs/bots.md)                    | Telegram, Discord, Gmail or your own mail server     |
| [Embedding in Node.js](docs/embedding-nodejs.md) | `createMypay()`                                      |
| [AI integration](docs/ai-integration.md)         | Prompts for AI coding tools                          |
| [Troubleshooting](docs/troubleshooting.md)       | Common problems                                      |

## Contributing

Bug reports, bank reports and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md). Please report security problems [privately](SECURITY.md).

## Disclaimer

Mypay is an independent project. It is not affiliated with, approved by or supported by any bank, and bank names are only used to say which banks it can read.

- **Your own accounts only.** Mypay is made for one owner who reads their own transaction history with their own login. Do not use it to access someone else's account or to collect other people's bank logins.
- **Not a payment service.** Mypay is software you run yourself. It does not hold, collect or transfer money. In Vietnam, providing payment intermediary services to others requires a license from the State Bank of Vietnam.
- **Your responsibility.** Automated access may break your bank's terms of service. The bank may suspend your access, and may not cover losses if your login details leak. You are responsible for your accounts and for following the law and your bank's terms.

This is not legal advice. If you plan to use Mypay in a business and are unsure, ask a lawyer. The software comes without warranty, as described in the [license](LICENSE).

## License

[Apache License 2.0](LICENSE)
