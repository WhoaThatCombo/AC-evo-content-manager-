# Assetto Corsa EVO Content Manager

**Cars, tracks, servers and a track editor for Assetto Corsa EVO.**

ACECM installs mods, converts cars and tracks from the original Assetto Corsa,
lets you draw your own maps, and runs or joins servers.
It does for [EVO](https://store.steampowered.com/app/3058630) what Content
Manager does for the first game.

**[Download the latest version](https://github.com/WhoaThatCombo/AC-evo-content-manager-/releases/latest)**
for Windows 10 and 11. There is no Linux download at the moment, see [Linux](#linux).

ACECM is free and open source. If it helps you, you can
[support it on Patreon](https://www.patreon.com/c/ACECM).

| ![Play page with a car, a track and the session settings](docs/images/play.jpg) | ![Track editor with a road selected](docs/images/track-editor.jpg) |
|---|---|
| Pick a car and a track, and drive | Draw a map and see it as the game shows it |
| ![Convert page with a grid of Assetto Corsa cars](docs/images/convert.jpg) | ![A car on a finished map in the editor's test drive](docs/images/test-drive.jpg) |
| Convert your Assetto Corsa cars and tracks | Test drive it without leaving the editor |

You need your own copy of the game. ACECM does not include the game, the
dedicated server or any Kunos content.

## Install

ACECM needs Edge WebView2, which is included with Windows 11.

1. Download **[ACECM.zip](https://github.com/WhoaThatCombo/AC-evo-content-manager-/releases/latest)**
   from the latest release and unzip it (or take `ACECM.exe` directly - some
   browsers warn about a bare `.exe`, the zip avoids that).
2. Run `ACECM.exe`. The first run offers to install it to
   `%LOCALAPPDATA%\Programs\ACECM` with Start Menu and Desktop shortcuts. Say
   no to just run it from where it is.
3. On first launch it locates the Steam game folder and `AssettoCorsaEVOServer.exe`. If either is missed, set it under **Settings**.

ACECM is not code-signed, so Windows SmartScreen shows an "unknown publisher"
warning. Each release lists the file's SHA-256 so you can check what you
downloaded. ACECM updates itself from inside the app; every update is checked
against a signature made with the project's release key before it is
installed.

Settings, server profiles, logs, and thumbnails live in `%LOCALAPPDATA%\ACECM`.
Override the data folder with the `ACECM_DATA` environment variable if you need
a clean profile.

### Linux

There is no Linux version to download right now. ACECM became a new native
Windows app in 1.0.22, and that app has not been ported to Linux. The last
Linux build, 1.0.21, was the older Python app and is no longer offered.

If you already have 1.0.21, its setup notes are in the
[README of 2.0.0](https://github.com/WhoaThatCombo/AC-evo-content-manager-/blob/v2.0.0/README.md#linux).

## Quick start

1. Open ACECM. Confirm **Settings** shows a game exe and a dedicated-server exe.
2. **Lobby** (Backend): start **proxy** and apply the redirect, then launch the game from ACECM. Steam “Verify integrity of game files” restores the original lobby URL; launch from ACECM again after that.
3. **Drive**: pick a car and a track, then Drive for single-player, or start **My server** and join it from Drive.
4. Drop a car or track archive onto any page to install. The same files again ask before overwrite.
5. **Convert**: pick an Assetto Corsa car or track from the grid and press Convert. It is checked and put in the game, ready to drive.
6. **Track editor**: New map, draw a road, Test. Build puts it in the game.

If EVO closes during startup with OptiScaler installed, try **Settings → Launch the game → I use OptiScaler**. On the next launch, ACECM asks Steam to start EVO with `-no_intro`. Drive uses the game menu to start your session, so the shortcut straight to the track is unavailable. When ACECM runs as administrator it uses the standard Steam link, which may still show the intro. Clearing the checkbox restores the usual launch behaviour. The checkbox leaves OptiScaler and its settings untouched.

## Features

### Drive

Home screen, same idea as Content Manager’s Drive:

- Pick a car (stock presets and installed mods, with thumbnails).
- Pick a stock layout or a custom track you installed.
- Single-player writes a session the client already understands and launches into it. EVO has no `-car` / `-track` launch flags; ACECM does not pretend otherwise.
- Choose what the opponents drive: the same car as you, cars of a similar level, or your own grid, car by car.
- **My server** starts a saved dedicated-server profile and waits until TCP 9700 is actually open before joining.
- Join a listed host, a favourite, or a pasted address. Join does not fire until the server port responds.

Search filters the car grid in place. Thumbnails are cached; rendering is not kicked off by typing.

Drive keeps the game open: another car, track or server takes it back to the garage and on from there. Three switches under **Settings, Starting and switching** change a few places in the game's program file, off until you turn them on: a faster start, straight to the track without the menu, and new cars and tracks going into the open game. ACECM checks the file first, keeps a copy, and puts the original bytes back when you switch them off. The faster start also lays a small library, `acecm_start.dll` (source in `gamedll/`), beside the game's exe: it keeps the finished shaders in `%LOCALAPPDATA%\ACECM\pipelines`, so your graphics card's driver need not make them again at each start. It also asks for the small files a start needs all at once instead of one by one, and keeps the loading threads from waiting for each other. Switching it off takes the library away.

### Free roam

Its own tab under Play: free roam servers in a list of their own, your own free roam servers on Eifel or on any map you have installed, and driving alone with a start place, time, weather and traffic of your choice. Everybody who joins a map needs it; ACECM asks first.

### Track editor

Draw a map from nothing or from a template (circuit, mountain road, drift lot, city block, island), change one of the game's own tracks or one you have installed, or pick a real place on a world map: its roads, houses, woods, rivers, lakes and hills are fetched (OpenStreetMap and public height maps) and laid out for you. City buildings stand on the outlines of the real ones, as high as those. The streets have lamps, trees, parked cars and people, hilly towns have stone walls, and windows are lit at night. Your own height map and OpenStreetMap file work too. Roads with kerbs, banking, bridges and tunnels, ground, pits, grid, cameras, scenery, lights, people, animals, sounds and traffic. Over 370 things to put down, 256 of them the game's own models: tyre walls, start lights, pit gear, tents, vehicles, street lamps. Trees and bushes are the game's own too.

- A map made from one of the game's tracks is a new track with its own name; the game's stays as it is. Its trees, barriers, stands and signs can be moved, copied and deleted, whole areas cleared, and roads laid over it. It is shared as a project, which holds only your changes.
- **Test** drives the map at once in the editor, in any car you have (F6 changes it), **Build** makes the track and puts it in the game, also while the game is open.
- "Check my map" says in plain words what is missing and mends most of it.
- **Share** packs the finished track (`.acemod`) or the project (`.acemap`, for others to go on with). Both are dropped on ACECM's window.
- Maps are saved in `Documents\ACECM maps`, with older versions of each.

### Content

Drop a car mod or a track pack onto **any** page (`.acemod`, `.zip`, `.7z`, `.tar`).

**Cars** install to the user profile (`Saved Games\ACE` / `ACE-Server\mods`), not into the Steam server folder. A selectable car needs both the `.kspkg` and its `.json`. The Content library flags a missing sidecar so that failure is not confused with a bad package.

**Tracks** cannot be loose files on the dedicated server: the engine resolves content by hash against `content.kspkg`. ACECM writes the track into that archive (native folder or a borrowed stock slot), takes a `.bak_pretrack` backup before the first write, and lists the result in Drive. **Stop the dedicated server first** — it keeps the archive open.

The library can delete items and export them. Export writes an `.acemod` by default: the same compressed package sharing uses (files identical to the game's own are left out and rebuilt from the installer's `content.kspkg`, so a ~540 MB converted car is a few tens of MB). Dropping an `.acemod` on any page shows what it holds, rebuilds it, checks every byte and installs it like the plain files; if it was made with a different game version, ask for the plain export. The `.zip` / `.tar` button saves the plain files (tracks in the same multiplayer pack format you can drop back in) for people without ACECM. AI splines (`.ideal_line` / `.pitlane`) are copied next to the server when the client or the import has them.

### Convert (Assetto Corsa → EVO)

Turns cars and tracks from the original Assetto Corsa installed on your PC into AC EVO mods. The converter is built into ACECM and its source is in [`converter/`](converter/) (GPL-3.0-or-later).

- **Cars**: body, LODs, materials and liveries, wheels and tyres, physics (engine, turbo, gearbox, RWD / FWD / AWD drivetrains, suspension, tyres, aero, setup ranges), lights, shift lights, dash and gauges, cameras, exhaust effects, the seated driver, car animations and sound (AC1 FMOD banks rebuilt as EVO banks).
- **Tracks**: every layout, surfaces and collision, materials, AI lines, pits and the pit limiter, grid / pit / hotlap spots, timing, TV cameras, DRS zones, the dynamic (rubbering) track, baked lighting, 3D trees and grass, CSP lights, and the track pictures and maps.
- Every conversion is checked before anything is installed, and the result (errors / warnings) is shown. Nothing that fails the check is put in the game.
- Nothing from either game is shipped: the base car and the material / sound templates are built once from **your own** AC EVO install, the first time you convert.
- **Queue**: the + on a picture, **Add to queue** or **Queue all shown** line up as many cars and tracks as you like. They are converted one after another whatever page is open, each checked and installed as usual; one that fails is named and the rest go on.
- **Updates**: cars and tracks an older ACECM converted are marked, with what converting again brings, and one press does all of them. They keep their id, their layouts and their place on your server.
- Converting again replaces the earlier version, and earlier conversions of the same car or track are offered for replacement. Replacing a car also resets the game's saved cameras and mirrors for it (the settings files are backed up first).
- A track is added to the game's track list only when you ask, using the same backed-up and verified writer as track deploy. That needs the game closed, or the switch for new cars and tracks in the open game.
- Tracks converted with an earlier version are looked at: known faults (pit lanes, solid grass) are repaired in place with one press.
- Cars driven by a CSP physics script (the T-180s: jets, afterburner, ground suction, turbines, four steered wheels) keep most of it: the script is run in a sandbox, measured, and rebuilt from EVO's own active aero, DRS, turbo and rear steering. The afterburner is on the DRS button. Not carried over: jump jacks, turbine heat, and turning the body while the wheels follow the road.
- Cars and tracks encrypted by their authors with Custom Shaders Patch are decrypted for conversion (models, textures and geometry restored). A few use a newer CSP variant that can't be restored yet (some No Hesi cars), and models whose key isn't in the built-in table stay locked; both are marked and not converted. Encrypted mods are never offered to other players and don't appear in evoview.
- Runs in the background at low priority: half your CPU cores by default, fewer when memory is short (both adjustable).

The converter is new: tracks have had less in-game testing than cars, and the result depends on the source car / track. Please report anything that looks or drives wrong, with the name and the newest log from `Saved Games\ACE\Logs`.

### Garage and tracks

- **Cars** is the list the *dedicated server* can load. That is the list that matters for a join. Open a car in **evoview** (shipped inside `ACECM.exe`, source at [WhoaThatCombo/evoview](https://github.com/WhoaThatCombo/evoview), GPL-3.0); it reads the `.kspkg` in place and does not extract the package. The viewer switches liveries in place (also from the car page), shows body kits and the seated driver, and has a drive / demo mode with suspension, lights, live dash and effects.
- **Tracks** use the same index as the launcher’s `EVENT_IDX` (for example Touristenfahrten is 18, not 0). Custom tracks appear alongside stock layouts after install.

### evoview upscalers (AMD FSR, NVIDIA DLSS)

evoview uses TAA out of the box. AMD FSR and NVIDIA DLSS are optional and need files from AMD or NVIDIA, which are not shipped with ACECM:

| Upscaler | Works on | Files | Get them from |
|---|---|---|---|
| AMD FSR 3.1 | any GPU | `amd_fidelityfx_loader_vk.dll`, `amd_fidelityfx_upscaler_vk.dll` | [AMD FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/main/Kits/FidelityFX/signedbin) |
| NVIDIA DLSS / DLAA | NVIDIA RTX | `nvngx_dlss.dll` | [NVIDIA DLSS SDK](https://github.com/NVIDIA/DLSS/tree/main/lib/Windows_x86_64/rel) |

1. Download the files: open each one on the page above and use **Download raw file**. The **evoview graphics** page has a button that opens the right page.
2. Drag them onto the ACECM window, on any page. The SDK's zip works too, or use **Choose files…** on the evoview graphics page.
3. Pick the upscaler under **evoview graphics → Upscaler**.

ACECM keeps a file only if it carries a valid digital signature from its maker (AMD or NVIDIA). Updates never remove files you added.

### Dedicated servers

Save profiles (name, track or custom track, slots, weather, time, allowed cars) and Start / Stop them.

The dedicated server is a console-subsystem binary. ACECM starts it with a hidden console and keeps a log open so the process stays up and binds its ports. There is no extra CMD window by design.

Race weekends run practice, qualifying, warm-up and race with the lengths you choose, and a race of 20 minutes or more can ask for a pit stop.

- **Results**: the sessions of your server with laps, best laps, gaps and penalties, as `.csv` or `.json`. The game's server writes them only when it is listed as Ranked; one switch in the server's settings does that.
- **Championships**: sessions become rounds, with your points, drop rounds and corrections, and standings of drivers, cars and teams to paste into Discord.
- **Drivers**: who is or was on your servers. Ban them, or let in only the drivers on a list, for every server or one. A driver who joins by address tells the server no Steam ID, so a ban does not know them; a switch refuses such joins.

New profiles start with **0 AI**. Stock servers do not run AI bots. Status is based on a live process, not a leftover PID in a file.

### Lobby

AC EVO does not expose a usable direct-connect. Joining a session goes through the game’s online lobby. ACECM runs that lobby on your machine. In proxy mode it relays to Kunos, so your account, garage and the public list stay real.

| | Proxy | Standalone |
|---|---|---|
| Upstream | Relays to Kunos | None — offline |
| Account, garage, progression | Real | Empty |
| Public server list | Yes | No |
| Your servers | Injected into the list | The only entries |

Leave **proxy** on unless you need a fully offline lobby.

### Other

- **Game settings** — the game's own settings by subject (picture, sound, wheel, cameras, mirrors, each car…), with what each one does and a search; backup, export, and restore of the settings files.
- **Share** — other ACECM users can pull the cars and tracks a server needs. Hosts also offer a compressed copy of each: files identical to the game's own are not sent and are rebuilt from the joiner's game, so a converted car of ~580 MB downloads as ~45 MB. Every rebuilt file is checked against the host's checksums; if it cannot be rebuilt (a different game version), the normal files are downloaded instead.
- **Logs** — ACECM and server output, with the noisy server time spam filtered.
- **Languages**: English and 13 others, under **Settings → Language**. Corrections from native speakers are welcome: one file per language in `acecm/web/locales`, and `node tools/check_locales.mjs` lists what a language is missing.
- **Updates** — from GitHub Releases, inside the app; each download is checked against the release signature and checksum before it replaces anything.

## Configuration

| | |
|---|---|
| Data | `%LOCALAPPDATA%\ACECM` (or `ACECM_DATA`) |
| Config | `config.json` in that folder — local paths, never part of the git repo |
| UI / API port | `ui_port` (default 8092) |
| Lobby | `backend_port` (default 448) |
| Dedicated TCP / HTTP | `default_tcp_port` 9700, `default_http_port` 8080 |

Detect walks Steam libraries for `AssettoCorsaEVO.exe` and `AssettoCorsaEVOServer.exe`. Settings overrides always win.

## Build from source

The Windows app is Rust + [Tauri](https://tauri.app) in `native/`; the web UI
it shows lives in `acecm/web`. You need the Rust MSVC toolchain and Python 3
(the build script is Python).

```bash
python build.py            # -> dist/ACECM.exe (one file: UI, viewer and data embedded)
python build.py --quick --out try   # a faster build for testing
cd native && cargo run     # development build from this checkout
```

The version lives in `native/Cargo.toml` and `native/tauri.conf.json`, which
must agree; `build.py` refuses to build when they differ.

The converter (`converter/`) is its own Rust crate; `native/build.rs` builds
it and embeds `aceconv.exe` in the app. Its formats and rules are documented
in [`converter/docs/FORMATS.md`](converter/docs/FORMATS.md), and it can be run
on its own (`aceconv car <ac1 car> <out>`, `aceconv track <ac1 track> <out>`,
`aceconv check-car` / `check-track`). Third-party crates and their licences
are listed in [CREDITS.md](CREDITS.md).

The older Python app that the last Linux build (1.0.21) was made from is no
longer in this repository.

Windows releases are built and signed locally, then published with
`tools/publish_release.py`, which refuses to upload without a signature that
verifies.

Contributor rules so a feature works on a **fresh `ACECM.exe`**, not only the author’s PC: [PORTABILITY.md](PORTABILITY.md).

## What this repository does not contain

- The game, dedicated server, or any Kunos assets (the converter builds what it needs from your own install, on your machine)
- Protobuf schemas extracted from the game binary (generated per machine on first use)
- TLS keys (the lobby proxy creates a self-signed pair locally)
- AMD's and NVIDIA's upscaler DLLs (users add them, see [evoview upscalers](#evoview-upscalers-amd-fsr-nvidia-dlss))
- `config.json` and `data/` — those stay on the machine that runs ACECM

ACECM is an independent tool. It is not affiliated with Kunos Simulazioni or 505 Games.
