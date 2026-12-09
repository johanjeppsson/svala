#!/usr/bin/env bash
# Builds Svala from this checkout and installs it as a systemd user service:
#
#   - the server (with the web app inside) into $SVALA_HOME/bin
#   - the Android apps into $SVALA_HOME/apps, where installed apps find their updates
#     (skipped with --no-apps, or when no Android SDK is set up)
#   - the service file, then restarts the service
#
# $SVALA_HOME (default ~/.local/share/svala) also holds the database, cache and backups.
# The Android apps must be signed with the same key every time, or they can't update each other:
# set SVALA_KEYSTORE etc. (see android/tv/build.gradle.kts), or always deploy from one machine.
set -euo pipefail

apps=1
[ "${1:-}" = "--no-apps" ] && apps=0
home="${SVALA_HOME:-$HOME/.local/share/svala}"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"

echo "Building the web app and server…"
(cd web && npm ci --silent && npm run -s build)
cargo build --release -q -p svala-server

if [ "$apps" = 1 ] && [ -n "${ANDROID_HOME:-}" ] && [ -n "${JAVA_HOME:-}" ]; then
  echo "Building the Android apps…"
  (cd android && ./gradlew -q :phone:assembleRelease :tv:assembleRelease && ./gradlew -q --stop)
else
  apps=0
  echo "Skipping the Android apps (--no-apps, or ANDROID_HOME / JAVA_HOME not set)."
fi

mkdir -p "$home/bin" "$home/apps" "$HOME/.config/systemd/user"
# Replace the binary by renaming, so the running server isn't disturbed until the restart.
cp target/release/svala-server "$home/bin/svala-server.new"
mv "$home/bin/svala-server.new" "$home/bin/svala-server"
if [ "$apps" = 1 ]; then
  for p in phone tv; do
    out="android/$p/build/outputs/apk/release"
    # The metadata last: an app only counts as published once both files are in place.
    cp "$out/$p-release.apk" "$home/apps/$p.apk.new" && mv "$home/apps/$p.apk.new" "$home/apps/$p.apk"
    cp "$out/output-metadata.json" "$home/apps/$p.json"
  done
fi

cp contrib/svala.service "$HOME/.config/systemd/user/svala.service"
systemctl --user daemon-reload
systemctl --user enable -q svala
systemctl --user restart svala
echo "Svala $(git describe --always --dirty) is running from $home."
if [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" != yes ]; then
  echo "Note: it stops when you log out. To start it at boot: loginctl enable-linger $USER"
fi
