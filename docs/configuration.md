# Configuration

On its first run, Mypay creates `config/mypay.env` with the dashboard password, the API token and the simulator switch. Most people only edit this file and run `docker compose restart app` (Docker) or `./mypay install` (app).

Order of precedence: existing environment variables, then `.env`, then `config/mypay.env`. Put other variables in a `.env` file in the `mypay` folder, then run `docker compose up -d` (Docker) or `./mypay install` (app).

Banks, webhooks, bots and proxies are configured in `config/config.yml` or on the dashboard. See [Banks](banks.md), [API and webhooks](api.md#webhooks) and [Notifications](bots.md).

| Variable                         | Default             | Meaning |
| -------------------------------- | ------------------- | ------- |
| `PORT`                           | `3001`              | HTTP port of Mypay. |
| `MYPAY_HOST`                     | `127.0.0.1`         | IPv4 address to listen on. `0.0.0.0` lets other machines connect without encryption, so keep the default unless a proxy on another machine needs it. The Docker image sets `0.0.0.0` and `docker-compose.yml` limits it to this machine. |
| `GATEWAY_API_TOKEN`              | Generated           | Token of at least 32 characters for `/payments`, `/api/payment-requests` and `/gateways/*`. |
| `ADMIN_PASSWORD`                 | Generated           | Dashboard password, at least 12 characters. Ignored when Cloudflare Access is configured. After rotation, the SQLite hash takes precedence. See [recovery](installation.md). |
| `SIMULATOR`                      | `false`             | `true` adds the fake bank `test_bank`. Never turn it on when selling for real. The switch in **Settings** on the dashboard wins over it. |
| `KEEP_AWAKE`                     | `true`              | Windows and macOS after `mypay install`: keep the computer from going to sleep by itself. |
| `GATEWAY_PRELOGIN`               | `true`              | Log in to the banks when Mypay starts. |
| `GATEWAY_AUTO_CRON`              | `true`              | Poll the transaction history all the time, not only when a payment is expected. **Settings** on the dashboard wins over it. |
| `PAYMENT_FAST_SCAN_INTERVAL_SEC` | `5`                 | While a payment request is unpaid and has not expired (15 minutes), scan its gateway every N seconds, from 3 to 60. `0` turns this off. **Settings** on the dashboard wins over it. |
| `PAYMENT_CHECK_TIMEOUT_SEC`      | `30`                | Total time allowed for one verification. |
| `PAYMENT_CHECK_INTERVAL_SEC`     | `15`                | Time given to each check, including the pause before the next one. |
| `PAYMENT_CHECK_MAX_ATTEMPTS`     | `2`                 | Maximum number of history reads in one verification. |
| `CAPTCHA_API_BASE_URL`           | Not set             | Base URL of the captcha service for MB Bank and ACB (`POST {url}/resolver`). Without it, you type the captcha on the dashboard. With Docker, set `CAPTCHA_API_BASE_URL_DOCKER` in `.env` instead; for a service on the same machine use `http://host.docker.internal:<port>`. Vietcombank captchas are read locally. |
| `CHROME_PATH`                    | Detected            | Path to Chrome, Chromium or Edge for MB Bank, ACB and Techcombank. |
| `CHROME_SANDBOX`                 | `true`              | `false` starts Chromium on Linux without its sandbox. The Docker image sets this by itself where the sandbox is not possible. |
| `TECHCOMBANK_HEADLESS`           | `false`             | `true` hides the Techcombank browser (Docker sets `true`). `false` opens a browser window and only works outside Docker. |
| `TECHCOMBANK_LOGIN_TIMEOUT_MS`   | `300000`            | How long to wait for you to approve the Techcombank login, in milliseconds. The bank itself ends the request after about 2 minutes. |
| `ACB_MANUAL_LOGIN`               | `false`             | Open the ACB browser for manual verification. Needs a display and only works outside Docker. |
| `SERVICE_DOMAIN`                 | Not set             | HTTPS domain that Telegram calls. Without it, bots use polling. |
| `PAYMENT_CONFIG_PATH`            | `config/config.yml` | Path of the YAML settings file. `mypay.db` and `mypay.env` are stored in the same folder. |
| `MYPAY_KEY_FILE`                 | Depends on the system | File with the key for the [encrypted passwords](installation.md#encrypted-passwords). Mypay creates it if it is missing. |
| `CF_ACCESS_TEAM_DOMAIN`          | Empty               | Cloudflare Access team domain, for example `your-team.cloudflareaccess.com`. |
| `CF_ACCESS_AUD`                  | Empty               | Application Audience (AUD) tag of the Access application. |
| `ADMIN_AUTH_DISABLED`            | `false`             | `true` removes the dashboard login. For local use only, never on a public server. The dashboard then only opens at `localhost`, an IP address, a name of your home network such as `my-pc.local`, or `SERVICE_DOMAIN`. |

Since 0.2, transactions and the delivery queue are stored in `config/mypay.db` (SQLite). Mypay ignores `REDIS_HOST`, `REDIS_PORT`, `REDIS_PASSWORD`, `DISABLE_SYNC_REDIS` and `VCB_SIDECAR_URL` if they are still in an old `.env`.

## Roles and backups from 0.5.0

For password login, optionally set `STAFF_PASSWORD` and `ACCOUNTANT_PASSWORD`. Use distinct passwords of at least 12 characters. All roles use the same login page. Each role shares one account, so history records the role rather than an individual. These options are incompatible with Cloudflare Access or disabled authentication.

| Permission | Staff | Accountant | Admin |
|---|---|---|---|
| View overview, transactions and orders | Yes | Yes | Yes |
| Decide reviews and export Excel | No | Yes | Yes |
| Manage banks, bots, webhooks, queue, settings and MCP | No | No | Yes |

Set `MYPAY_BACKUP_DIR` to a private writable directory on persistent storage. At startup and hourly the server checks for a SQLite snapshot named `mypay-YYYY-MM-DD.db` and creates one per Vietnam calendar day. The server checks SQLite integrity before publishing the copy. No snapshots are pruned automatically. Restrict access, monitor disk space and keep an off-host copy. Configuration, encryption keys and browser profiles require separate backups. To restore, stop the server, preserve the current file and replace `config/mypay.db` with a verified snapshot. Reconcile the queue and any later transfers before delivering orders.

## Administrator 2FA and notifications (0.9 preview)

- To enable TOTP for administrator password login, generate an independent random secret locally, with at least 20 random bytes encoded as Base32. Save the same secret as a time-based entry in your authenticator app (SHA-1, six digits, 30 seconds) and as `ADMIN_TOTP_SECRET` in the private server environment. Protect the file, synchronize the clocks and restart. Verify login while you still have console access. Changing this setting invalidates signed dashboard cookies. For recovery, replace the secret from the server console and restart.
- The administrator password now requires a fresh code both at login and for every password Bearer request, including MCP. The login page sends `X-Mypay-OTP`. Clients that cannot supply fresh codes will lose access. Five failed code checks trigger a one-minute delay. Staff, accounting and machine API keys keep their own authentication. Leave the variable unset for Cloudflare Access or disabled authentication.
- Existing Telegram bots with alerts enabled receive gateway outage and recovery messages. Background scans normally report after six consecutive errors. Enable `PLAN_REMINDERS=true` to also send store names and expiry dates to **all enabled Telegram bots with alerts**. Review the recipients first. The server checks every 15 minutes from 08:00 Vietnam time and schedules at most one reminder per website and expiry date on each of days 7, 3, 1 and 0 before expiry. The schedule is stored in SQLite. Offline days are skipped. Delivery is best effort.
