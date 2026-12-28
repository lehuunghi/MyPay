#!/bin/sh
# curl -fsSL https://github.com/lehuunghi/MyPay/releases/latest/download/install.sh | sh
set -eu

release='https://github.com/lehuunghi/MyPay/releases/latest/download'
dir="${MYPAY_DIR:-$HOME/mypay}"
new_program="$dir/.mypay.download"
new_compose="$dir/.docker-compose.yml.new"
payments_file="$dir/.payments.json.tmp"

fail() {
  printf '\nInstallation failed: %s\n' "$1" >&2
  exit 1
}

cleanup() {
  rm -f "$new_program" "$new_compose" "$payments_file"
}

# </dev/null: the script itself arrives on stdin and docker would swallow it
compose() {
  docker compose -f "$dir/docker-compose.yml" "$@" </dev/null
}

main() {
  [ ! -e "$dir/Cargo.toml" ] && [ ! -e "$dir/package.json" ] ||
    fail "$dir contains source code. Set MYPAY_DIR to another folder and run this command again."
  choose
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM # sh skips the EXIT trap when a signal ends it
  case "$mode" in
    app) install_app ;;
    docker) install_docker ;;
    *) fail 'MYPAY_MODE must be app or docker.' ;;
  esac
  echo "Your data is in $dir. Keep this folder private."
  echo 'To update, run the same command again.'
}

# First installation only: a shop that already uses an address must keep it.
set_free_port() {
  if [ -e "$dir/config" ] || [ -e "$dir/.env" ]; then return 0; fi
  port=3001
  until port_is_free || [ "$port" -ge 3100 ]; do port=$((port + 1)); done
  if [ "$port" -gt 3001 ]; then
    echo "PORT=$port" >"$dir/.env"
    echo "Another program uses port 3001, so Mypay uses port $port."
  fi
}

# Mypay leaves its own file away when .env has every secret.
show_password() {
  if grep -q "^[[:space:]]*ADMIN_PASSWORD[[:space:]]*=[[:space:]]*[\"']\{0,1\}[^[:space:]\"'#]" "$dir/.env" 2>/dev/null; then
    echo "Dashboard password: the one in $dir/.env"
  elif [ -n "$1" ]; then
    echo "Dashboard password: $1"
  fi
}

port_is_free() {
  code=0
  curl -s -o /dev/null -m 2 --noproxy '*' "http://localhost:$port" || code=$?
  [ "$code" -eq 7 ] # could not connect
}

# Mypay among the applications: the dashboard in a window of its own.
add_icon() {
  url="$1"
  if [ "$(uname -s)" = Darwin ]; then
    entry="$HOME/Applications/Mypay.app"
  elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    entry="${XDG_DATA_HOME:-$HOME/.local/share}/applications/mypay.desktop"
  else
    return 0
  fi
  # An update does not bring back an icon that the user deleted.
  if [ -e "$dir/mypay.png" ] && [ ! -e "$entry" ]; then return 0; fi
  if [ ! -e "$dir/mypay.png" ] && ! curl -fsSL "$release/mypay.png" -o "$dir/mypay.png"; then
    echo "Could not download the Mypay icon, open $url instead."
    return 0
  fi

  if [ "$(uname -s)" = Darwin ]; then
    mkdir -p "$entry/Contents/MacOS" "$entry/Contents/Resources"
    sips -s format icns "$dir/mypay.png" --out "$entry/Contents/Resources/mypay.icns" >/dev/null 2>&1 || :
    cat >"$entry/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Mypay</string>
  <key>CFBundleIdentifier</key><string>io.github.namhuynh208.mypay.dashboard</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>mypay-dashboard</string>
  <key>CFBundleIconFile</key><string>mypay</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
EOF
    cat >"$entry/Contents/MacOS/mypay-dashboard" <<EOF
#!/bin/sh
open -na 'Google Chrome' --args --app=$url || open -na 'Microsoft Edge' --args --app=$url || open $url
EOF
    chmod +x "$entry/Contents/MacOS/mypay-dashboard"
  else
    command="xdg-open $url"
    for browser in google-chrome google-chrome-stable chromium chromium-browser microsoft-edge; do
      if command -v "$browser" >/dev/null; then
        command="$browser --app=$url"
        break
      fi
    done
    mkdir -p "${entry%/*}"
    cat >"$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Mypay
Exec=$command
Icon=$dir/mypay.png
Categories=Office;Finance;
EOF
  fi
  echo 'To open the dashboard, use the Mypay icon among your applications.'
}

# An update keeps the version that is already installed.
choose() {
  mode="${MYPAY_MODE:-}"
  [ -z "$mode" ] || return 0
  if [ -e "$dir/docker-compose.yml" ]; then
    mode=docker
    return
  fi
  mode=app
  # No question without a terminal, or when the app is already there.
  if [ -e "$dir/mypay" ] || ! (: </dev/tty) 2>/dev/null; then return; fi
  cat <<'EOF'
Both versions start with this computer and again if they stop.

  1) App     light, no Docker needed (MB Bank, ACB and Techcombank use your Chrome or Edge)
  2) Docker  separate from the rest of the computer, brings its own browser

EOF
  printf 'Which one? [1] '
  read -r answer </dev/tty || answer=
  [ "$answer" != 2 ] || mode=docker
}

install_app() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) file=mypay-linux-x64 ;;
    Linux-aarch64 | Linux-arm64) file=mypay-linux-arm64 ;;
    Darwin-arm64) file=mypay-darwin-arm64 ;;
    Darwin-x86_64) file=mypay-darwin-x64 ;;
    *) fail 'There is no app for this system. Set MYPAY_MODE=docker and run this command again.' ;;
  esac
  # An update, or a root who asked for the app by name, goes on.
  if [ "$(id -u)" -eq 0 ] && [ -z "${MYPAY_MODE:-}" ] && [ ! -e "$dir/mypay" ]; then
    fail 'You are root, so the browser that opens your bank would run without its sandbox. Log in with a normal account and run this command again, or set MYPAY_MODE=docker. To use root anyway, set MYPAY_MODE=app.'
  fi
  mkdir -p "$dir"
  set_free_port
  echo 'Downloading Mypay...'
  curl -fsSL "$release/$file" -o "$new_program" ||
    fail 'Could not download Mypay. Check your network and run this command again.'
  chmod +x "$new_program"
  "$new_program" --version >/dev/null 2>&1 </dev/null ||
    fail 'The app does not run on this system, which may be too old. Set MYPAY_MODE=docker and run this command again.'
  echo
  MYPAY_DIR="$dir" "$new_program" install </dev/null || exit 1
  printf '\n'
  show_password "$(sed -n 's/^ADMIN_PASSWORD=//p' "$dir/config/mypay.env" 2>/dev/null)"
  port=$(cat "$dir/.env" "$dir/config/mypay.env" 2>/dev/null |
    sed -n "s/^[[:space:]]*PORT[[:space:]]*=[[:space:]]*[\"']\{0,1\}\([0-9]\{1,\}\).*/\1/p" | head -n 1)
  add_icon "http://localhost:${port:-3001}"
}

# Docker starts Mypay again by itself, but only once Docker is running.
start_docker_at_login() {
  if [ "$(uname -s)" = Darwin ]; then
    agent="$HOME/Library/LaunchAgents/io.github.namhuynh208.mypay.docker.plist"
    mkdir -p "$HOME/Library/LaunchAgents"
    cat >"$agent" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>io.github.namhuynh208.mypay.docker</string>
  <key>ProgramArguments</key>
  <array><string>/usr/bin/open</string><string>-g</string><string>-j</string><string>-a</string><string>Docker</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
EOF
    echo "Docker Desktop now opens when you log in. To undo: rm \"$agent\""
  elif command -v systemctl >/dev/null && ! systemctl is-enabled --quiet docker 2>/dev/null; then
    echo 'Docker may not start with this computer. To turn that on: sudo systemctl enable docker'
  fi
}

install_docker() {
  command -v docker >/dev/null ||
    fail 'Docker is not installed. Get it at https://docs.docker.com/get-docker/ and run this command again.'
  docker info >/dev/null 2>&1 ||
    fail 'Docker is not running, or this account is not allowed to use it.'
  docker compose version >/dev/null 2>&1 ||
    fail 'Docker Compose is missing. See https://docs.docker.com/compose/install/'

  mkdir -p "$dir"
  set_free_port
  curl -fsSL "$release/docker-compose.yml" -o "$new_compose" ||
    fail 'Could not download docker-compose.yml. Check your network and run this command again.'

  echo 'Downloading Mypay, the first time can take a few minutes...'
  docker compose -f "$new_compose" pull </dev/null ||
    fail 'Could not download Mypay. Check your network and run this command again.'

  # Version 0.1 kept the transactions in Redis.
  if [ -f "$dir/docker-compose.yml" ] && [ ! -e "$dir/config/mypay.db" ] &&
    compose config --services | grep -qx redis; then
    echo 'Moving the transaction history from Redis to the new version...'
    # Only for this account: the file holds descriptions and amounts.
    { compose up -d redis && sleep 2 && (
      umask 077
      rm -f "$payments_file"
      compose exec -T redis redis-cli --raw get payments >"$payments_file"
    ); } ||
      fail 'Could not read the transaction history from Redis. Your old data is untouched, run this command again.'
    docker compose -f "$new_compose" run --rm -T app mypay import-payments <"$payments_file" ||
      fail 'Could not move the transaction history to the new version. Your old data is untouched, run this command again.'
  fi

  first=
  if [ ! -e "$dir/docker-compose.yml" ] || [ ! -e "$dir/config/config.yml" ]; then first=1; fi
  mv -f "$new_compose" "$dir/docker-compose.yml"
  compose up -d --no-build --remove-orphans ||
    fail "Could not start Mypay. If another program uses port 3001, add the line PORT=3002 to $dir/.env and run this command again."

  url="http://$(compose port app 3001)"
  tries=0
  until curl -s -o /dev/null -m 2 --noproxy '*' "$url"; do
    tries=$((tries + 1))
    [ "$tries" -lt 60 ] ||
      fail "Mypay did not start. To see why: docker compose -f \"$dir/docker-compose.yml\" logs --tail 50 app"
    sleep 1
  done

  printf '\nMypay is running: %s\n' "$url"
  show_password "$(compose exec -T app cat config/mypay.env 2>/dev/null | sed -n 's/^ADMIN_PASSWORD=//p')"
  add_icon "$url"
  # An update does not bring back what the user turned off.
  [ -z "$first" ] || start_docker_at_login
}

main
