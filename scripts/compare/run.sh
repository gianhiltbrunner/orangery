#!/bin/sh
# Builds and runs the Orangery vs VS Code comparison (see README.md).
# Quit Orangery and VS Code first. Takes about 10 minutes.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin="${TMPDIR:-/tmp}/orangery-bench"
echo "Compiling the benchmark…"
swiftc -O "$here/bench.swift" -o "$bin"
if [ "${1:-}" = freeze ]; then
  echo "The freeze probe samples call stacks with sudo: enter your password once (or press Ctrl+C to skip)."
  sudo -v || true
fi
exec "$bin" "$@"
