# Upgrading

Read the [changelog](../CHANGELOG.md) and back up `config/` and `.browser-data/` before you upgrade. Let pending orders finish before upgrading from a pre-0.4.0 server because the old requests only exist in memory. The 0.4.0 server creates order and review tables automatically and resumes unexpired orders on restart.

After 0.2.3, Mypay encrypts the passwords in `config.yml`. To go back to 0.2.3 or earlier, [decrypt them first](installation.md#encrypted-passwords).

The server adds `payment_claims` automatically when opening SQLite. Only claims made after upgrading are recorded. Keep the unique constraint on `transaction_id` in the shop. For sample shops, back up `shop.db` and reconcile pending orders before upgrading. Old orders without a deadline expire on lookup. For Node.js, ensure retries of `onPayment` cannot deliver twice.

## From 0.1 to 0.2

Mypay moved from Redis to SQLite (`config/mypay.db`). `config.yml` and `mypay.env` stay as they are. **If you skip the transaction import**, the first scan reports recent transfers to your webhooks and bots again. Your website must ignore a `transaction_id` it has already handled, so that nothing is delivered twice.

Only the transaction history is imported. Webhooks still waiting in Redis are not, so let them finish first. Mypay does not delete the old Redis volume, so you can still go back to 0.1.

**Installed with one command:** leave the old containers running and run the [install command](installation.md) again. The installer imports the transactions for you, and you can skip the steps below.

**Your own Docker Compose setup:** open a terminal in the install folder and leave the old containers running. Save a copy of the old `docker-compose.yml` as `docker-compose.0.1.yml`, then run `git pull` or download the new `docker-compose.yml`. Get the new version with `docker compose pull app`. **Do not run `up` or `down` yet.**

1. Export the old transactions to `payments.json`, then import them **before starting the server**. Run one command at a time and stop if one fails.

   macOS, Linux:

   ```bash
   docker compose exec -T redis redis-cli --raw get payments > payments.json
   docker compose run --rm -T app mypay import-payments < payments.json
   ```

   Windows PowerShell does not support `<`, and `>` can damage accented text. Use `cmd /c` for both commands:

   ```powershell
   cmd /c "docker compose exec -T redis redis-cli --raw get payments > payments.json"
   cmd /c "docker compose run --rm -T app mypay import-payments < payments.json"
   ```

   If Compose cannot find the `redis` service, replace `docker compose exec` in the export command with `docker compose -f docker-compose.0.1.yml exec` and export again. The import command still uses the new file.

2. When you see `Imported ... transactions`, run:

   ```bash
   docker compose up -d --remove-orphans
   ```

3. Check the transactions on the dashboard. Then delete `payments.json`, because it holds your transfer history: `rm payments.json` (macOS, Linux) or `Remove-Item payments.json` (PowerShell).

**Running 0.1 with pnpm:** before `git pull`, keep Redis running and export the transactions:

```bash
docker compose -f docker-compose.dev.yml exec -T redis redis-cli --raw get payments > payments.json
```

Stop Mypay, run `git pull`, install the [build tools](installation.md#building-it-yourself), then import before the first start:

```bash
cargo run --release -- import-payments < payments.json
cargo run --release
```

On Windows PowerShell, wrap commands that use `<` or `>` in `cmd /c "..."` as shown above.

**Running `docker-compose.vps.yml`:** add `-f docker-compose.vps.yml` to every `docker compose` command above, and use `build app` instead of `pull app`.

The old Redis variables in `.env`, including `DISABLE_SYNC_REDIS`, no longer do anything and can be removed. If you embed Mypay in Node.js, see [how to switch to `await`](embedding-nodejs.md#from-01-to-02).

## Later upgrades

- Installed with one command: run the [install command](installation.md) again.
- Prebuilt image: update `docker-compose.yml`, then run `docker compose pull app` and `docker compose up -d`.
- Built from source: stop Mypay, run `git pull` and `cargo build --release`. Start the new version in the same working folder so it finds your data. If you used `mypay install`, run `cargo run --release -- install` instead.
