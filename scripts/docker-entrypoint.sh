#!/bin/sh
# Starts Mypay in the container as a normal user: the owner of the config folder, or user 10001
# when that is root. Chromium also needs that for its sandbox.
set -eu
# Started with --user, or by a rootless Docker whose root is a normal user already.
if [ "$(id -u)" != 0 ] || ! grep -q '^ *0 *0 ' /proc/self/uid_map; then exec "$@"; fi

mkdir -p config .browser-data
user=$(stat -c %u config)
group=$(stat -c %g config)
if [ "$user" = 0 ]; then
  user=10001
  group=10001
fi
# Earlier versions left files of root here. Folders shared by Windows or macOS may refuse this,
# but anyone can write to them.
find config .browser-data ! -user "$user" -exec chown -h "$user:$group" {} + 2>/dev/null || true

as_user() {
  setpriv --reuid "$user" --regid "$group" --clear-groups --bounding-set -all --no-new-privs "$@"
}
if ! as_user test -w config || ! as_user test -w .browser-data; then
  echo "User $user cannot write to config/ and .browser-data/, so Mypay runs as root" >&2
  exec "$@"
fi
export HOME=/tmp
# The same namespaces that Chromium's sandbox needs; Docker's default seccomp profile forbids them.
if ! as_user unshare --map-root-user --pid --net --fork true 2>/dev/null; then
  echo 'Chromium runs without its sandbox, because Docker does not allow it here (see security_opt in docker-compose.yml)' >&2
  export CHROME_SANDBOX=false
fi
exec setpriv --reuid "$user" --regid "$group" --clear-groups --bounding-set -all --no-new-privs "$@"
