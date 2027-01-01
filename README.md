# Numidium

Numidium is a new renderer for The Elder Scrolls III: Morrowind. It is based on MGE XE,
the Morrowind Graphics Extender, and it replaces it. The game and its scripts stay the same,
and most mods work as before.

Morrowind still runs the game: the world, the AI, the scripts and the Lua mods of MWSE. Numidium takes over the
picture and draws all of it with a modern graphics API. The limits of the Direct3D 8 era, such as 8 lights for
each object, do not apply.

This is a test build. The latest build is on the
[release page](https://github.com/StormAtronach/nirender-plugin/releases/latest). Its release notes list the
changes, the known issues and the checks to do by hand.

This page has the [quick install](#install-and-first-start). [The install guide](docs/INSTALL.md) has the other
ways to install, the settings, the upgrade and the uninstall. [The help page](docs/TROUBLESHOOTING.md) has the
failures and the bug report.

Developers, see `DEVELOPERS.md` on GitHub, at
<https://github.com/StormAtronach/nirender-plugin/blob/master/DEVELOPERS.md>.

## Before you install

- 64-bit Windows 10 or 11.
- A graphics card with a current driver for Vulkan or Direct3D 12. The renderer uses one of the two through
  wgpu, a graphics library. If your card cannot run the renderer, a message box says so at the start. See
  [Message boxes at the start](docs/TROUBLESHOOTING.md#message-boxes-at-the-start).
- Morrowind with MWSE 2.1 and the Morrowind Code Patch 2.4 or 2.5 beta 19. Install MWSE first. This build replaces only
  its `MWSE.dll`. We have not tested a later version of the Code Patch. If it changes the game's code in a way that
  the renderer does not know, a message box says so. See
  [Message boxes at the start](docs/TROUBLESHOOTING.md#message-boxes-at-the-start).
- The archive's own `MWSE.dll`. The public MWSE does not have the parts that the renderer uses. With the public
  `MWSE.dll`, the game runs without the new renderer, and a message box says why.
- `MWSE-Update.exe` puts the public `MWSE.dll` back and turns the renderer off, so do not run it with this build.
  If your Mod Organizer 2 runs `MWSE-Update.exe` before the game, remove that step.
- The new renderer does not support MSOC, the occlusion culling mod for MWSE. Remove MSOC. If it is a mod in Mod
  Organizer 2, untick it. If you put its files into `Data Files` yourself, remove `MWSE\lib\msoc.dll` and the
  `MWSE\mods\msoc` folder.
- Old post shaders in `.fx` files do not run. See
  [Old shaders do not run](docs/TROUBLESHOOTING.md#old-shaders-do-not-run).

## What it can do

Numidium draws the game with wgpu 31, on Vulkan or Direct3D 12. It keeps what MGE XE gives, and it uses the GPU in
ways that Direct3D 9 cannot: in each frame, 5 compute shader passes do work on the GPU.

### For players

- **Shorter frames in a measured test.** On 2026-11-23 we measured the arrival in Narsis with a test build of that
  date, the release's default settings (the distant land made with our test settings) and 12 runs. The PC had an
  NVIDIA GeForce RTX 5070 and an Intel Core i7-14700KF. The mean frame took 4.26 ms with this renderer and 5.89 ms
  with MGE XE on Direct3D 9: 28 % less. The slowest 1 % of the frames took 15.92 ms against 17.78 ms: 10 % less.
  This is one place on one PC.
- **No light limit.** Every light in reach lights each pixel. The game's own limit of 8 lights for each object is
  gone. Per-pixel lighting is on by default.
- **Work on the GPU.** Compute shaders choose the distant buildings to draw, for each of 6 views in each frame:
  the main view, the water reflection and 4 shadow layers. Compute shaders also choose the distant lamps and the
  smoke columns, and they make the particles and the morph animations. The GPU writes its own draw lists (indirect
  draws). Where the card supports them, the textures go to the shaders as binding arrays ("bindless").
- **A 64-bit renderer.** The renderer draws in a 64-bit program of its own, `numidium.exe`. The 32-bit game makes
  no Direct3D device, and the distant land and its GPU data stay in the 64-bit program.
- **Vulkan or Direct3D 12**, with one setting. See `renderer_backend` in
  [Settings you can change](docs/INSTALL.md#in-mgexetoml-below-runtime).
- **Distant land and distant statics:** the land and the buildings far past the normal view range. When the load
  order or the settings change, the game makes the distant land again at the start (on by default).
- **Distant lamps and fires.** In cells that are not loaded, lamps and fires show as points of light and light the
  land. Fires have smoke columns.
- **Sun shadows** in 4 layers, to the normal view range, with edges that stay in place. The distant land and the
  distant statics cast them. The characters keep the game's own shadows.
- MGE XE's grass and water reflections, and the game's sky with the sun, the moons and the weathers.
- The ponds and rivers of True Water, which comes with this build. True Water is a mod that puts water anywhere,
  for example a pond on a hill.
- **Post shaders**, the effects on the whole picture. Numidium's shaders run, and 3 new ones use several passes:
  Bloom, SSAO S_A and Depth of Field S_A. 26 shader packs port other mods' shaders.
- No shimmer far from the world's centre, for example in province mods.
- **The F10 overlay** shows the frame rate, the worst frames and the memory of the renderer, the GPU and the game.
- An autosave and a new renderer when the renderer fails, for example after a driver reset. You play on. The Load
  menu shows the autosave as "Numidium autosave" with the date and the time. See
  [If the game or the renderer fails](docs/TROUBLESHOOTING.md#if-the-game-or-the-renderer-fails).
- F11 writes a capture of 3 frames for bug reports. Developers can play it again without the game.

### For modders

- **WGSL post shaders.** A shader can have several passes, a pass at a part of the screen size, up to 10
  textures, and the frame's lights and weather. A `//! settings:` line names the values that a player can change,
  and the game keeps them.
- **Hook files.** A mod can replace named WGSL functions of the water, the clouds, the grass, the shadows and the
  particles. The particle hook is new. The renderer skips a broken file and writes the error to the log.
- **Water shaders** for each water surface.
- **Shader work in the game.** A shader loads again when you save its file. The Parameters window changes its
  values, and a compile error names the line of the file.
- **Lua.** The `mge` API works on wgpu, but its HUD calls do nothing. `mge.camera.setViewOptions` gives a mod's
  own view the distant land, the statics, the grass, the water and the shaders. The `nirender` Lua table has the
  overlay, 19 live settings, debug views (lights, shadow layers, shadow map, water, post, fog) and debug shapes
  (lines, boxes and spheres).

### What it makes possible

- wgpu 31 has experimental ray queries on Vulkan and Direct3D 12, for cards that support them. The renderer does
  not use ray tracing today.

## Safety tests

- **One 8.5-hour game session: PASS.** The test build of 2026-12-07 (nirender-plugin 3e46514b) on Vulkan. The game did
  not crash, and the renderer had no graphics errors. The memory use is in "Known issues" below.
- **A lost graphics device during a game load, on Vulkan and on Direct3D 12: PASS.** The autosave put the player
  back at the same place, and the other saves did not change.
- **Direct3D 12 in a window: PASS.** The test covered game loads, weapons, spells, a torch, the menus, the water
  and snow. Direct3D 12 drew them with no graphics errors, and the saves did not change.
- **Not done yet.** We have not run the Direct3D 12 tests in fullscreen.

Every code change passes automatic tests and picture comparisons before it goes in.

## Install and first start

These steps use Mod Organizer 2 with Root Builder. [Before the steps](docs/INSTALL.md#before-the-steps) says what
Root Builder does and where to get it. Without Root Builder, or without a mod manager, use
[the install guide](docs/INSTALL.md) instead.

1. Download the archive from the release page. Its folder `Numidium docs\ports` has the shader packs, which are
   optional. See [Shader packs](docs/INSTALL.md#shader-packs).
2. Make a copy of your own `MWSE.dll`. It is in your MWSE mod's `Root` folder, or in the Morrowind folder if you
   installed MWSE there. Keep the copy outside the game and the mods.
3. If your old MGE XE is a mod, untick it in the mod list. If it is in the Morrowind folder, see
   [An old MGE XE in the Morrowind folder](docs/INSTALL.md#an-old-mge-xe-in-the-morrowind-folder) first.
4. Unpack the main archive into a new folder. In Mod Organizer 2, right-click the mod list, select "Create empty
   mod", and give the mod a name. Then right-click the new mod and select "Open in Explorer".
5. Make a `Root` folder in the new mod. Put five files and the `mge3` folder of the archive into it: `d3d8.dll`,
   `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe` and `MWSE.dll`. Put the contents of the archive's `Data Files`
   folder into the mod's main folder, next to `Root`. The game does not need the readme and license files.
6. Check that the mod has the renderer plugin. See [Check the install](docs/INSTALL.md#check-the-install).
7. Tick the mod. Put it below your MWSE mod in the mod list, so that its `MWSE.dll` wins.
8. Leave `Water Volumes Kit.esm` off in the list of content files (`.esp` and `.esm`), unless another content file
   needs it. It holds True Water's water pieces for mod makers. True Water itself does not need it.
9. Add `MGEXEgui.exe` as an executable in Mod Organizer 2. Take the file in the mod's `Root` folder.
10. Start `MGEXEgui.exe` from Mod Organizer 2. It opens on the Distant land page. Pick your grass if you use any,
    then click "Generate". Do this one time, before the first start of the game.
11. On the Settings page, set the resolution and the monitor. See
    [On the Settings page](docs/INSTALL.md#on-the-settings-page-of-mgexeguiexe).
12. Click "Save" in the bar at the bottom, then close `MGEXEgui.exe`.
13. Start `Morrowind.exe` from Mod Organizer 2. Always start `MGEXEgui.exe` and the game from Mod Organizer 2.
14. To check that the new renderer is in use, close the game and start `MGEXEgui.exe` again. On the
    Game and help page, "Fix a problem" shows "Last start: Numidium (wgpu)" and the time of that start.

[The first start: the details](docs/INSTALL.md#the-first-start-the-details) has the other checks, and the line that
names the graphics API. [Where your files are](docs/INSTALL.md#where-your-files-are) says where Root Builder puts
`mgeXE.toml` and the logs.

## Known issues

- The sun shadow ends at the normal view range. The distant land and the distant statics take no sun shadow yet.
- After you travel, the distant statics can appear as they load. Travel here means a door, a silt strider or boat
  trip, Recall, or `coc`, the console command that moves you to a cell. The trip does not wait for the distant
  statics. A game load waits: the loading bar says "Loading distant land..." and stays until the distant statics around
  you are there, for at most 5 s. To turn that wait off, start `MGEXEgui.exe`, open "Advanced options" on the
  Distant land page, and untick "Wait on the loading screen for the distant land."
- The game can crash or hang when it closes, after play has ended. The crash or hang does not change play.
- **Memory use grows in long sessions.** The longer you play, and the more new land you visit, the more system
  memory and video memory the game uses. We measured one session of 8.5 hours on one PC: the test build of
  2026-12-07 (nirender-plugin 3e46514b) on Vulkan, with an NVIDIA GeForce RTX 5070. The game did not crash.
  Another PC, other mods or another route can give other numbers. The renderer draws in its own program,
  `numidium.exe`, the helper.

  ![System memory of the game and the helper over 8.5 hours](https://raw.githubusercontent.com/StormAtronach/nirender-plugin/master/docs/img/memory-ram.png)

  System memory: after 8 hours, the game and the helper together used 3,029 MiB. Of this, the game used 1,021 MiB,
  and the helper used 2,008 MiB without its video memory. At the end, after 8.5 hours, the two used 3,093 MiB. Our
  target is 4 GB (4,096 MiB) for the two together, so that a PC with 8 GB of RAM has enough.

  ![Video memory of the helper over 8.5 hours](https://raw.githubusercontent.com/StormAtronach/nirender-plugin/master/docs/img/memory-gpu.png)

  Video memory: the helper used at most 4,358 MiB, from hour 7 to the end. The driver gave this card a budget of
  11,175 MiB.

  ![Address space of the game over 8.5 hours](https://raw.githubusercontent.com/StormAtronach/nirender-plugin/master/docs/img/memory-address.png)

  Address space: the game is a 32-bit program. The Large Address Aware flag of the Morrowind Code Patch lets it use
  4 GB of addresses. Without the flag, it can use 2 GB. Our working limit is 3,712 MiB: 4 GB less a reserve of
  384 MiB. The game used 1,416 MiB after 8 hours and 1,438 MiB at the end.

  On a card with 2 GB of video memory, a long session can need more video memory than the card has. Then the frame
  rate can drop. If the game becomes slower after some hours of play, save, quit and start the game again. We are
  working on this.

The release notes have the full list.

## Help

- To change the settings, see [Settings you can change](docs/INSTALL.md#settings-you-can-change).
- When the renderer fails, the game saves an autosave first and starts a new renderer. After the fourth failure in a
  row, a message box says what happened, and the game closes. See
  [If the game or the renderer fails](docs/TROUBLESHOOTING.md#if-the-game-or-the-renderer-fails).
- To play without Numidium, see [Turn Numidium off and on again](docs/TROUBLESHOOTING.md#turn-numidium-off-and-on-again).
- To report a problem, see [Report a problem](docs/TROUBLESHOOTING.md#report-a-problem).

<!-- CREDITS: a "## Credits" heading and the owner's line (open with the owner; the proposal is with the
Coordinator). -->

## License

Copyright (c) 2026 Storm Atronach. GNU General Public License, version 2. The text is in `LICENSE` on GitHub, at
<https://github.com/StormAtronach/nirender-plugin/blob/master/LICENSE>, and in `COPYING-GPL-2.0.txt` in the archive.
The versions up to 0.8.5 are under the MIT license.
