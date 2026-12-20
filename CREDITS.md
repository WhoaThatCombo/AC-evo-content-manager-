# Credits

ACECM is free software under the GNU General Public License, version 3 or
later (LICENSE.txt). It is not affiliated with Kunos Simulazioni or 505 Games.
Assetto Corsa and Assetto Corsa EVO are their trademarks. No game content is
included: everything is read from the user's own installation.

## Bundled programs

- **aceconv** (`converter/`): the Assetto Corsa -> Assetto Corsa EVO car and
  track converter, GPL-3.0-or-later. Its own credits are in
  `converter/CREDITS.md`.
- **evoview** (`tools/evoview.exe`): the 3D car and track viewer and driving
  sim, GPL-3.0-or-later, built from its own repository:
  <https://github.com/WhoaThatCombo/evoview>. Its credits are in that
  repository's `THIRD-PARTY-NOTICES.md`.
- **Real-ESRGAN** (`tools/realesrgan/`): the optional texture upscale of the
  Convert page ("Upscale low-resolution textures"), run by the converter as
  a separate program. `realesrgan-ncnn-vulkan.exe` (Real-ESRGAN ncnn Vulkan,
  <https://github.com/xinntao/Real-ESRGAN-ncnn-vulkan>, MIT, © 2021 Xintao
  Wang; based on realsr-ncnn-vulkan, MIT, © 2019 nihui; built on Tencent's
  ncnn, BSD-3-Clause, with glslang and libwebp) and the
  `realesr-animevideov3` model from Real-ESRGAN
  (<https://github.com/xinntao/Real-ESRGAN>, BSD-3-Clause, © 2021 Xintao
  Wang), unchanged; `vcomp140.dll` is Microsoft's OpenMP runtime from the
  Visual C++ Redistributable. The licences ship beside them in
  `tools/realesrgan/LICENSE.txt`. Paper: Wang, Xie, Dong, Shan, "Real-ESRGAN:
  Training Real-World Blind Super-Resolution with Pure Synthetic Data", ICCVW
  2021.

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
| iced-x86 | MIT | game binary inspection |
| intel_tex_2 (ISPC Texture Compressor), meshopt | MIT / Apache-2.0 | converter: textures, meshes |
| liblzma (xz), zstd (libzstd) | MIT / Apache-2.0, BSD-3-Clause | converter: share packages |
| vorbis_rs (libvorbis, aoTuV), lewton | BSD-3-Clause, MIT / Apache-2.0 | converter: car sounds |
