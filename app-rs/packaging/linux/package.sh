#!/usr/bin/env bash
# Builds the Linux packages of the GPUI app. The package's own id stays `wraithgrid`, the app's
# name until 2026-12: installing one upgrades an older install in place (`pacman -U --noconfirm`,
# which the installed app's updater runs, refuses to replace a package of another name). The files
# are named as the in-app updater looks for them (beekumi_core::update::asset_name). Needs fpm (deb, rpm,
# pacman) and appimagetool (AppImage). Usage: package.sh [deb|rpm|pacman|appimage|all]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out="$repo/app-rs/target/dist"
# shellcheck source=../app.sh
. "$here/../app.sh"
arch=$(uname -m)
mkdir -p "$out"

# Run-time libraries of the binary (readelf -d … NEEDED), by each distro's package names.
# The tray icon also uses libayatana-appindicator3 when present (loaded at run time).
# webkit2gtk for the preview (wry), xcb/xkbcommon for X11, the Vulkan and Wayland client
# libraries it loads at run time (blade renderer, Wayland windows), and ALSA for voice typing's
# microphone (cpal).
deb_deps=(libwebkit2gtk-4.1-0 libgtk-3-0 libsoup-3.0-0 libxcb1 libxkbcommon0 libxkbcommon-x11-0
  libvulkan1 libwayland-client0 libasound2 xdg-utils)
rpm_deps=(webkit2gtk4.1 gtk3 libsoup3 libxcb libxkbcommon libxkbcommon-x11 vulkan-loader
  libwayland-client alsa-lib xdg-utils)
pacman_deps=(webkit2gtk-4.1 gtk3 libsoup3 libxcb libxkbcommon libxkbcommon-x11
  vulkan-icd-loader wayland alsa-lib xdg-utils)

fpm_build() {
  local type=$1 file=$2; shift 2
  local root="$repo/app-rs/target/package/$type"
  "$here/stage.sh" "$root" "$type"
  local deps=()
  for d in "$@"; do deps+=(--depends "$d"); done
  # deb and rpm run the install script on an upgrade too; pacman needs to be told.
  if [[ $type == pacman ]]; then deps+=(--after-upgrade "$here/after-install.sh"); fi
  fpm -s dir -t "$type" -C "$root" -f -p "$out/$file" \
    --name wraithgrid --provides beekumi --version "${version//-/\~}" --license MIT \
    --vendor cachewraith --maintainer cachewraith --url https://github.com/cachewraith/wraithgrid \
    --description "Beekumi: all your coding agents, side by side, each with its own account and project folder." \
    --category Development \
    --after-install "$here/after-install.sh" --after-remove "$here/after-remove.sh" \
    "${deps[@]}" .
}

case_arch() { # deb, rpm, pacman, AppImage spellings of this machine's arch
  case "$arch" in
    x86_64) echo "amd64 x86_64 x64 x86_64" ;;
    aarch64) echo "arm64 aarch64 aarch64 arm64" ;;
    *) echo "$arch $arch $arch $arch" ;;
  esac
}
read -r a_deb a_rpm a_pacman a_appimage <<<"$(case_arch)"

build_appimage() {
  local root="$repo/app-rs/target/package/appimage"
  "$here/stage.sh" "$root" appimage
  local dir="$repo/app-rs/target/package/Beekumi.AppDir"
  rm -rf "$dir"
  mkdir -p "$dir"
  cp -a "$root/opt/Beekumi/." "$dir/"
  cp "$root/usr/share/applications/beekumi.desktop" "$dir/beekumi.desktop"
  sed -i 's#^Exec=.*#Exec=beekumi %U#' "$dir/beekumi.desktop"
  cp "$root/usr/share/icons/hicolor/512x512/apps/beekumi.png" "$dir/beekumi.png"
  cp -a "$root/usr" "$dir/usr"
  ln -sf beekumi "$dir/AppRun"
  ARCH=$arch appimagetool --no-appstream "$dir" "$out/Beekumi-$version-$a_appimage.AppImage"
}

what=${1:-all}
[[ $what == deb || $what == all ]] && fpm_build deb "beekumi-$version-$a_deb.deb" "${deb_deps[@]}"
[[ $what == rpm || $what == all ]] && fpm_build rpm "beekumi-$version-$a_rpm.rpm" "${rpm_deps[@]}"
[[ $what == pacman || $what == all ]] && fpm_build pacman "beekumi-$version-$a_pacman.pacman" "${pacman_deps[@]}"
[[ $what == appimage || $what == all ]] && build_appimage
# Installs from before the rename look for the old names.
"$here/../old-names.sh" "$out" "$version"
# Electron installs update into this build through these (the bridge).
if [[ $what == all ]]; then
  "$here/../electron-latest-yml.sh" "$out" "$version" latest-linux.yml \
    "Beekumi-$version-$a_appimage.AppImage" "beekumi-$version-$a_deb.deb" \
    "beekumi-$version-$a_rpm.rpm" "beekumi-$version-$a_pacman.pacman"
fi
# The updater checks every download against this file before installing it.
(cd "$out" && sha256sum -- * 2>/dev/null | grep -v -e SHA256SUMS -e '\.yml$' >SHA256SUMS.txt)
ls -l "$out"
