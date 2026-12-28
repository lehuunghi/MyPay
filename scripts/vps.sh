#!/bin/sh
# Run from a trusted source checkout or extracted source archive.
set -eu
umask 077
cd "$(dirname "$0")/.."
compose() {
  GATEWAY_ENV_FILE=.env.vps docker compose --env-file .env.vps -f docker-compose.vps.yml "$@"
}
case "${1:-check}" in
  init)
    if [ -e .env.vps ] || [ -L .env.vps ]; then
      echo 'Existing .env.vps kept.'
    else
      (set -C; cat .env.vps.example > .env.vps)
      echo 'Created .env.vps. Review settings before starting.'
    fi
    exit 0 ;;
  check|up|status|backup) ;;
  *) echo 'Usage: sh scripts/vps.sh init|check|up|status|backup' >&2; exit 2 ;;
esac
[ -f .env.vps ] || { echo 'Run sh scripts/vps.sh init first.' >&2; exit 1; }
compose config --quiet
case "${1:-check}" in
  check) echo 'Compose configuration accepted.' ;;
  up)
    compose up -d --build --wait --wait-timeout 180 app
    compose exec -T app mypay healthcheck ;;
  status)
    compose ps app
    compose exec -T app mypay healthcheck ;;
  backup)
    dest="config/manual-$(date -u +%Y%m%dT%H%M%SZ).db"
    owner=$(compose exec -T app stat -c %u:%g /app/config/mypay.db)
    compose exec -T --user "$owner" app mypay backup-now "$dest"
    compose exec -T app mypay backup-check "$dest"
    echo "Keep a private off-host copy of $dest and the matching configuration." ;;
esac
