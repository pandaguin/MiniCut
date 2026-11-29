# Bundled film looks

MiniCut includes the eight 33-point CUBE tables in the DAEDAL Film and Mono Pack,
downloaded by the user from the author's release on 27 November 2026.

- Author and pack: https://daedal.art/resources/film-and-mono-pack/
- Original archive: https://github.com/luciansofronie/daedal-downloads/releases/download/packs-v1/DAEDAL_Film_and_Mono_Pack.zip
- License: CC0 1.0 Universal. Original license and README are in `luts/daedal/`.
- Legal text: https://creativecommons.org/publicdomain/zero/1.0/legalcode

The source tables are unmodified. MiniCut shortens their display names and composes
the selected table with strength and color-wheel adjustments for preview. These
are creative looks for Rec.709 footage, not camera Log conversion LUTs. The archive
contains Stock 250D, Stock 500T, Portrait 400, Reversal 100, Expired, Home Movie,
Mono Silver and Mono Contrast. The author's page advertises ten looks, but this
release archive contains eight.

# Voice cleanup (noise reduction)

MiniCut bundles the unmodified `deep-filter` 0.5.6 command-line tool for Apple silicon
from DeepFilterNet, which contains the DeepFilterNet3 model. It is run as a separate
process to make a cleaned copy of each video's lossless source audio.

- Project: https://github.com/Rikorose/DeepFilterNet
- Binary: https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/deep-filter-0.5.6-aarch64-apple-darwin
  (SHA-256 4601e7f4e4c03e59a4c5b5000216ef3add3e808799cfccd95e14e83ea4611081)
- Copyright (c) 2021 Hendrik Schröter. Dual-licensed under MIT or Apache-2.0;
  both texts are in `deepfilternet/` and in the app bundle under `Resources/DeepFilterNet/`.
