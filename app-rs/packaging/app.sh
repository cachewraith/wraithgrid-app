# Which app the packages carry (sourced by the package scripts; `repo` is set first):
#   WG_APP=tauri  the Tauri app (desktop-rs), the default: what ships today
#   WG_APP=gpui   the GPUI app (app-rs/crates/app, ADR 0005), same names, paths and app id, so
#                 installing it upgrades a Tauri or Electron install in place (#200)
# Sets: version, app_target (the cargo target dir the binary is under), app_hint (how to build).
WG_APP=${WG_APP:-tauri}
case $WG_APP in
  tauri)
    app_manifest="$repo/desktop-rs/Cargo.toml"
    app_target="$repo/desktop-rs/target"
    app_hint="bun run tauri:renderer && cargo build --release --manifest-path desktop-rs/Cargo.toml"
    ;;
  gpui)
    app_manifest="$repo/app-rs/crates/app/Cargo.toml"
    app_target="$repo/app-rs/target"
    app_hint="cargo build --release --locked -p wraithgrid (in app-rs)"
    ;;
  *)
    echo "WG_APP must be tauri or gpui, not $WG_APP" >&2
    exit 1
    ;;
esac
version=$(grep -m1 '^version' "$app_manifest" | sed -E 's/.*"(.*)".*/\1/')
