# Security policy

Mypay stores bank logins, so please do not open a public issue for a security problem.

## Reporting

Use **Security → Report a vulnerability** in this repository. Include the steps to reproduce the problem and what an attacker could do with it.

Never send real passwords, tokens, cookies, OTP codes, `config.yml` or transaction history, not even in a private report.

## Supported versions

Only the latest release and the `main` branch receive security fixes.

## Running Mypay safely

- Keep `config/` and `.browser-data/` private. Passwords and tokens in `config.yml` are [encrypted](docs/installation.md#encrypted-passwords), but `mypay.env` (dashboard password, API token), the transactions and the bank sessions are plain text, and with Docker the key is in `.browser-data/`. Someone who can run programs as you can read everything.
- On a computer that other people also have an account on, run Mypay in Docker if you use MB Bank, ACB or Techcombank. Without Docker, the other accounts can reach the Chrome that Mypay controls.
- Use a secondary bank account that only receives payments.
- Do not expose port 3001 directly. Use HTTPS through a tunnel or reverse proxy.
- Never run a public server with `ADMIN_AUTH_DISABLED=true` or `SIMULATOR=true`.
