# Operating Mypay 1.0 on a VPS

Run from the extracted source directory on Linux with Docker and Compose installed. The script preserves existing configuration. Review `.env.vps` after init. Before upgrading, save the current configuration, keys and data separately.

```sh
sh scripts/vps.sh init
sh scripts/vps.sh check
sh scripts/vps.sh up
sh scripts/vps.sh status
```

The VPS listens on `127.0.0.1:3001` only. Use SSH forwarding for administration. The generated password is in `config/mypay.env`, which also contains API credentials. Keep this file private. VPS Compose requires authentication. Disable simulation before accepting real payments. The Caddy example allows checkout and the existing scan route. Remove the scan route if unused. Share `/pay/...` links using the public HTTPS origin instead of the internal address.

## Monitoring

Open Overview → System health as administrator. Check the snapshot time, ready banks, review backlog and failed deliveries. `GET /api/admin/health` is admin-only. `GET /readyz` returns 200 for a successful SQLite read and 503 on failure or timeout. This does not test bank connectivity or disk writes. Repeated failures mark the container unhealthy. This status alone does not restart it.

## Backup and recovery

The new VPS template enables daily snapshots in `config/backups`. The server rechecks today's snapshot hourly. Old snapshots are retained. Monitor disk usage, copy snapshots off-host and separately protect `config/config.yml`, `config/mypay.env`, `.env.vps`, `.browser-data/config.key` and browser profiles. They are outside SQLite.

```sh
sh scripts/vps.sh backup
```

For a rehearsal, substitute a trusted snapshot for the example filename. Use a directory supporting hard links. The destination must be new. Restoration validates the data and creates a separate file, leaving the live database untouched.

```sh
dc() { GATEWAY_ENV_FILE=.env.vps docker compose --env-file .env.vps -f docker-compose.vps.yml "$@"; }
dc exec -T app mypay backup-check config/manual-YYYYMMDDTHHMMSSZ.db
owner=$(dc exec -T app stat -c %u:%g /app/config/mypay.db)
dc exec -T --user "$owner" app mypay restore-backup config/manual-YYYYMMDDTHHMMSSZ.db config/recovered.db
dc exec -T app mypay backup-check config/recovered.db
```

If the service cannot start, use `dc run --rm --no-deps app mypay restore-backup config/manual-YYYYMMDDTHHMMSSZ.db config/recovered.db` with restored configuration. For cutover, pause order intake, run `dc stop app`, preserve the old database and any SQLite sidecars in a separate folder, then place the verified file at `config/mypay.db`. Restore matching configuration and keys. Run `sh scripts/vps.sh up`. Avoid polling real banks from two instances.

Sign back in as administrator and reissue merchant logins. Active merchant 2FA is retained as of the snapshot. Review permission, credential and subscription changes since the snapshot. Waiting deliveries move to failed for review before retry. Reconcile bank transaction IDs with fulfillment records, especially after the snapshot time. Failed deliveries are retained for 30 days.
