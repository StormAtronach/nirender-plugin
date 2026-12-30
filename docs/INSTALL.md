# Install Numidium

The quick install with Mod Organizer 2 and Root Builder is in [the main page](../README.md#install-and-first-start).
This guide has the other ways to install, the details, the settings, the upgrade and the uninstall.
[The help page](TROUBLESHOOTING.md) has the failures and the bug report.

## Before the steps

### Root Builder

Root Builder is an add-on for Mod Organizer 2. When Mod Organizer 2 starts a program, Root Builder copies each
mod's `Root` folder into the Morrowind folder. When the program closes, Root Builder removes the files again. Get
Root Builder from its [Nexus Mods page](https://www.nexusmods.com/skyrimspecialedition/mods/31720). The page is in
the Skyrim Special Edition section, but Root Builder also works with Morrowind.

Root Builder is optional. Mod Organizer 2 alone gives the game only `Data Files`. Without Root Builder, you put the
game-folder files into the Morrowind folder yourself.

### What is in the archive

The main archive is the whole of Numidium. It replaces your MGE XE. Install the whole archive,
because the renderer plugin (`akulakhan.dll`) and `numidium.exe` must come from the same archive. Its files go into
two places.

The Morrowind folder, the one with `Morrowind.exe`, gets:

- the five game-folder files: `d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe` and `MWSE.dll`;
- the `mge3` folder;
- the readme and license files, `SOURCES.txt`, `THIRD-PARTY-NOTICES.txt`, `MANIFEST.txt` (the list of the archive's
  files), the `nirender docs` folder and the `Numidium docs` folder (the docs of Numidium and the shader packs). The
  game does not need them. An install without a mod manager puts them into the Morrowind folder with the rest. The
  Mod Organizer 2 steps leave them out.

`Data Files` gets:

- the shaders of Numidium: `shaders\core`, `shaders\XEshaders` and `shaders\core-mods`;
- the textures of Numidium, `textures\MGE`;
- the meshes of Numidium: the `_dist.nif` files in `meshes\x`, `meshes\f` and `meshes\i`;
- `XE Sky Variations.esp`;
- the renderer plugin: `MWSE\lib\akulakhan.dll` and `MWSE\mods\nirender`;
- the in-game settings menu of Numidium, `MWSE\mods\MGE XE Options`;
- True Water: `MWSE\lib\watervolumes.dll`, `MWSE\mods\waterVolumes`, the `meshes\wv`, `meshes\wvs`, `meshes\wvm`
  and `meshes\wvb` folders, and `Water Volumes Kit.esm`. True Water's own readme is in the archive.

### An old MGE XE in the Morrowind folder

The new files have the same names as the old ones. Before you install:

1. Copy the old `d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe` and `mge3` folder to a safe place.
2. Delete them from the Morrowind folder. Then only the new files are used.

We have not tested an old MGE XE in the Morrowind folder together with Root Builder. To go back to the old MGE XE,
see [Uninstall](#uninstall).

## Install with Mod Organizer 2, without Root Builder

1. Download the main archive from the
   [release page](https://github.com/StormAtronach/nirender-plugin/releases/latest).
2. Make a copy of your own `MWSE.dll`. It is in the Morrowind folder. Keep the copy outside the game and the mods.
3. If your old MGE XE is a mod, untick it in the mod list. If it is in the Morrowind folder, see
   [An old MGE XE in the Morrowind folder](#an-old-mge-xe-in-the-morrowind-folder) first.
4. Unpack the main archive into a new folder.
5. Copy the five game-folder files (`d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe` and `MWSE.dll`) and
   the `mge3` folder into the Morrowind folder. Replace the old files when Windows asks.
6. In Mod Organizer 2, right-click the mod list, select "Create empty mod", and give the mod a name. Then
   right-click the new mod and select "Open in Explorer". Put the contents of the archive's `Data Files` folder
   into it.
7. Check that the mod has the renderer plugin. See [Check the install](#check-the-install).
8. Tick the mod. Your MWSE is in the Morrowind folder, so the order does not matter for `MWSE.dll`.
9. Leave `Water Volumes Kit.esm` off in the list of content files (`.esp` and `.esm`), unless another content file
   needs it. True Water itself does not need it.
10. Add `MGEXEgui.exe` as an executable in Mod Organizer 2. Take the file in the Morrowind folder.
11. Do steps 10 to 14 of [Install and first start](../README.md#install-and-first-start).

## Install without a mod manager

1. Download the main archive from the
   [release page](https://github.com/StormAtronach/nirender-plugin/releases/latest).
2. Make a copy of your own `MWSE.dll`. It is in the Morrowind folder. Keep the copy outside the game.
3. If you have an old MGE XE, see [An old MGE XE in the Morrowind folder](#an-old-mge-xe-in-the-morrowind-folder)
   first.
4. Extract the whole archive into the Morrowind folder. Replace the old files when Windows asks.
5. Check that `Data Files` has the renderer plugin. See [Check the install](#check-the-install).
6. In the Data Files list of the Morrowind Launcher, leave `Water Volumes Kit.esm` off, unless another content file
   needs it.
7. Start `MGEXEgui.exe` from the Morrowind folder. It opens on the Distant land page. Pick your grass if
   you use any, then click "Generate". Do this one time, before the first start of the game.
8. On the Settings page, set the resolution and the monitor. See
   [On the Settings page](#on-the-settings-page-of-mgexeguiexe).
9. Click "Save" in the bar at the bottom, then close `MGEXEgui.exe`. See [Save the settings](#save-the-settings).
10. Start `Morrowind.exe` from the Morrowind folder.
11. To check that the new renderer is in use, close the game and start `MGEXEgui.exe` again. On the
    Game and help page, "Fix a problem" shows "Last start: Numidium (wgpu)" and the time of that start.

## Check the install

The mod (or `Data Files`, without a mod manager) must have the renderer plugin, `MWSE\lib\akulakhan.dll`. Without
it, the game runs without the new renderer, and a message box says so. `MWSE.log` then has the line
`[nirender] akulakhan.dll not loaded. If you use a mod manager, check that it did not leave .dll files out.`

`MWSE\lib\watervolumes.dll` is the DLL of True Water. The renderer does not need it.

## Shader packs

The folder `Numidium docs\ports` of the archive has 26 shader packs. They are optional. A pack holds
the `.wgsl` files that port the shaders of one mod. Most packs port post shaders. Eight packs give a water, sky,
grass or caustics shader: two water shader packs, two Watch the Skies packs, one grass pack, two True Water packs
and zesterer's shader ports (the light under the water and the water line). Four of these eight give no post
shader.

- Install each pack as its own mod, below the mod that it is for, and below Numidium.
- Use only one water pack and only one Watch the Skies pack.
- `Numidium docs\ports\README.md` names the mod for each pack.
- Without its pack, that mod's post shader stays off on the new renderer. For example, Eternal Shine gives no glow
  without "Eternal Shine - wgpu shaders". A mod's shader with the name of a Numidium shader is different: without a
  pack, Numidium's own shader of that name runs. These names are Sunshafts, Eye Adaptation (HDR) and
  Underwater Effects. Without "Enhanced Water Shader - wgpu shaders", Enhanced Water Shader 2.2
  gives the built-in water.

## The first start: the details

### Save the settings

- "Generate" saves the settings of the generator, and then makes the distant land.
- "Save" in the bar at the bottom saves your changes. The bar names the ones that are not saved yet, and "Undo"
  goes back to your last save. If you close the window with changes, it asks you first.
- Close the game before you save. `MGEXEgui.exe` cannot save while the game runs.
- The game's own settings go into `Morrowind.ini`: Resolution, Refresh rate, Window, Monitor and FPS
  limiter on the Settings page, and Morrowind's options and lights in "Camera and game options" on the Game and help
  page. All other settings go into `mgeXE.toml`.
- A new `mgeXE.toml` has every setting. It starts with the settings that we test with:
  - the distant land and the distant statics on;
  - the draw distance 7 cells;
  - per-pixel lighting on;
  - the post shaders SSAO S_A, Sunshafts and Bloom.
- An existing `mgeXE.toml` keeps your values. If it has no shader chain, it gets this chain.

### The distant land

After the first time, the game makes the distant land again by itself at the start, when it is out of date. This
happens when the load order, the generator's settings or the version of the data change. That start can take some
minutes. The checkbox for this is
"Automatically rebuild outdated distant land at game startup." in the advanced options of the Distant land page. It is on in a new
`mgeXE.toml`. With an older file, tick it, or generate again in `MGEXEgui.exe` after you change your mods.

### The signs that the new renderer is in use

- "Fix a problem" on the Game and help page of `MGEXEgui.exe` shows "Last start: Numidium (wgpu)" and the time of
  the last start.
- `mgeXE.log` has the line `>> Using the wgpu renderer: no Direct3D device`.
- `MWSE.log` has a line `[nirender] ... mode live`.
- The file `nirender-host.log` is there.

[Where your files are](#where-your-files-are) says where these files are.

### The graphics API in use

Open `nirender-host.log`. Find the line that starts with `adapter:`. It names the graphics card and the API,
`Vulkan` or `Dx12` (Direct3D 12). The line has the form `adapter: <card> (Dx12, driver <driver version>)`.

## Settings you can change

### On the Settings page of MGEXEgui.exe

- **Window.** The choices are Borderless, Fullscreen and With a frame. A fullscreen game is a borderless window on
  its own monitor. Alt-Tab leaves it and comes back. A fullscreen game that is not the foreground window waits
  until you click it or Alt-Tab to it. With a game resolution below the monitor's, the renderer scales the picture
  to the whole monitor and keeps its aspect. Where the two aspects differ, black bars fill the rest.
- **Borderless.** The window has no frame. It has the size of the resolution, and it goes
  on the Monitor at the place that "Window location" sets. It fills the monitor only at the monitor's own
  resolution. It is on in a new install.
- **Window location.** A grid of 9 arrow buttons. It puts the window at a corner, at the middle
  of an edge, or at the centre of the monitor.
- **Monitor.** This is the monitor for the game. Fullscreen covers it, and the borderless window goes on it. A
  window with a border is not moved to it.
- **Resolution.** This is the size of the picture or the window. You can also change the size of the window and
  the game's resolution during play. The picture scales into the window.
- **VSync.** Off does not cap the frame rate. In the new renderer, On, x2, x3 and x4 all cap the frame rate at
  the screen's refresh rate. It is off in a new install.

- **Per-pixel lighting shader.** This gives per-pixel lighting instead of per-vertex lighting. It is on in a new
  install.

### In mgeXE.toml, below [runtime]

Edit `mgeXE.toml` only when the game and `MGEXEgui.exe` are closed. [Where your files are](#where-your-files-are)
says which file to edit.

- The new renderer is on by default. You do not have to set anything.
- `renderer_backend` chooses the graphics API that the renderer tries first. The values are `"auto"` (the default),
  `"vulkan"` and `"dx12"`. If the first API fails, the renderer tries the other one. With `"auto"`, it tries Vulkan
  first. [The graphics API in use](#the-graphics-api-in-use) says how to see the API in use. The key is already in
  the file. To try Direct3D 12 first, change its value:

  ```toml
  [runtime]
  renderer_backend = "dx12"
  ```
- An old `mgeXE.toml` can have `renderer_wgpu = false`. This build ignores it, so it does not turn the renderer
  off. `mgeXE.log` has a warning about the unknown key. Numidium removes the key when it saves the file.
- `disabled` turns all of Numidium off. Change it only with the checkbox "Disable Numidium in-game" of `MGEXEgui.exe`,
  not by hand. See [Turn Numidium off and on again](TROUBLESHOOTING.md#turn-numidium-off-and-on-again).

### In the game

Open the Mod Configuration Menu (MCM) and select "Numidium". Its pages have the distances, the fog, the weather, the
water, the light and the effects. You see each change at once.

- The Effects page has the shader list. Click a shader's name to switch it on or off.
- "Parameters" opens a shader's values. A change shows at once. Some shaders, such as Eternal Shine and Point Glow,
  keep their settings in the file `<shader name>.values.toml` beside the shader, and the settings come back at the
  next start. Under Mod Organizer 2, the file is in its overwrite folder. The other values are not saved, and
  "Keep" does not save them either. The "(renderer)" rows open the renderer's own settings for water, lights,
  statics, shadow and grass. These are not saved either.
- "Keep" writes the menu's changes into `mgeXE.toml`. "Undo" puts back the values from before.

Point Glow (in the pack "zesterer's shader ports - wgpu shaders") draws its halo at the light's position in the mesh.
In some lamp meshes, that position is about 26 to 30 units above the flame, so the halo is not on the flame. Improved
Lights for All Shaders (ILFAS, Nexus Mods 51463, version 1.3, meshes only) moves the light positions to the flames. In
our test with ILFAS, each flame was at most 1.7 units from its light position. If you use other mods that replace
light meshes, let ILFAS overwrite them.

## Where your files are

The game and `MGEXEgui.exe` write these files into the Morrowind folder, next to `Morrowind.exe`. With Root
Builder, the files move when the program closes.

| File | Without Root Builder | With Root Builder, after the program closes |
| --- | --- | --- |
| `mgeXE.toml`, the settings file | the Morrowind folder | the `Root` folder of Overwrite, or the `Root` folder of the mod that you moved it into |
| `mgeXE.log`, `MWSE.log`, `nirender-host.log` | the Morrowind folder | the `Root` folder of Overwrite |
| `mgeXE-shaders.txt`, the result of each post shader | the Morrowind folder | the `Root` folder of Overwrite |
| `mgeXE-last-start.toml`, the last start that "Fix a problem" shows | the Morrowind folder | the `Root` folder of Overwrite |
| `MWSE_MiniDump.dmp`, `numidium.dmp` (after a crash) | the Morrowind folder | the `Root` folder of Overwrite |
| The `nirender-captures` folder (F11 captures) | the Morrowind folder | the `Root` folder of Overwrite |

With Root Builder, the files are in the Morrowind folder only while the game or `MGEXEgui.exe` runs. When the
program closes, Root Builder does two things:

- A file that came from a mod's `Root` folder goes back to that folder, with your changes.
- A new file goes into the `Root` folder of Overwrite. Overwrite is the last entry in your Mod Organizer 2 mod list.
  It holds the files that the game and its tools make. To open it, right-click it and select "Open in Explorer".

Edit `mgeXE.toml` where it is, when the game and `MGEXEgui.exe` are closed. At the next start, Root Builder copies
it into the Morrowind folder.

The saves (`.ess` files) are in the `Saves` folder of the Morrowind folder. If a Mod Organizer 2 profile keeps its
own saves, they are in the `saves` folder of the profile. The profiles are in the `profiles` folder of Mod
Organizer 2.

## Upgrade

### From an earlier test build

- From v0.2.11 or later, with Mod Organizer 2: delete the content of the mod. Then put the new files in as you did at
  the install. With Root Builder, that is step 5 of [Install and first start](../README.md#install-and-first-start).
  Without Root Builder, it is steps 5 and 6 of
  [Install with Mod Organizer 2, without Root Builder](#install-with-mod-organizer-2-without-root-builder).
- From v0.2.11 or later, without a mod manager: extract the whole archive over the old files.
- If you put the files into the Morrowind folder yourself, delete `MGE XE Renderer Readme.md` there. The
  renderer's player text is now in the `nirender docs` folder.
- From a build before v0.2.11: the plugin and the renderer had other names. Also delete `MWSE\lib\nirender.dll`
  and `mgeHost64.exe` from the mod or from the Morrowind folder.
- From a build before v0.9.0: three readme files and a folder had other names. You can delete `MGE XE Readme.md`,
  `MGE XE Renderer Reference.md`, `MGE XE Post Shaders Readme.md` and the folder `MGE XE docs` from the Morrowind
  folder.
- Read the release notes of the new build. They say when to make the distant land again, when a setting changed,
  and whether `MWSE.dll` changed. Your `mgeXE.toml` keeps its values.

### From MGE XE 0.19 or an older MGE XE G7

See "Upgrading from MGE XE" in `Numidium Readme.md` in the archive, or in
[the MGE XE G7 readme on GitHub](https://github.com/StormAtronach/MGE-XE-G7/blob/feature/wgpu-renderer/README.md).
This build does not need the `d3d9.dll` (DXVK) of older MGE XE G7 releases.

## Uninstall

### With Mod Organizer 2

1. Remove the mod in Mod Organizer 2. Without Root Builder, also delete these from the Morrowind folder:
   - the five game-folder files and `mge3\MGE XE Default Statics Classifiers.toml`;
   - the readme and license files, `SOURCES.txt`, `THIRD-PARTY-NOTICES.txt`, `MANIFEST.txt`, the `nirender docs`
     folder and the `Numidium docs` folder, if you copied them there.
2. If your MWSE is a mod, its `MWSE.dll` is used again. If your `MWSE.dll` was in the Morrowind folder, put your
   copy back.
3. If your old MGE XE is a mod, tick it again. If it was in the Morrowind folder, put back the old files that you
   copied before the install.
4. The folders in [Where your files are](#where-your-files-are) can still hold `mgeXE.toml`, the logs and the
   captures.

### Without a mod manager

1. From the Morrowind folder, delete:
   - `d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe` and `mgeXE.toml`;
   - `mge3\MGE XE Default Statics Classifiers.toml`;
   - the readme and license files of the archive, `SOURCES.txt`, `THIRD-PARTY-NOTICES.txt` and `MANIFEST.txt`, also
     `Numidium Renderer Reference.md` (in older builds, the names of the readme files start with `MGE XE`);
   - the `nirender docs` folder and the `Numidium docs` folder (`MGE XE docs` in older builds);
   - the logs `mgeXE.log` and `nirender-host.log`, each with its `.1` file, the log of the run before;
   - `nirender.log` (from an older build), `mgeXE-shaders.txt`, `mgeXE-last-start.toml` and the
     `nirender-captures` folder.
2. `MWSE.dll`: put your copy back, or run `MWSE-Update.exe` to get the public MWSE back.
3. From `Data Files`, delete:
   - `MWSE\lib\akulakhan.dll`, `MWSE\mods\nirender`, and `MWSE\config\nirender.json` if it is there;
   - `MWSE\mods\MGE XE Options`;
   - the archive's files in `shaders\core`, `shaders\XEshaders` and `shaders\core-mods` (keep shader mods of your
     own);
   - `textures\MGE`, and the `_dist.nif` meshes of `meshes\x`, `meshes\f` and `meshes\i`;
   - `XE Sky Variations.esp` and the generated `distantland` folder;
   - True Water: `MWSE\lib\watervolumes.dll`, `MWSE\mods\waterVolumes`, the `meshes\wv`, `meshes\wvs`,
     `meshes\wvm` and `meshes\wvb` folders, and `Water Volumes Kit.esm`.
4. If you had an old MGE XE, put back the old files that you copied before the install.

## Check the download

This is optional. The release has the checksum of the archive in a file whose name ends in `.sha256`. A signed
release also has the signatures, in the files whose names end in `.sig`. The release notes say how to use them.
