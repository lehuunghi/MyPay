# Mypay documentation

Mypay is a self-hosted tool that confirms VietQR transfers to your own bank account. It shows your customer a QR code, reads your bank history to find the transfer, and tells your website through a webhook. The money goes straight to your account.

![The Mypay overview page, with sample data](images/overview.png)

> [!WARNING]
> Mypay does not use an official bank API and may break your bank's terms of service. Use it only with your own accounts, preferably a secondary one that holds little money. Read the [warnings and disclaimer](../README.en.md#disclaimer) first.

## Start here

1. [Install MyPay with Docker](installation.md), sign in and change the admin password.
2. [Turn on the simulator](installation.md#try-it-before-connecting-a-bank) to try the whole flow with fake money.
3. [Connect your website](api.md), or [let an AI do it](ai-integration.md).
4. [Add a real bank](banks.md) and send yourself a small transfer.

## Find it fast

| You want to                                      | See                                            |
| ------------------------------------------------ | ---------------------------------------------- |
| Get a message when money arrives                 | [Notifications](bots.md)                       |
| Change the password, port or scan interval       | [Configuration](configuration.md)              |
| Use the dashboard or let Claude read payments    | [Dashboard and MCP](dashboard.md)              |
| Avoid running a server                           | [Embedding in Node.js](embedding-nodejs.md)    |
| Move to a new version                            | [Upgrading](upgrading.md)                      |
| Fix a problem                                    | [Troubleshooting](troubleshooting.md)          |
