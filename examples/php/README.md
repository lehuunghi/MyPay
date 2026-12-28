# PHP sample shop

Creates an order, shows the QR code, receives the webhook and marks the order as paid exactly once. Needs PHP 8.1 or later with pdo_sqlite.

1. Turn on **Simulator** in **Settings** on the Mypay dashboard.
2. On the dashboard, add a webhook with the URL `http://localhost:4000/api/mypay` and copy its token. If Mypay runs in Docker, use `http://host.docker.internal:4000/api/mypay` instead.
3. Start the shop:

   ```bash
   export MYPAY_URL=http://localhost:3001
   export MYPAY_API_TOKEN=...
   export MYPAY_WEBHOOK_TOKEN=...
   export MYPAY_GATEWAY=test_bank
   php -S 0.0.0.0:4000 index.php
   ```

4. Open <http://localhost:4000> and press the buy button.
5. On the **Transactions** page of the dashboard, create a fake transaction with the same description and 50,000 VND. The order page switches to "Paid" by itself.

On Linux, if the webhook does not arrive, check whether a firewall stops Docker from reaching port 4000.

## Before accepting real payments

Set `MYPAY_GATEWAY` to the real bank, disable the simulator, and set `APP_ENV=production`. Use separate webhook tokens for testing and production. The shop checks the bank, account, amount, code and deadline. Review ambiguous transfers and late notifications manually. Pending orders created before the deadline columns were added expire on lookup.

Set `MYPAY_SIGNING_KEY` to the independent key configured for this webhook in the server’s `WEBHOOK_SIGNING_KEYS` map. With this option enabled the shop validates the exact request body and a five-minute timestamp window before processing the transaction. Keep the token and transaction ID checks enabled.
