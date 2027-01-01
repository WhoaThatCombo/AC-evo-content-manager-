# Credits

ACECM is free software under the GNU General Public License, version 3 or
later (LICENSE.txt). It is not affiliated with Kunos Simulazioni or 505 Games.
Assetto Corsa and Assetto Corsa EVO are their trademarks. No game content is
included: everything is read from the user's own installation.

## Korean typeface

[Pretendard Variable v1.3.9](https://github.com/orioncactus/pretendard/tree/v1.3.9)
by Kil Hyung-jin is bundled unmodified under the SIL Open Font License 1.1.
The font and its [licence](acecm/web/fonts/OFL.txt) ship together.

## Bundled programs

- **aceconv** (`converter/`): the Assetto Corsa -> Assetto Corsa EVO car and
  track converter, GPL-3.0-or-later. Its own credits are in
  `converter/CREDITS.md`.
- **evoview** (`tools/evoview.exe`): the 3D car and track viewer and driving
  sim, GPL-3.0-or-later, built from its own repository:
  <https://github.com/WhoaThatCombo/evoview>. Its credits are in that
  repository's `THIRD-PARTY-NOTICES.md`.
- **Texture upscaler** (Convert page, "Upscale low-resolution textures"): the
  converter's own small networks, built into it; trained on Assetto Corsa car
  textures with the converter's `tools/sr_train.py`. No third-party code or
  models.

## Upscaler libraries (third-party binaries, not shipped)

- **AMD FidelityFX Super Resolution** (`amd_fidelityfx_loader_vk.dll`,
  `amd_fidelityfx_upscaler_vk.dll`), © Advanced Micro Devices, Inc. NOT
  shipped with ACECM: evoview loads them only if the user downloads them from
  AMD's FidelityFX SDK (`Kits/FidelityFX/signedbin`) and drops them on the
  app, which checks AMD's signature and places them beside `evoview.exe`.
  AMD's licence is kept in `tools/licenses/AMD-FidelityFX-LICENSE.md`.
  AMD, FidelityFX and FSR are trademarks of Advanced Micro Devices, Inc.
- **NVIDIA DLSS** (`nvngx_dlss.dll`), © NVIDIA Corporation. NOT shipped:
  the user downloads it from NVIDIA's DLSS SDK and drops it on the app, which
  checks NVIDIA's signature and places it beside `evoview.exe`. evoview uses
  it through the NGX runtime in NVIDIA's driver; ACECM and evoview contain no
  NVIDIA SDK code. NVIDIA and DLSS are trademarks of NVIDIA Corporation.

## Libraries (Rust crates)

The app and the converter are built from crates.io crates whose licences are
all compatible with the GPL-3.0: by count, mostly MIT and/or Apache-2.0, then
BSD-2/3-Clause, ISC, Zlib, Unlicense, Unicode-3.0, BSL-1.0, CC0-1.0,
CDLA-Permissive-2.0 (the webpki-roots certificate data) and MPL-2.0
(cssparser, selectors: file-level copyleft, compatible with GPL-3.0 through
its secondary-licence clause). `cargo metadata` in `native/` and
`converter/` lists every crate with its licence.

Notable ones:

| crate | licence | use |
|---|---|---|
| tauri, wry, tao | MIT / Apache-2.0 | the window (WebView2) |
| axum, hyper, tokio, reqwest | MIT | the local server and downloads |
| rustls, ring, webpki-roots | Apache-2.0 / ISC / MIT, CDLA-Permissive-2.0 | TLS |
| prost, prost-reflect | Apache-2.0 | the game's protobuf messages |
| ed25519-dalek, curve25519-dalek | BSD-3-Clause | update signatures |
| image, png, texture2ddecoder | MIT / Apache-2.0 | pictures |
| zip, tar, flate2 | MIT / Apache-2.0 | archives |
| sevenz-rust2, lzma-rust2 | Apache-2.0 | .7z archives |
| ppmd-rust, bzip2, libbz2-rs-sys | CC0-1.0 / MIT-0, MIT / Apache-2.0, bzip2-1.0.6 | .7z archives |
| iced-x86 | MIT | game binary inspection |
| intel_tex_2 (ISPC Texture Compressor), meshopt | MIT / Apache-2.0 | converter: textures, meshes |
| liblzma (xz), zstd (libzstd) | MIT / Apache-2.0, BSD-3-Clause | converter: share packages |
| vorbis_rs (libvorbis, aoTuV), lewton | BSD-3-Clause, MIT / Apache-2.0 | converter: car sounds |
