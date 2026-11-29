#!/bin/zsh
# Cuts a numbered release: validates, rebuilds dist/MiniCut.app, then writes
# dist/MiniCut-<version>.app and the source-and-app archive dist/MiniCut-v<version>.zip.
set -euo pipefail
cd "${0:A:h:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
export CARGO_HOME="$PWD/.build/cargo"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
plist=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" resources/Info.plist)
if [[ -z "$version" || "$version" != "$plist" ]]; then
  print "Version mismatch: Cargo.toml has '$version', resources/Info.plist has '$plist'."
  exit 1
fi
app="dist/MiniCut-$version.app"
zip="dist/MiniCut-v$version.zip"
if [[ -e "$app" || -e "$zip" ]]; then
  print "Release $version already exists ($app or $zip). Bump the version first."
  exit 1
fi
if pgrep -f "$PWD/dist/MiniCut.app/Contents/MacOS/MiniCut" >/dev/null; then
  print "Quit MiniCut (dist/MiniCut.app) first; rebuilding replaces its binary."
  exit 1
fi

# Record the bumped version in Cargo.lock without touching dependencies.
cargo update --workspace --offline
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./scripts/build.sh

ditto dist/MiniCut.app "$app"
built=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$app/Contents/Info.plist")
[[ "$built" == "$version" ]] || { print "Built app reports $built, expected $version."; exit 1; }
/usr/bin/codesign --verify --deep "$app"

# Same layout as earlier releases: the project sources plus the built app under MiniCut/.
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root="$stage/MiniCut"
mkdir -p "$root/dist"
for item in Cargo.toml Cargo.lock Launch.command README.md .gitignore scripts src tests resources; do
  ditto "$item" "$root/$item"
done
ditto dist/MiniCut.app "$root/dist/MiniCut.app"
find "$root" -name .DS_Store -delete
(cd "$stage" && /usr/bin/zip -qry -X "$OLDPWD/$zip" MiniCut)

print "Released $version:"
print "  $app"
print "  $zip"
