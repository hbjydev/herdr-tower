#!/bin/sh
# Herdr won't let a mod import (or symlink) outside its own folder, so the shared
# modules are copied into each mod that uses them. `tower install-desk` embeds
# mod/shared/ directly; this refreshes the in-repo copies for `herdr-app check`.
set -eu
cd "$(dirname "$0")"
for m in tower-desk tower-home tower-strip; do
  cp shared/*.js "$m/"
done
