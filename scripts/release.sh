#!/bin/bash
# Builds a universal macOS Orangery.app and zips it for a GitHub release and
# the Homebrew cask (gianhiltbrunner/homebrew-tap, Casks/orangery.rb).
#
#   scripts/release.sh            build + zip, print version and sha256
#   scripts/release.sh --publish  also tag v<version>, create the GitHub release
#                                 and update the cask in the tap
set -euo pipefail

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

version=$(node -p 'require("./src-tauri/tauri.conf.json").version')
target=universal-apple-darwin
out=release
zip="$out/Orangery-$version-macos.zip"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
npm run tauri build -- --target "$target" --bundles app

app="src-tauri/target/$target/release/bundle/macos/Orangery.app"
mkdir -p "$out"
rm -f "$zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
sha=$(shasum -a 256 "$zip" | cut -d' ' -f1)
echo "version $version"
echo "zip     $zip"
echo "sha256  $sha"

[ "${1:-}" = "--publish" ] || exit 0

if [ -n "$(git status --porcelain)" ]; then
  echo "Commit your changes before publishing." >&2
  exit 1
fi
git tag "v$version"
git push origin main "v$version"
gh release create "v$version" "$zip" --title "Orangery $version" --generate-notes

tap=$(mktemp -d)
trap 'rm -rf "$tap"' EXIT
gh repo clone gianhiltbrunner/homebrew-tap "$tap" -- -q
sed -i '' -e "s/^  version \".*\"/  version \"$version\"/" \
  -e "s/^  sha256 \".*\"/  sha256 \"$sha\"/" "$tap/Casks/orangery.rb"
git -C "$tap" commit -qam "orangery $version"
git -C "$tap" push -q
echo "Published. Install with: brew install --cask gianhiltbrunner/tap/orangery"
