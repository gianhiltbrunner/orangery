#!/bin/sh
# Builds and runs the Orangery vs VS Code comparison (see README.md).
# Quit Orangery and VS Code first. Takes about 10 minutes.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin="${TMPDIR:-/tmp}/orangery-bench"
echo "Compiling the benchmark…"
swiftc -O "$here/bench.swift" -o "$bin"
if [ "${1:-}" = freeze ]; then
  # Call stacks need root (WebKit's helpers are hardened); only an admin can.
  if id -Gn | tr ' ' '\n' | grep -qx admin; then
    echo "The freeze probe also samples call stacks, which needs your password once."
    sudo -v || echo "No password given: CPU per process and thread only."
  else
    echo "Not an administrator: CPU per process and thread only, no call stacks."
  fi
fi
exec "$bin" "$@"
