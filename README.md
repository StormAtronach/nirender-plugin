# nirender

nirender is a new renderer for The Elder Scrolls III: Morrowind. It comes inside a test build of MGE XE G7.
The game and its scripts stay the same, and most mods work as before. The drawing of the picture changes.

For developers: `DEVELOPERS.md`.

**State:** in test. The last test build is
[v0.5.0](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0), a pre-release (MGE XE G7 0.21.0
with nirender 0.5.0). Its release notes list the changes, the known issues and the checks to do by hand.

## Words used on this page

| Word | Meaning |
| --- | --- |
| Renderer | The part that draws the picture of the game. |
| MGE XE | Morrowind Graphics Extender XE: distant land, shaders and more for Morrowind. |
| MGE XE G7 | A newer version of MGE XE. This build is our fork of it, with the new renderer. |
| MGEXEgui | `MGEXEgui.exe`, the settings program of MGE XE. |
| Vulkan, Direct3D 12 | Two ways to talk to the graphics card. The renderer can use either. |
| wgpu | The graphics library of the renderer. It uses Vulkan or Direct3D 12. |
| Distant land, distant statics | The land and the objects past the game's normal view range. MGEXEgui makes their files. |
| Post shader | An effect on the whole picture, for example bloom or sun rays. |
| True Water | A mod for water at any place and height: a pond on a hill, a river, a pool in a cellar. It comes with this build. |
| Water Volumes Kit | `Water Volumes Kit.esm`: the water pieces of True Water, for mod makers. |
| MSOC | An occlusion culling mod for MWSE. It does not work with this renderer. |

## What you need

- Morrowind with MWSE and the Morrowind Code Patch.
- 64-bit Windows 10 or 11.
- A graphics card with a current driver for Vulkan or Direct3D 12.
- Mod Organizer 2. The steps below use it.
- The `MWSE.dll` of the release archive. The public MWSE does not have the parts that the renderer uses. With the
  public `MWSE.dll`, the game runs without the new renderer, and a box says why.

If your graphics card cannot run the renderer, a box says so at the start. When you close the box, the game closes.

## What it can do

| Feature | What you see |
| --- | --- |
| Distant land and distant statics | The land and the buildings far past the normal view range. |
| Grass | MGE XE's grass. |
| Water | Reflections of the land, the near objects and the sky. |
| Water volumes | The ponds and rivers of True Water. |
| Sun shadows | Shadows of the sun, up to the game's normal view range. |
| Sky | The game's sky, with the sun, the moons and the weathers. |
| Per-pixel lighting | Light for each pixel of a surface. |
| Post shaders | MGE XE's effects, and 25 packs for the shaders of other mods. |
| Far from the world's centre | No shimmer of objects in province mods far from the centre. |
| Vulkan or Direct3D 12 | One setting, `renderer_backend`. |
| A lost graphics device (the graphics driver resets or crashes) | An autosave before the game closes. A crash of the game itself gives no autosave. See "If the game crashes or the driver resets". |
| Picture capture for bug reports | F11 writes a capture file of the frame. |

## Where your files are

The game and MGEXEgui write `mgeXE.toml`, `mgeXE.log`, `MWSE.log`, `nirender-host.log`, the crash dumps and the
folder `nirender-captures` into the Morrowind folder (the folder with `Morrowind.exe`). MGEXEgui writes
`mgeXE.toml` the first time that it saves, for example at "Save & Generate..." in "The first start". A new
`mgeXE.toml` has every key, also `renderer_backend` and `disabled` in the section `[runtime]`.

- Without Root Builder: they stay in the Morrowind folder.
- With Root Builder: after the game or MGEXEgui has closed, they are in `overwrite\Root`. In Mod Organizer 2,
  "Overwrite" is the last entry of the mod list. Right-click it and select "Open in Explorer". Root Builder copies
  them back into the Morrowind folder at the next start, so an edit there is used.

Edit `mgeXE.toml` only when the game and MGEXEgui are closed.

## Install with Mod Organizer 2

The archive is a whole MGE XE G7, and it replaces your MGE XE. At its top level it has `Data Files`, five files
for the Morrowind folder (`d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe`, `MWSE.dll`), the folder
`mge3`, and the readme and license files. The readme and license files are for you to read; the game does not need
them. `MGE XE Renderer Readme.md` has each step in full, and the install without a mod manager.

Root Builder is a plugin of Mod Organizer 2, from Nexus Mods. It copies the folder `Root` of a mod into the
Morrowind folder when the game starts, and takes the files out after the game.

1. From the [release page](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0), download:
   - the main archive, `MGE-XE-G7-v0.21.0-nirender-v0.5.0.7z`: MGE XE G7, the renderer, the MGE XE options mod
     (the settings menu in the game), `MWSE.dll` and True Water, all in one mod;
   - optional: `MGE-XE-G7-v0.21.0-nirender-v0.5.0-wgpu-shader-packs.7z`, 25 packs of shaders of other mods.
2. Find your own `MWSE.dll`: in the folder `Root` of your MWSE mod (with Root Builder), or in the Morrowind
   folder. Copy it to a safe place outside the game and the mods. The archive's `MWSE.dll` replaces it.
3. Your old MGE XE:
   - as a mod: untick it in the mod list;
   - in the Morrowind folder: the new files have the same names (`d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`,
     `mge3`). Copy the old files to a safe place first. Without Root Builder, overwrite them in step 5. With Root
     Builder, we have not tested this case.
4. Unpack the main archive into a new folder. In Mod Organizer 2, right-click the mod list, select "Create empty
   mod", and give it a name. Right-click the new mod and select "Open in Explorer".
5. Put the files into the mod:
   - With Root Builder: make a folder `Root` in the mod. Put the five files and the folder `mge3` into it. Put the
     content of `Data Files` into the mod's main folder, next to `Root`.
   - Without Root Builder: copy the five files and the folder `mge3` into the Morrowind folder, and overwrite when
     asked. Put the content of `Data Files` into the mod's main folder.
6. Check that the mod has `MWSE\lib\akulakhan.dll` and `MWSE\lib\watervolumes.dll`. Without them, the game runs
   without the renderer, and a box says so.
7. Tick the mod. Put it below your MWSE mod in the mod list, so that its `MWSE.dll` wins. If your MWSE is in the
   Morrowind folder and not a mod, the order does not matter for `MWSE.dll`.
8. Enable `Water Volumes Kit.esm` in the plugin list only when a mod needs it as a master. True Water itself does
   not need it.
9. Shader packs (optional): install each pack as a mod of its own, below the mod that it is for. Use one water pack
   only, and one pack of Watch the Skies only. The `README.md` of the packs archive names the mod of each pack.
   Without its pack, the post shader of a mod is off on the new renderer.
10. Add `MGEXEgui.exe` as an executable in Mod Organizer 2. With Root Builder, take the file in the folder `Root` of
    the mod.
11. Do not run `MWSE-Update.exe` with this build. It puts the public `MWSE.dll` back, and the renderer turns off.
12. Now do "The first start" below. Always start MGEXEgui and the game (the executable `Morrowind.exe`) from Mod
    Organizer 2.

## The first start

1. Start MGEXEgui from Mod Organizer 2.
2. On the Graphics tab, set the resolution and the monitor.
3. On the Distant Land tab, click "Distant land generator...", then "Save & Generate...". Do this one time, before
   the first start of the game.
4. Start `Morrowind.exe` from Mod Organizer 2.
   - After that, the game makes the distant land again by itself when your load order changes. That start can take
     some minutes. The checkbox is "Automatically rebuild outdated distant land at game startup." on the Distant
     Land tab. It is on in a new install.
5. To check that the new renderer is in use, close the game, then look in the folder of "Where your files are":
   `mgeXE.log` has the line `>> Using the wgpu renderer: no Direct3D device` (the same with Vulkan and with
   Direct3D 12), and `nirender-host.log` is there.

## Settings you can change

### In MGEXEgui, the Graphics tab

| Setting | What it does |
| --- | --- |
| Windowed mode | Off: fullscreen. On: the game runs in a window. |
| Borderless | With Windowed mode on: a window with no border that fills the monitor. On in a new install. |
| Monitor | The monitor of the game. Fullscreen covers it, and the borderless window goes on it. A window with a border is not moved to it. |
| Resolution | The size of the picture or the window. |
| VSync | Off: the frame rate is not capped. On, x2, x3 and x4 do the same in the new renderer: the frame rate is capped at the refresh rate of the screen. Off in a new install. |

### In MGEXEgui, the Distant Land tab

| Setting | What it does |
| --- | --- |
| Per-pixel lighting shader | Lights each pixel, not each corner of a surface. On in a new install. |

### In mgeXE.toml, the section [runtime]

| Key | Values | What it does |
| --- | --- | --- |
| renderer_backend | "auto" (default), "vulkan", "dx12" | The graphics API. "auto" tries Vulkan first, then Direct3D 12. `nirender-host.log` names the API in use. |
| disabled | false (default), true | true turns all of MGE XE off. See "Turn MGE XE off". |

- A window capture of the game (OBS) needs `renderer_backend = "dx12"`.
- An old `mgeXE.toml` can have `renderer_wgpu = false`. This build ignores it. It does not turn the renderer off.

### In the game

Open the mod configuration menu, then "MGE XE", then "Open settings window".

- The Rendering page has the shader list. Click a shader's name to switch it on or off.
- "Parameters" opens the numbers of a shader. A change shows at once, and it is not saved. The rows
  "(renderer)" open the renderer's own numbers: water, lights, statics, shadow and grass.
- "Save" writes the menu's settings into `mgeXE.toml`.

## Turn MGE XE off

This turns off the new renderer and all of MGE XE: no distant land and no MGE XE graphics.

1. Close the game.
2. In `mgeXE.toml`, below `[runtime]`, change `disabled = false` to `disabled = true`.

## Uninstall

1. Remove the mod in Mod Organizer 2. Without Root Builder, also delete the five files and the folder `mge3` of
   install step 5 from the Morrowind folder.
2. `MWSE.dll`: if your MWSE is a mod, its `MWSE.dll` is used again. If your `MWSE.dll` was in the Morrowind folder,
   put your copy back.
3. Your old MGE XE: as a mod, tick it again. In the Morrowind folder, put the old files of install step 3 back.
4. Look in the folder of "Where your files are": it can still hold `mgeXE.toml`, the logs and the captures.

"Uninstall" in `MGE XE Renderer Readme.md` lists every file.

## Known issues

- The renderer needs the `MWSE.dll` of the archive.
- The sun shadow ends at the game's normal view range. The distant land and the distant statics take no sun
  shadow yet.
- After a door, a travel, Recall or coc, the distant statics can show as they arrive, because the move does not
  wait for them.
- The game can crash or hang at its close, after play has ended. This does not change play.
- The new renderer does not support MSOC, the occlusion culling mod for MWSE. Switch MSOC off.
- **Memory use grows in long sessions.** The longer you play, and the more new land you visit, the more system
  memory and video memory the game uses. In our 8-hour test the game and the renderer together used about 2.7 GB of
  system memory, and the renderer used about 4.3 GB of video memory. The game did not crash. On a card with 2 GB of
  video memory, a long session can need more video memory than the card has. Then the frame rate can drop. If the
  game becomes slower after some hours of play, save, quit and start the game again. We are working on this.

The release notes have the full list.

## Safety tests

| Test | Result | What it means for you |
| --- | --- | --- |
| One 8-hour game session | PASS | No crash. About 2.7 GB of system memory and 4.3 GB of video memory (see "Known issues"). |
| A lost graphics device during a game load, on Vulkan and on Direct3D 12 | PASS | You get an autosave at the place where you were. Your other saves stay as they were. |
| Direct3D 12 in a window: game loads, weapons, spells, a torch, the menus, under water, snow | PASS | Direct3D 12 drew these with no graphics errors, and your saves stayed as they were. |

Not done yet: the Direct3D 12 tests in fullscreen.

Every change to the code passes automatic tests and picture comparisons before it goes in.

## If the game crashes or the driver resets

- When the graphics driver resets or crashes during play (a lost graphics device), the game saves an autosave,
  shows a box and closes. Load that autosave to go on.
- A crash of the game itself gives no autosave. Load your last save.
- After a crash, copy `MWSE_MiniDump.dmp` before you start the game again. The next start deletes it.
- Then report the problem (below).

## Report a problem

You need a GitHub account. Read the known issues in the release notes first. Then use the bug report form of the
[issues](https://github.com/StormAtronach/nirender-plugin/issues) of this repo. Name the archive that you installed.

Attach (see "Where your files are"):

1. `mgeXE.log`, `MWSE.log` and `nirender-host.log`.
2. After a crash: `MWSE_MiniDump.dmp`, and `numidium.dmp` if it is there.
3. Your `mgeXE.toml` and a save (`.ess`), in a zip. GitHub does not take those file types as they are.
4. For a wrong picture: press F11 at the place. The renderer writes a capture file into the folder
   `nirender-captures`. Zip it and attach it, or put it on a file host and paste the link.

## Check the download (optional)

The release has `MGE-XE-G7-v0.21.0-nirender-v0.5.0-verify.zip` with a checksum and a signature for each archive.
The release notes say how to use them.

## License

MIT (`LICENSE`).
