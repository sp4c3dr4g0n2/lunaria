#!/bin/sh
# Starts the newest version of Velatura. If a self-made update fails within a minute, the previous version comes back.
root="${XDG_DATA_HOME:-$HOME/.local/share}/velatura-app"
export VELATURA_ROOT="$root" VELATURA_LAUNCHER="$root/velatura"
began=$(date +%s)
"$root/current/velatura" "$@"
code=$?
# 129 to 143 mean that someone stopped it, except for 134 and 139, which are crashes.
case $code in 0|129|130|131|137|143) exit $code ;; esac
if [ $(($(date +%s) - began)) -lt 60 ] && [ -e "$root/previous/velatura" ]; then
  echo "This version failed to start ($code). Going back to the previous one." >&2
  ln -sfn "$(readlink -f "$root/previous")" "$root/current"
  rm -f "$root/previous"
  exec "$root/current/velatura" "$@"
fi
exit $code
