#!/usr/bin/env bash
# Lays out the Linux install tree: /opt/Beekumi/beekumi (+ the pty host beside it), links to both
# where Wraithgrid (the name until 2026-12) had them, the desktop file and icons; /usr/bin/beekumi is a link made after install. Usage: stage.sh <root> <type>
# where type is deb, rpm, pacman or appimage (written to package-type for the updater).
set -euo pipefail
root=$1
type=$2
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
# shellcheck source=../app.sh
. "$here/../app.sh"
app="$app_target/release/beekumi"
host="$repo/host-rs/target/release/beekumi-host"
[[ -x $app ]] || { echo "build the app first: $app_hint" >&2; exit 1; }
[[ -x $host ]] || { echo "build the host first: cargo build --release in host-rs" >&2; exit 1; }

rm -rf "$root"
install -Dm755 "$app" "$root/opt/Beekumi/beekumi"
install -Dm755 "$host" "$root/opt/Beekumi/beekumi-host"
printf '%s\n' "$type" >"$root/opt/Beekumi/package-type"
install -Dm644 "$repo/LICENSE" "$root/opt/Beekumi/LICENSE"
# A Wraithgrid that updates itself starts its old path again, and its running agents' tools call it.
if [[ $type != appimage ]]; then
  mkdir -p "$root/opt/Wraithgrid"
  ln -s ../Beekumi/beekumi "$root/opt/Wraithgrid/wraithgrid"
  ln -s ../Beekumi/beekumi-host "$root/opt/Wraithgrid/wraithgrid-host"
fi
# Static hosts copied to Linux machines over ssh (scripts/build-remote-hosts.sh), when built.
if [[ -d $repo/host-rs/target/remote ]]; then
  mkdir -p "$root/opt/Beekumi/remote"
  cp -a "$repo/host-rs/target/remote/." "$root/opt/Beekumi/remote/"
fi
install -Dm644 "$here/beekumi.desktop" "$root/usr/share/applications/beekumi.desktop"
for size in 16 32 48 64 128 256 512; do
  dir="$root/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$dir"
  cp "$repo/build/icons/icon-$size.png" "$dir/beekumi.png"
done
echo "staged $type tree in $root"
