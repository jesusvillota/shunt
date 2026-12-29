#!/bin/sh
# `shunt` launcher: runs target/release/shunt of the checkout this script lives in.
# It never builds: rebuild with `cargo build --release` after pulling.
# Link it:  ln -sf <checkout>/packaging/shunt-launcher.sh ~/.local/bin/shunt
# Resolves the symlink. POSIX sh.
self=$0
while [ -L "$self" ]; do
  dir=$(cd "$(dirname "$self")" && pwd)
  self=$(readlink "$self")
  case $self in /*) ;; *) self=$dir/$self ;; esac
done
root=$(cd "$(dirname "$self")/.." && pwd -P)
exe=$root/target/release/shunt
[ -x "$exe" ] || { echo "shunt: $exe is missing; run cargo build --release in $root" >&2; exit 1; }
exec "$exe" "$@"
