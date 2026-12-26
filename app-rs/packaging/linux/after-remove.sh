#!/bin/sh
# Only the links we made; an upgrade runs this for the old package, so keep a live target.
for name in beekumi wraithgrid; do
  if [ -L "/usr/bin/$name" ] && [ ! -e "/usr/bin/$name" ]; then rm -f "/usr/bin/$name"; fi
done
exit 0
