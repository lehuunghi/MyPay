# Next.js sample shop

Creates an order, shows the QR code, receives the webhook and marks the order as paid exactly once. Needs Node.js 22.13 or later. Orders are stored in SQLite; on Vercel, switch to an external database such as Postgres.

1. Turn on **Simulator** in **Settings** on the Mypay dashboard.
2. On the dashboard, add a webhook with the URL `http://localhost:4000/api/mypay` and copy its token. If Mypay runs in Docker, use `http://host.docker.internal:4000/api/mypay` instead.
3. Start the shop:

   ```bash
   cp .env.example .env   # then fill in the tokens
   npm install
   npm run dev
   ```

4. Open <http://localhost:4000> and press the buy button.
5. On the **Transactions** page of the dashboard, create a fake transaction with the same description and 50,000 VND. The order page switches to "Paid" by itself.

On Linux, if the webhook does not arrive, check whether a firewall stops Docker from reaching port 4000.

## Before accepting real payments

Set `MYPAY_GATEWAY` to the real bank, disable the simulator, and set `NODE_ENV=production`. Use separate webhook tokens for testing and production. The shop checks the bank, account, amount, code and deadline. Review ambiguous transfers and late notifications manually. Pending orders created before the deadline columns were added expire on lookup.

Set `MYPAY_SIGNING_KEY` to the independent key configured for this webhook in the server’s `WEBHOOK_SIGNING_KEYS` map. With this option enabled the shop validates the exact request body and a five-minute timestamp window before processing the transaction. Keep the token and transaction ID checks enabled.
