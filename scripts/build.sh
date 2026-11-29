#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
export CARGO_HOME="$PWD/.build/cargo"
command -v cargo >/dev/null || { print 'Rust is missing. Run: brew install rust ffmpeg'; exit 1; }
command -v ffmpeg >/dev/null || { print 'FFmpeg is missing. Run: brew install ffmpeg'; exit 1; }
cargo build --release --locked
# DeepFilterNet3 voice cleanup (MIT/Apache-2.0), pinned and verified.
deep_filter=".build/deps/deep-filter-0.5.6-aarch64-apple-darwin"
deep_filter_sha=4601e7f4e4c03e59a4c5b5000216ef3add3e808799cfccd95e14e83ea4611081
if [[ ! -f "$deep_filter" ]]; then
  mkdir -p .build/deps
  curl -fsSL -o "$deep_filter.part" https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/deep-filter-0.5.6-aarch64-apple-darwin
  mv "$deep_filter.part" "$deep_filter"
fi
print "$deep_filter_sha  $deep_filter" | shasum -a 256 -c --status || { print "deep-filter checksum mismatch: $deep_filter"; exit 1; }
chmod +x "$deep_filter"
bundle="${MINICUT_BUNDLE_PATH:-$PWD/dist/MiniCut.app}"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp target/release/minicut "$bundle/Contents/MacOS/MiniCut"
cp "$deep_filter" "$bundle/Contents/MacOS/deep-filter"
mkdir -p "$bundle/Contents/Resources/DeepFilterNet"
cp resources/deepfilternet/LICENSE-* "$bundle/Contents/Resources/DeepFilterNet/"
cp resources/Info.plist "$bundle/Contents/Info.plist"
cp resources/MiniCut.icns "$bundle/Contents/Resources/MiniCut.icns"
cp resources/THIRD_PARTY.md "$bundle/Contents/Resources/THIRD_PARTY.md"
cp resources/luts/daedal/LICENSE.txt "$bundle/Contents/Resources/DAEDAL-LICENSE.txt"
/usr/bin/codesign --force --deep --sign - "$bundle"
print "Built: $bundle"
