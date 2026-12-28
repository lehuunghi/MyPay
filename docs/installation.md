# Installation

## Installing and using this GitHub version

### 1. Set up your computer

Install Git and Docker Desktop with Linux containers on Windows or macOS, or Docker Engine with Compose v2 on Linux. Start Docker. In PowerShell or a terminal run the following commands one at a time.

```sh
git --version
docker info
docker compose version
git clone https://github.com/lehuunghi/MyPay.git
cd MyPay
docker compose config --quiet
docker compose up -d --build
docker compose ps
docker compose exec app mypay healthcheck
```

Allow time for the first Rust build. If port 3001 is busy, set `PORT=3002` in the project’s `.env`, run the build command again and use port 3002 in the browser. Inspect failures with `docker compose logs --tail 80 app`. Keep personal details out of public logs.

### 2. Sign in

```sh
docker compose exec app grep '^ADMIN_PASSWORD=' config/mypay.env
```

Open [login](http://127.0.0.1:3001/login) and enter the value after the equals sign. There is no separate username. If you supplied `ADMIN_PASSWORD` in the deployment environment, use that initial value instead. Keep it and all API keys private. The [browser demo](http://127.0.0.1:3001/demo) uses sample data and has no password controls.

### 3. Passwords and roles

Under **Settings → Change admin password**, enter the current password and the new password twice. Use at least 12 characters without surrounding spaces. Choose a password distinct from the current one, the API token and both other role passwords. With two-factor login, wait for a fresh six-digit code and enter it. Select **Change password and sign out**. Sign in again and update MCP clients that use this credential. Website API keys stay unchanged.

Only password-authenticated admins can do this. Old dashboard sessions become invalid. A salted hash in `config/mypay.db` takes precedence over the initial value across restarts. Keep `ADMIN_PASSWORD` configured to enable password login. Protect `config/mypay.env` because it retains the bootstrap secret. Restoring a snapshot restores the password state of that snapshot.

Set separate `STAFF_PASSWORD` and `ACCOUNTANT_PASSWORD` values in `.env`, then run `docker compose up -d --force-recreate`. Staff have limited read access. Accountants can also export orders and review payments. See [configuration](configuration.md).

**Lost access** — the server operator can set a fresh `ADMIN_PASSWORD` in `.env`, back up the data, and run these commands during downtime.

```sh
docker compose stop app
docker compose run --rm --no-deps app mypay reset-admin-password --confirm
docker compose up -d --force-recreate
```

This removes the override, invalidates dashboard sessions and restores the configured password. It preserves two-factor authentication. For VPS deployments use your VPS Compose and environment files for all three commands. Keep your database.

### 4. Test an order

Use an isolated setup. Enable **Settings → Simulator**. Disable live webhooks and notification targets because simulated transfers can trigger them. The following PowerShell example reads the auto-generated API token locally.

```powershell
$token = (docker compose exec -T app grep '^GATEWAY_API_TOKEN=' config/mypay.env) -replace '^GATEWAY_API_TOKEN=', ''
$headers = @{ Authorization = "Bearer $token" }
$api = 'http://127.0.0.1:3001/api/payment-requests'
$order = Invoke-RestMethod -Method Post -Uri $api -Headers $headers -ContentType 'application/json' -Body '{"amount":50000,"gatewayName":"test_bank"}'
$order | Select-Object id, description, amount
```

In **Transactions**, simulate a transfer of 50,000 VND with the exact returned description. Check **Orders**, then verify in the same shell.

```powershell
Invoke-RestMethod -Method Post -Uri "$api/$($order.id)/verify" -Headers $headers -ContentType 'application/json' -Body 'null'
Remove-Variable token, headers
```

Expect `status` to be `success`. If pending, check the amount, description, expiration time and receiving account. Use [the API](api.md) from a backend that keeps the token out of browser code.

### 5. Operate the service

Disable simulation before live use. Add your own account under **Banks**, follow the [bank guide](banks.md) and check readiness on **Overview**. In **Customers**, create a website, pick accounts, set plan limits and store the issued key on that website’s backend. Track orders and filter transactions by reference or account. Configure delivery under **Webhooks & API** and review the delivery queue from **Overview → System health**. Verify status and amount server-side and handle each payment only once.

Use `docker compose stop` and `docker compose start` for routine stops and starts. Before upgrades, stop the app and back up `config/`, `.browser-data/` and environment files, keeping the decryption key separate. Run `git pull --ff-only`, `docker compose up -d --build` and `docker compose ps`. See [VPS operations](operations.md) for deployment and recovery. To reach a remote dashboard over SSH, run `ssh -L 3002:127.0.0.1:3001 user@your-server` on your computer and visit <http://127.0.0.1:3002> while connected.

## From source

### With Docker

1. Get the source code (**Code → Download ZIP** on GitHub, or `git clone`) and open a terminal in that folder.
2. Run:

   ```bash
   docker compose up -d --build
   ```

   The first build can take several minutes.

3. Read the dashboard password from the `ADMIN_PASSWORD` line:

   ```bash
   docker compose exec app cat config/mypay.env
   ```

4. Open <http://localhost:3001> and log in.

### Building it yourself

To run Mypay without Docker you need:

- Rust stable
- CMake, a C/C++ compiler and `clang` (`libclang`)
- On Windows, also [NASM](https://www.nasm.us/)
- Chrome, Chromium or Edge, if you use MB Bank, ACB or Techcombank

```bash
cp .env.example .env
cargo run --release
```

Open <http://localhost:3001> and log in. The dashboard password is in `config/mypay.env`. For every setting, see [config.example.yml](../config/config.example.yml).

To keep it running without a terminal, stop it and run `cargo run --release -- install`.

## Data and everyday commands

Your data is in the `mypay` folder: `config/` (`config.yml`, `mypay.env`, `mypay.db`) and `.browser-data/`. Keep both private: they hold passwords, transaction history and bank sessions. Run the commands below in that folder.

If other people also have an account on this computer, use Docker for MB Bank, ACB and Techcombank. Without Docker, their programs can reach the Chrome that Mypay controls while it is open.

### Encrypted passwords

Mypay encrypts the bank logins, tokens and proxy passwords in `config.yml` when it starts and whenever you save on the dashboard. Someone who only gets a copy of that file cannot read them. The key is somewhere else:

| Where Mypay runs | The key |
| ---------------- | ------- |
| App on Windows   | `config/config.key`, which only your Windows account on this computer can open |
| App on macOS     | In your keychain, under the name Mypay |
| App on Linux     | `~/.config/mypay/config.key` |
| Docker           | `.browser-data/config.key` |

- **Docker:** a backup that holds both `config/` and `.browser-data/` also holds the key. Keep the two apart, or set `MYPAY_KEY_FILE` to a file in another folder that you mount into the container. That folder must stay when the container is replaced.
- **Lost key:** Mypay does not start and says which value it cannot read. Put the key back, or write the passwords and tokens in `config.yml` again.
- **Another computer, an earlier version, or a change between app and Docker:** first write the passwords as plain text again. Stop the app with `./mypay uninstall`, then run `./mypay decrypt-config`. With Docker, run `docker compose down`, then `docker compose run --rm app mypay decrypt-config`. The next start encrypts them again. Version 0.2.3 and earlier do not start with an encrypted file.

### App

| Task                                       | Command               |
| ------------------------------------------ | --------------------- |
| Apply changes made in `config/` or `.env`  | `./mypay install`     |
| Turn it off, and no longer start by itself | `./mypay uninstall`   |
| Turn it on again                           | `./mypay install`     |

The log is in `mypay.log`. `uninstall` keeps your data; delete the folder and the Mypay icon to remove everything. Mypay registers itself with systemd (Linux), launchd (macOS) or the Task Scheduler (Windows), without administrator rights. On Linux, run it without `sudo` in a folder of your own account. If it says that it stops when you log out, run the `sudo loginctl enable-linger` command it shows. Linux without systemd is not supported by `install`. It only reads settings from `.env` and `config/`, not from the variables of your terminal.

### Docker

| Task                                          | Command                                       |
| --------------------------------------------- | --------------------------------------------- |
| Read the log                                  | `docker compose logs -f app`                  |
| Apply changes made in `config/`               | `docker compose restart app`                  |
| Apply changes made in `.env`                  | `docker compose up -d`                        |
| Turn it off, and no longer start by itself    | `docker compose down`                         |

After changing the source code, run `docker compose up -d --build` to use it.

In the container Mypay runs as a normal user, not as root: the owner of the `config` folder, or user 10001 if that is root. On Linux, the files in `config/` then belong to that user, so you may need `sudo` to edit them.

On Windows and macOS the script also makes Docker Desktop start when you log in. To undo that, turn off **Docker Desktop for Mypay** in Task Manager > Startup apps, or on macOS delete `~/Library/LaunchAgents/io.github.namhuynh208.mypay.docker.plist`.

## Try it before connecting a bank

On the dashboard, press **Try it** in the **Get started** box, or turn on **Simulator** in **Settings**. Then create a fake transaction on the **Transactions** page.

Turn the simulator off again before selling for real.

## Let another machine reach Mypay

Most websites do not need this. Mypay calls your website when money arrives, so a website anywhere can use [webhooks only](api.md#when-your-website-cannot-reach-mypay). You need it to call the API from another machine, or to open the dashboard away from home.

Mypay only listens on the machine it runs on (`MYPAY_HOST` changes that). If your website is hosted elsewhere, expose Mypay over HTTPS with Cloudflare Tunnel or a reverse proxy such as Caddy or Nginx. Do not open port 3001 to the internet: the password and tokens would travel over unencrypted HTTP. The proxy must pass on the `Host` header or send `X-Forwarded-Host`; Cloudflare Tunnel and Caddy do so by themselves, Nginx needs `proxy_set_header Host $host;`.

For stronger protection, use [Cloudflare Access instead of the password](dashboard.md#cloudflare-access-instead-of-the-password).
