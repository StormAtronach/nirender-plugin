# nirender

nirender is a new renderer for The Elder Scrolls III: Morrowind. It comes inside a test build of our fork of MGE
XE G7. MGE XE G7 is a version of the Morrowind Graphics Extender (MGE XE). The game and its scripts stay the same,
and most mods work as before.

<!-- OWNER INTRO: why the renderer exists, in the owner's words (open with the owner). -->
<!-- R1 FRAME TIME: one measured result, after R1 closes (open with the Coordinator). -->

This is a test build. The latest one is
[v0.5.0](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0), a pre-release with MGE XE G7 0.21.0
and nirender 0.5.0. Its release notes list the changes, the known issues and the checks to do by hand.

Developers, see `DEVELOPERS.md`.

## What you need

- Morrowind with MWSE 2.1 and the Morrowind Code Patch 2.5 beta 19 or later. Install MWSE first. This build
  replaces only its `MWSE.dll`.
- 64-bit Windows 10 or 11.
- A graphics card with a current driver for Vulkan or Direct3D 12. The renderer uses one of the two through
  wgpu, a graphics library.
- The archive's own `MWSE.dll`. The public MWSE does not have the parts that the renderer uses. With the public
  `MWSE.dll`, the game runs without the new renderer, and a message box says why.

If your graphics card cannot run the renderer, a message box says so at the start. When you close it, the game
closes.

## What it can do

- Distant land and distant statics: the land and the buildings far past the normal view range.
- MGE XE's grass, water reflections and sun shadows. The sun shadows reach to the normal view range.
- The ponds and rivers of True Water, which comes with this build.
- The game's sky, with the sun, the moons and the weathers.
- Per-pixel lighting.
- MGE XE's post shaders, the effects on the whole picture, such as bloom. 25 shader packs port other mods'
  shaders.
- No shimmer far from the world's centre, for example in province mods.
- Vulkan or Direct3D 12, with one setting.
- An autosave when the renderer fails, for example after a driver reset. See "If the game or the renderer fails".
- F11 picture captures for bug reports.

## Install with Mod Organizer 2

These steps use Mod Organizer 2. `MGE XE Renderer Readme.md` in the archive has the install without a mod
manager.

Root Builder is optional. The steps say what to do with it and without it. Get Root Builder from its
[Nexus Mods page](https://www.nexusmods.com/skyrimspecialedition/mods/31720). The page is in the Skyrim Special
Edition section, but the plugin also works with Morrowind.

This build is a complete MGE XE G7, and it replaces your MGE XE. Root Builder is a Mod Organizer 2 plugin from
Nexus Mods. When the game starts, it copies a mod's `Root` folder into the Morrowind folder. When the game closes,
it removes the files again. Without Root Builder, you put some files into the Morrowind folder yourself.

1. Download the main archive, `MGE-XE-G7-v0.21.0-nirender-v0.5.0.7z`, from the
   [release page](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0). It holds MGE XE G7, the
   new renderer, the in-game MGE XE settings menu, the archive's `MWSE.dll`, and True Water. True Water is a mod
   that puts water anywhere, for example a pond on a hill. The second archive, which ends in
   `-wgpu-shader-packs.7z`, is optional. It has 25 shader packs for other mods.
2. Make a copy of your own `MWSE.dll`. With Root Builder, it is in your MWSE mod's `Root` folder. Without Root
   Builder, it is in the Morrowind folder. Keep the copy outside the game and the mods.
3. If your old MGE XE is a mod, untick it in the mod list. If it is in the Morrowind folder, copy its `d3d8.dll`,
   `dinput8.dll`, `MGEXEgui.exe` and `mge3` folder to a safe place first. The new files have the same names. We
   have not tested an old MGE XE in the Morrowind folder together with Root Builder.
4. Unpack the main archive into a new folder. In Mod Organizer 2, right-click the mod list, select "Create empty
   mod", and give the mod a name. Then right-click the new mod and select "Open in Explorer".
5. Move the files into the new mod. The archive has a `Data Files` folder, the `mge3` folder, and five game-folder
   files: `d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe` and `MWSE.dll`. The game does not need the
   archive's readme and license files.
   - With Root Builder, make a `Root` folder in the mod. Put the five files and the `mge3` folder into it. Put the
     contents of `Data Files` into the mod's main folder, next to `Root`.
   - Without Root Builder, copy the five files and the `mge3` folder into the Morrowind folder. Replace the old
     files when Windows asks. Put the contents of `Data Files` into the mod's main folder.
6. Check that the mod has `MWSE\lib\akulakhan.dll` and `MWSE\lib\watervolumes.dll`. Without them, the game runs
   without the renderer, and a message box says so.
7. Tick the mod. Put it below your MWSE mod in the mod list, so that its `MWSE.dll` wins. If your MWSE is in the
   Morrowind folder and not a mod, the order does not matter for `MWSE.dll`.
8. Leave `Water Volumes Kit.esm` off in the plugin list, unless another plugin needs it. It holds True Water's
   water pieces for mod makers. True Water itself does not need it.
9. The shader packs are optional. Install each pack as its own mod, below the mod that it is for. Use only one
   water pack and only one Watch the Skies pack. The packs archive's `README.md` names the mod for each pack.
   Without its pack, that mod's post shader stays off on the new renderer.
10. Add `MGEXEgui.exe` as an executable in Mod Organizer 2. With Root Builder, take the file in the mod's `Root`
    folder.
11. `MWSE-Update.exe` puts the public `MWSE.dll` back and turns the renderer off, so do not run it with this build.
    If your Mod Organizer 2 runs `MWSE-Update.exe` before the game, remove that step.
12. Now do "The first start" below. Always start `MGEXEgui.exe` and the game (`Morrowind.exe`) from Mod Organizer 2.

## The first start

1. Start `MGEXEgui.exe` from Mod Organizer 2.
2. On the Graphics tab, set the resolution and the monitor.
3. On the Distant Land tab, click "Distant land generator...", then "Save & Generate...". Do this one time, before
   the first start of the game. This saves the generator's settings and makes the distant land.
4. Close `MGEXEgui.exe`. When it closes, it saves your other settings into `mgeXE.toml`. The "Save settings"
   button on the Config tab saves them too. A new `mgeXE.toml` has every setting, also the ones in "Settings you
   can change".
5. Start `Morrowind.exe` from Mod Organizer 2.
   - After that, the game makes the distant land again by itself when your load order changes. That start can take
     some minutes. The checkbox for this is "Automatically rebuild outdated distant land at game startup." on the
     Distant Land tab. It is on in a new install.
6. To check that the new renderer is in use, close the game and start `MGEXEgui.exe` again. The Graphics tab
   shows "Last start: wgpu" and the time of that start. Also, `mgeXE.log` (see "Where your files are" below) has
   the line `>> Using the wgpu renderer: no Direct3D device`.
7. To see the graphics API in use, open `nirender-host.log`. Find the line that starts with `adapter:`. It names
   the graphics card and the API: `Vulkan` or `Dx12` (Direct3D 12). The line has this form:
   `adapter: <card> (Dx12, driver <driver version>)`.

## Where your files are

The game writes its logs and crash dumps into the Morrowind folder, next to `Morrowind.exe`. The files are
`mgeXE.log`, `MWSE.log`, `nirender-host.log`, `MWSE_MiniDump.dmp` and `numidium.dmp`. Picture captures go into the
`nirender-captures` folder. `mgeXE.toml`, the settings file, is in the Morrowind folder too.

Without Root Builder, the files stay in the Morrowind folder. Edit `mgeXE.toml` there.

With Root Builder, the files are in the Morrowind folder only while the game or `MGEXEgui.exe` runs. When the
program closes, Root Builder does two things:

- A file that came from a mod's `Root` folder goes back to that folder, with your changes.
- A new file goes into the `Root` folder of Overwrite. Overwrite is the last entry in your Mod Organizer 2 mod list.
  It holds the files that the game and its tools make. To open it, right-click it and select "Open in Explorer".

So the first `mgeXE.toml` and the logs are in the `Root` folder of Overwrite. If you moved `mgeXE.toml` into a mod's
`Root` folder, it stays there. Edit `mgeXE.toml` where it is, when the game and `MGEXEgui.exe` are closed. At the
next start, Root Builder copies it into the Morrowind folder.

## Settings you can change

### On the Graphics tab of `MGEXEgui.exe`

- **Windowed mode.** Off gives fullscreen. On runs the game in a window.
- **Borderless.** With Windowed mode on, the window has no border and fills the monitor. It is on in a new
  install.
- **Monitor.** This is the monitor for the game. Fullscreen covers it, and the borderless window goes on it. A
  window with a border is not moved to it.
- **Resolution.** This is the size of the picture or the window.
- **VSync.** Off does not cap the frame rate. In the new renderer, On, x2, x3 and x4 all cap the frame rate at
  the screen's refresh rate. It is off in a new install.

### On the Distant Land tab of `MGEXEgui.exe`

- **Per-pixel lighting shader.** This gives per-pixel lighting instead of per-vertex lighting. It is on in a new
  install.

### In `mgeXE.toml`, below `[runtime]`

- `renderer_backend` chooses the graphics API that the renderer tries first: `"auto"` (the default), `"vulkan"`
  or `"dx12"`. If the first API fails, the renderer tries the other one. With `"auto"`, it tries Vulkan first.
  The `adapter:` line of `nirender-host.log` names the API in use (see step 7 of "The first start").
- `disabled = true` turns all of MGE XE off. See "Turn MGE XE off".
- An old `mgeXE.toml` can have `renderer_wgpu = false`. This build ignores it, so it does not turn the renderer
  off.

To record the game with a window capture in OBS, set `renderer_backend = "dx12"`. Then check the `adapter:` line:
if Direct3D 12 fails, the renderer uses Vulkan. We have not tested OBS with
the game in fullscreen. The Direct3D 12 tests in fullscreen are not done yet (see "Safety tests").

### In the game

Open the mod configuration menu, select "MGE XE", then "Open settings window".

- The Rendering page has the shader list. Click a shader's name to switch it on or off.
- "Parameters" opens a shader's settings. A change shows at once, and it is not saved. The "(renderer)" rows open
  the renderer's own settings for water, lights, statics, shadow and grass.
- "Save" writes the menu's settings into `mgeXE.toml`.

## Turn MGE XE off

This turns off the new renderer and all of MGE XE. You get no distant land and no MGE XE graphics.

1. Close the game.
2. Start `MGEXEgui.exe`. On the In-Game tab, tick "Disable MGE in-game". Then close `MGEXEgui.exe` to save it.
   Or, in `mgeXE.toml`, below `[runtime]`, change `disabled = false` to `disabled = true`.

To turn MGE XE on again, untick the box, or change the value back to `disabled = false`.

## Upgrade from an earlier test build

- From v0.2.11 or later: replace the content of the mod with the new archive. You need not delete a file.
- From a build before v0.2.11: also delete `MWSE\lib\nirender.dll` and `mgeHost64.exe` from the mod or from the
  Morrowind folder.
- Read the release notes of the new build. They say when to make the distant land again. Your `mgeXE.toml` keeps
  its values.

## Uninstall

1. Remove the mod in Mod Organizer 2. Without Root Builder, also delete the five files and the `mge3` folder of
   install step 5 from the Morrowind folder.
2. If your MWSE is a mod, its `MWSE.dll` is used again. If your `MWSE.dll` was in the Morrowind folder, put your
   copy back.
3. If your old MGE XE is a mod, tick it again. If it was in the Morrowind folder, put back the old files of install
   step 3.
4. The folder of "Where your files are" can still hold `mgeXE.toml`, the logs and the captures.

"Uninstall" in `MGE XE Renderer Readme.md` lists every file.

## Known issues

- The sun shadow ends at the normal view range. The distant land and the distant statics take no sun shadow yet.
- The distant statics can appear as they load after a move: a door, a silt strider or boat trip, Recall, or `coc`.
  The console command `coc` moves you to a cell. The move does not wait for the distant statics.
- The game can crash or hang when it closes, after play has ended. This does not change play.
- Old post shaders in `.fx` files do not run. The renderer runs only `.wgsl` shaders. It skips a shader without a
  `.wgsl` file, and `mgeXE.log` names it.
- The new renderer does not support MSOC, the occlusion culling mod for MWSE. Remove MSOC. If it is a mod in Mod
  Organizer 2, untick it. If you put its files into `Data Files` yourself, remove `MWSE\lib\msoc.dll` and the
  `MWSE\mods\msoc` folder.
- **Memory use grows in long sessions.** The longer you play, and the more new land you visit, the more system
  memory and video memory the game uses. In our 8-hour test the game and the renderer together used about 2.7 GB of
  system memory, and the renderer used about 4.3 GB of video memory. The game did not crash. On a card with 2 GB of
  video memory, a long session can need more video memory than the card has. Then the frame rate can drop. If the
  game becomes slower after some hours of play, save, quit and start the game again. We are working on this.

The release notes have the full list.

## Safety tests

- **One 8-hour game session: PASS.** The game did not crash. The memory use is in "Known issues".
- **A lost graphics device during a game load, on Vulkan and on Direct3D 12: PASS.** The autosave put the player
  back at the same place, and the other saves did not change.
- **Direct3D 12 in a window: PASS.** The test covered game loads, weapons, spells, a torch, the menus, the water
  and snow. Direct3D 12 drew them with no graphics errors, and the saves did not change.
- **Not done yet:** the Direct3D 12 tests in fullscreen.

Every code change passes automatic tests and picture comparisons before it goes in.

## If the game or the renderer fails

- The renderer draws in its own program, `numidium.exe`. That program can crash, hang, stop answering, or lose its
  graphics device, for example after a driver reset. Then the game saves first, as "MGE XE autosave" with the date
  and the time. A message box says what happened, and the game closes. Load that autosave to go on.
- If no save is possible, for example when no game is loaded, the message box says so.
- A crash of the game itself gives no autosave. Load your last save.
- After a crash, copy `MWSE_MiniDump.dmp` before you start the game again. Without Root Builder, the next start
  deletes it.
- With Root Builder, `MWSE_MiniDump.dmp` is in the `Root` folder of Overwrite after the game closes. From the code
  of MWSE and Root Builder, it stays there until a new crash replaces it. We have not tested this.
- Then report the problem (below).

## Report a problem

You need a GitHub account. First read the known issues in the release notes. Then use the bug report form on this
repository's [issues](https://github.com/StormAtronach/nirender-plugin/issues) page, and name the archive that you
installed.

Attach these files (see "Where your files are"):

1. `mgeXE.log`, `MWSE.log` and `nirender-host.log`.
2. After a crash, `MWSE_MiniDump.dmp`, and `numidium.dmp` if it is there.
3. Your `mgeXE.toml` and a save (`.ess`), in a zip. GitHub does not take those file types as they are. The saves
   are in the `Saves` folder of the Morrowind folder. A Mod Organizer 2 profile can keep its own saves. Then
   they are in the `saves` folder of the profile. The profiles are in the `profiles` folder of Mod Organizer 2.
4. For a wrong picture, press F11 at the place. The renderer writes a capture file into the `nirender-captures`
   folder. The file can be some hundred MB. Zip it and attach it. If it is too large, put it on a file host and
   paste the link.

## Check the download (optional)

The release has `MGE-XE-G7-v0.21.0-nirender-v0.5.0-verify.zip`, with a checksum and a signature for each archive.
The release notes say how to use them.

<!-- CREDITS: a "## Credits" heading and the owner's line (open with the owner; the proposal is with the
Coordinator). -->

## License

MIT (`LICENSE`).
