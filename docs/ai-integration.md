# Integrate with an AI coding tool (Claude, Cursor, Codex...)

You do not need to know how to code.

If your website runs on another machine than Mypay, use the prompt on the **Webhooks & API** page of the dashboard instead: it only needs a webhook.

Otherwise, follow these steps in order:

1. [Install Mypay](installation.md) and turn on the simulator.
2. Open your website project in your AI tool.
3. Copy Mypay's [AGENTS.md](../AGENTS.md) into the project as `MYPAY.md`.
4. Paste one of the prompts below.

Never paste a bank password, `config.yml` or `mypay.env` into a chat. Tokens belong only in your website's `.env` file.

## Prompt: add payments

```text
Read MYPAY.md, then add VietQR bank transfer payments through Mypay to this project.

- Keep the existing code structure and database.
- When a customer orders: calculate the price on the server, create a payment request, store the order code and show the QR code.
- Receive webhooks at /api/mypay and mark an order as paid exactly once, following the rules in MYPAY.md.
- The waiting page switches to "Paid" by itself.
- Keep tokens in .env, never expose them to the browser and never commit them.

When you are done, show me step by step how to try it with the simulated bank test_bank.
```

## Prompt: check before selling for real

```text
Read MYPAY.md, then review the Mypay payment code in this project. Write tests or run it to prove each point:

1. A webhook with a wrong token is rejected.
2. The same transaction_id sent twice only delivers the order once.
3. A wrong amount does not mark the order as paid.
4. Prices never come from the browser.
5. Tokens do not appear in browser code or in git.
6. The production settings no longer use test_bank.

Fix what is wrong and say clearly what you could not check.
```

## Prompt: find a problem

```text
A customer has paid but the order is still waiting. Read MYPAY.md and trace it: is the right description stored with the order, does the webhook arrive, does the token match, does the comparison ignore spaces and letter case? Tell me the cause before you fix it.
```

## Sample projects

- [Express](../examples/express)
- [Next.js](../examples/nextjs)
- [PHP](../examples/php)
