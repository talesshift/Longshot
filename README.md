<h1 align="center">
  <br>
  <a>
  <img src="assets/longshot.png" alt="Longshot" width="200">
</a>

  <br>
  <b>Longshot</b>
  <br>
</h1>

<h4 align="center">A supported console game running natively on Windows & Linux, without emulation.
</h4>

<p align="center">
  <a href="https://longshot.magicbean.dev/"><b>Website</b></a> |
  <a href="https://longshot.magicbean.dev/install/"><b>Download</b></a> |
  <a href="https://discord.gg/magicbean"><b>Discord</b></a> |
  <a href="#features">Features</a> |
  <a href="#install-and-play">Install and play</a> |
  <a href="#help">Help</a> |
  <a href="#contributing">Contributing</a> |
  <a href="#license">License + Credits</a>
</p>

<p align="center">This website is our Git hosting, similar to GitHub.</p>

Longshot is a static recompilation tool. It translates a supported console game's code to LLVM IR and compiles it into
a native Windows or Linux program, with the graphics rebuilt on Vulkan and the console's system software reimplemented.
All of this happens **on your PC, from your own copy of the game**.

Longshot is a continuation of [Hookshot](https://github.com/NotRexed/Hookshot). The top maintainers have moved to this
project.

**[Join us on Discord](https://discord.gg/magicbean)!**

> [!IMPORTANT]
> This repository **does not contain the game, keys or an executable**, and it does not explain how to get them. You
> need your own copy. Everything the build creates (`longshot-game.exe`, the generated code, the shader caches and your
> saves) comes from your game and stays on your PC. Never share those files.

## About this fork (`talesshift/Longshot`)

This fork extends Longshot's **TypeScript / JavaScript Mod API** on branch **[`feat/attention-camera-direction`](https://github.com/talesshift/Longshot/tree/feat/attention-camera-direction)** (kept clean of fork-only README changes for upstream PR submission to `MagicBeanDev/Longshot`):

- **Player Attention & Lock-On Mod API (`player.*`):**
  - `player.setAttentionDirection` / `clearAttentionDirection`: override Link's horizontal attention vector so Navi hover and initial Z-Targeting follow camera aim while keeping actor-owned zones intact.
  - `player.setAttentionScoring` / `clearAttentionScoring`: customize target scoring (`lineWeight`, `distanceWeight`, `angleWeight`, `maxAngle`, `rangeScale`, `maxDistance`, `nativePriorityWeight`, `hysteresisScale`, and `receiverOwnedMode`), scoped safely to `LockOn` with boss-safe range ceilings (e.g., Bongo Bongo 40 m, Twinrova 36 m).
  - `player.attentionCandidates`: inspect Link's live Z-targeting candidate list in priority order.
  - `player.preferTarget` lock-on pick refinement (`site_pick` slot-0 handling) for smooth in-lock target switching without unwanted re-lock transitions.
- **Camera Control Mod API (`camera.*`):**
  - `camera.nudge`: smooth relative yaw/pitch rotation in free-camera states alongside controller and native mouse look.
  - `camera.suppressAutoCenter`: suppress built-in movement yaw centering via mod handle without altering Controls settings.
  - `camera.suppressLockOnLook`: suppress mouse-look orbit during lock-on while keeping look telemetry available.
  - `camera.lookDelta`: read per-frame mouse delta, right-stick look activity, and free-camera status.

Companion mod using these APIs: **[talesshift/longshot-camera-target-lock](https://github.com/talesshift/longshot-camera-target-lock)**.

## Install and play

### [🪟 &nbsp;Download for Windows](https://longshot.magicbean.dev/download/launcher/windows)

### [🐧 &nbsp;Download for Linux (AppImage)](https://longshot.magicbean.dev/download/launcher/linux)

Without installing: choose **Run portable** on the first start · Not sure? [longshot.magicbean.dev/install](https://longshot.magicbean.dev/install/) picks for your computer.

Longshot doesn't come ready to play: the **Longshot Launcher** builds it on your PC, from your own copy of the game, and
keeps it up to date. Download the launcher, not the builder: the files on
[Longshot's releases](https://git.magicbean.dev/MagicBeanDev/Longshot/releases) are what the launcher installs for you.

**You need** your own copy of the game (program `0400486024DEC000`, update v131072, build `e0f3ccfa`), 64-bit Windows
10/11 or Linux, a Vulkan 1.3 graphics card with 6 GB of video memory (mesh shaders and 8 GB recommended), 12 GB of RAM (16 GB
recommended)
and 10 GB free for the build ([requirements](docs/user/requirements.md)). The game reads its files from your copy of the game where it is, so keep it there.
The [system requirements](docs/user/requirements.md) have the details.

The player guide, also at [longshot.magicbean.dev](https://longshot.magicbean.dev/):

| Page | What it covers |
|---|---|
| [Getting started](docs/user/getting-started.md) | Download the launcher, build, play |
| [System requirements](docs/user/requirements.md) | The game version, the PC, drivers and memory |
| [Playing on the Steam Deck](docs/user/steam-deck-playbook.md) | The build, the settings and the switches that help on the Deck |
| [Settings](docs/user/graphics-and-controls.md) | The in-game menu: every row, and the controls |
| [Advanced setup](docs/user/advanced.md) | Build options, DLSS, FSR 4 and XeSS, `longshot_env.txt`, the command line |
| [Updates and saves](docs/user/updates-and-saves.md) | Updates, profiles, moving saves to and from emulators and Hookshot, where the files go, what Longshot connects to |
| [Mods](docs/user/using-mods.md) | Installing, ordering and checking mods |
| [Mod packs](docs/user/mod-packs.md) | Playing, updating and sharing packs with their own saves |

## Features

- **Native on Windows and Linux**, including the Steam Deck: no emulator, built on your PC by the Longshot Launcher,
  which keeps the game and itself up to date (stable and nightly channels).
- **Modern graphics:** Vulkan, any resolution, ultrawide and 4:3 with the HUD kept in place, frame rates above 60, and
  upscaling and frame generation with NVIDIA DLSS, AMD FSR 3.1 and FSR 4, and Intel XeSS.
- **Controllers, keyboard and mouse:** any controller SDL supports, rumble and DualSense haptics, motion, a mouse
  camera, and figure tags read from files or a Switch 2 Pro Controller.
- **Ray tracing (experimental):** ray-traced ambient occlusion, sun shadows, global illumination and reflections on GPUs with Vulkan ray queries.
- **Mods:** file mods, ExeFS patches and cheats, ordered and switched on a Mods tab in the in-game menu.
- **An in-game menu** for graphics, audio, gameplay and controls ([settings](docs/user/graphics-and-controls.md)), and
  crash and bug reports you can send in one press.

## Current goals

- **Performance:** a steady high frame rate in the heaviest areas, on every supported GPU.
- **Stability:** no crashes or freezes, on AMD, Intel and NVIDIA, Windows and Linux.
- **Mods and multiplayer.**

What is being worked on now: the [open issues](https://git.magicbean.dev/MagicBeanDev/Longshot/issues).

## Help

- [Common problems](docs/user/common-issues.md): what you see, and what to do about it.
- [Report a bug](docs/user/reporting-and-contributing.md): what to include. **Gameplay → Bug report** in the in-game
  menu gathers it in one press.
- [Report slow performance](docs/user/performance-report.md): have the game measure itself.
- [Discord](https://discord.gg/magicbean): ask the team and other players.

## Contributing

Testing on other graphics cards, playing further into the game than anyone has, and
[sending your pipeline list](docs/user/reporting-and-contributing.md#send-your-pipeline-list) all help.
[CONTRIBUTING.md](CONTRIBUTING.md) is the way in for code and docs: it points to the [developer docs](docs/dev/README.md),
which cover building from source, the [setup](docs/dev/setup.md), the [daily loop](docs/dev/developing.md) and
[how Longshot works](docs/dev/reference/architecture.md).

## License

Longshot is free software under the [GNU General Public License, version 3 or later](LICENSE) (GPL-3.0-or-later).
It is a modified version of Hookshot, which NotRexed released under the same license; the changes made since the fork
are Longshot's.

    Hookshot: Copyright (C) 2026 NotRexed and the Hookshot contributors
    Longshot: Copyright (C) 2026 the Longshot contributors

It includes code from Eden and suyu, which are under the GPL too. Third-party parts under other licenses that
work with the GPL (Sirit, the Vulkan Memory Allocator, SDL, Opus, stb_truetype, zstd, shaderc with glslang and SPIRV-Tools,
the Atkinson Hyperlegible Next and Libertinus fonts and zbic) keep their own notices in their folders; TOTKPort's notice for the parts after a64-kit (host/, builder/rt) is
host/NOTICE.TOTKPort.md.

Longshot is an unofficial fan project, not affiliated with or endorsed by Nintendo. The Legend of Zelda and Ocarina of
Time are trademarks of Nintendo.

## Credits

Longshot is a fork of NotRexed's [Hookshot](https://github.com/NotRexed/Hookshot), and exists thanks to the work of many
people:

- **NotRexed**: [Hookshot](https://github.com/NotRexed/Hookshot), which Longshot is a fork of, BlueShell (Mario Kart World),
  Skybound (Tears of the Kingdom) and the a64-kit tools (host/ and the lifter's runtime are after them).
- **[Eden](https://git.eden-emu.dev/eden-emu/eden)** and **Eglantine**: the shader recompiler and Switch 2 shader work.
- **suyu**: the `common/` headers the shader recompiler builds with; before, the graphics decoders and the AArch64 translator.
- **[seedds/nxnative](https://github.com/seedds/nxnative)**: reference for how task and mesh shaders work.
- **[EvilBoyce / evilmfkr](https://github.com/evilmfkr/Hookshot)** (EvilOOT): the GPU culling that brings back Kokiri's foliage
  (trees, ferns, grass, falling leaves, fireflies), the ambient light probes, the pond's water, the game's own fog, the freeze
  after Load (Horizon's mutex handoff) and the exposure flicker fix.
- **[zortos293/Lichii](https://github.com/zortos293/Lichii)**: reference for Ampere shader lowering, and its compare-exchange retry fix.
- **[mstorsjo/llvm-mingw](https://github.com/mstorsjo/llvm-mingw)**: the bundled Windows compiler (no Visual Studio needed).
- **NVIDIA DLSS**: builds made with NVIDIA's DLSS SDK (optional, downloaded by each build, never bundled) use NVIDIA DLSS
  Super Resolution, NVIDIA's technology. NVIDIA and DLSS are trademarks of NVIDIA Corporation.
- **AMD FSR 3.1 and FSR 4**: every build has AMD FidelityFX Super Resolution 3.1, built from AMD's MIT-licensed FidelityFX
  SDK shaders, and uses FSR 1's upscaling pass where one of the game's own upscale networks cannot run; builds made with
  FSR 4 (optional; AMD's DLLs are never bundled) use AMD FidelityFX Super Resolution 4 through AMD's MIT-licensed FSR API
  headers. Both are AMD's technology. AMD, Radeon and FidelityFX are trademarks of Advanced Micro Devices, Inc.
- **Snapdragon Game Super Resolution 2**: Qualcomm's upscaler, built into every build from its shaders in
  [SnapdragonStudios/snapdragon-gsr](https://github.com/SnapdragonStudios/snapdragon-gsr) (BSD-3-Clause,
  [license](gpu/vk/shaders/sgsr2.LICENSE); Copyright (c) Qualcomm Innovation Center, Inc.). Snapdragon is a trademark of
  Qualcomm Incorporated.
- **MAKO Scaler**: the Upscaler's MAKO Scaler is adapted from the open spatial upscaler of
  [eugeniosegala/MAKO](https://github.com/eugeniosegala/MAKO) (GPL-3.0-or-later, Copyright (C) 2025-2026 Eugenio Segala
  and contributors; [the pinned original](third_party/mako/PROVENANCE.md)).
- **[kinnay/zbic](https://github.com/kinnay/zbic)**, **Opus** and **SDL**: decompression, audio and controllers.
- **[sostenesfreitas/ocarina-recomp](https://github.com/sostenesfreitas/ocarina-recomp)**: this README's layout, and its notes
  confirmed the mesh stage's control section.
- **[MythosOfs/Orchid](https://github.com/MythosOfs/Orchid)**: the fog and exposure workaround the game used before
  its fog and lighting were fixed.
- **Mesa (NAK)**: the reference for Ampere's instruction encoding.
- Everyone who sent fixes: SkippySteve (Linux and the AppImage, and many more), monsterlag, klimovich008, hckrman101 (NVIDIA
  DLSS, DLAA and Reflex, the exposure flicker and fog fixes, build speed, CI), madebyjordan (AMD FSR 4.1), N3oTraX (FSR 4 on
  Linux), shayderrr, gab9281, Wpaif, nicholasgower, ZurielAtr, Joey-Magnus, Zorkats,
  d3zessete, chrispository, vzeol, leonidasmark, Segmentree, ShyVortex, hiKareeem and i900gaming, among others.
