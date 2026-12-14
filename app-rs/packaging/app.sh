# The app the packages carry (sourced by the package scripts; `repo` is set first): the GPUI app
# (app-rs/crates/app, ADR 0005), with the Electron and Tauri apps' names, paths and app id, so
# installing it upgrades an Electron or Tauri install in place (#200).
# Sets: version, app_target (the cargo target dir the binary is under), app_hint (how to build).
app_manifest="$repo/app-rs/crates/app/Cargo.toml"
app_target="$repo/app-rs/target"
app_hint="cargo build --release --locked -p wraithgrid (in app-rs)"
version=$(grep -m1 '^version' "$app_manifest" | sed -E 's/.*"(.*)".*/\1/')
