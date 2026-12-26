#!/bin/sh
# The `beekumi` command (and `wraithgrid`, its name until 2026-12, for scripts that call it), and
# the desktop caches refreshed.
ln -sf /opt/Beekumi/beekumi /usr/bin/beekumi
ln -sf /opt/Beekumi/beekumi /usr/bin/wraithgrid
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
exit 0
