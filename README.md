# nirender

nirender is a new renderer for The Elder Scrolls III: Morrowind. It comes inside a test build of MGE XE G7.
The game, its scripts and its mods stay the same. A separate 64-bit program, `numidium.exe`, draws the picture
with Vulkan or Direct3D 12.

For developers: `DEVELOPERS.md`.

## The state

| | |
| --- | --- |
| State | In test. Each release is a test build for testers. |
| Last test build | [v0.5.0](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0), a pre-release |
| Versions in it | MGE XE G7 0.21.0 with nirender 0.5.0 |

The release notes of each build list its changes, its known issues and the checks to do by hand.

## What you need

- Morrowind with MWSE and the Morrowind Code Patch.
- 64-bit Windows 10 or 11.
- A graphics card with a current driver for Vulkan or Direct3D 12.
- Mod Organizer 2. The steps below use it.
- The `MWSE.dll` of the release archive. The public MWSE does not have the parts that the renderer uses. With the
  public `MWSE.dll`, the game runs on its own Direct3D 8, and a box says why.

If your graphics card cannot run the renderer, a box says so at the start. Then the game closes, and
`nirender-host.log` in the Morrowind folder has the details.

## Install with Mod Organizer 2

`MGE XE Renderer Readme.md` in the archive has each step in full. It also has the install without a mod manager.

1. From the [release page](https://github.com/StormAtronach/nirender-plugin/releases/tag/v0.5.0), download:
   - `MGE-XE-G7-v0.21.0-nirender-v0.5.0.7z`: MGE XE G7, the renderer, the MGE XE options mod, `MWSE.dll` and
     True Water.
   - `MGE-XE-G7-v0.21.0-nirender-v0.5.0-wgpu-shader-packs.7z` (optional): 25 packs of shaders of other mods, for
     the new renderer.
2. Make a copy of your own `MWSE.dll`. The archive's `MWSE.dll` replaces it.
3. Make one mod from the main archive, with all of its files. Mod Organizer 2 gives the game only `Data Files`, so
   put the files of the Morrowind folder in place in one of these two ways:
   - With the Root Builder plugin: put `d3d8.dll`, `dinput8.dll`, `MGEXEgui.exe`, `numidium.exe`, `MWSE.dll` and
     the folder `mge3` into a folder `Root` of the mod. Put the content of `Data Files` at the top of the mod.
   - Without Root Builder: copy those files into the Morrowind folder by hand. Make the mod of `Data Files` only.
4. Check that the mod has `MWSE\lib\akulakhan.dll` and `MWSE\lib\watervolumes.dll`. Without them, the game runs
   without the renderer, and a box says so.
5. In the plugin list, enable `Water Volumes Kit.esm` only when a mod needs it.
6. Shader packs: install each pack that you need as a mod of its own, after the mod that it is for. Install one
   water pack only, and one pack of Watch the Skies only. The `README.md` of the packs archive names the mod of
   each pack. Without its pack, the post shader of a mod is off on the new renderer.
7. Add `MGEXEgui.exe` as an executable in Mod Organizer 2. Always start it from there.
8. Do not run `MWSE-Update.exe` with this build. It puts the public `MWSE.dll` back, and the renderer turns off.

## The first start

1. Start `MGEXEgui.exe` from Mod Organizer 2.
2. On the Graphics tab, set the resolution.
3. Before the first start, open MGE XE and press Generate on the Distant Land page. In the GUI: the Distant Land
   tab, the button "Distant land generator...", then "Save & Generate...". You do this one time.
4. Start the game from Mod Organizer 2.
   - When your load order or the generation settings change, the game makes the distant land again at the start.
     That start can take some minutes. The setting is "Automatically rebuild outdated distant land at game
     startup." on the Distant Land tab. It is on in a new install.
5. To check that the new renderer is in use: `mgeXE.log` has the line
   `>> Using the wgpu renderer: no Direct3D device`, and the Morrowind folder has `nirender-host.log`.

With Root Builder, the logs and mgeXE.toml are in `overwrite\Root` of the instance after the game has closed.

## Settings you can change

### In MGEXEgui.exe, the Graphics tab

| Setting | What it does |
| --- | --- |
| Windowed mode | Off: fullscreen. On: the game runs in a window. |
| Borderless | With Windowed mode on: a window with no border that fills the monitor. On in a new install. |
| Monitor | The monitor of the game. Fullscreen covers it, and the borderless window goes on it. A window with a border keeps its own place. Morrowind.ini stores it as `Adapter` in the section `[Application]`. |
| Resolution | The size of the picture or the window. |
| VSync | Off: the frame rate is not capped. On, x2, x3 and x4: the new renderer caps the frame rate at the refresh rate of the screen. Off in a new install. |

### In mgeXE.toml, the section [runtime]

mgeXE.toml is in the Morrowind folder. Edit it when the game is closed.

| Key | Values | What it does |
| --- | --- | --- |
| renderer_backend | "auto" (default), "vulkan", "dx12" | The graphics API. "auto" tries Vulkan first, then Direct3D 12. `nirender-host.log` names the API in use. |
| disabled | false (default), true | true turns MGE XE off: the game runs on its own Direct3D 8, with no distant land and no MGE XE graphics. |

- A window capture of the game (OBS) needs `renderer_backend = "dx12"`.
- An old mgeXE.toml can have `renderer_wgpu = false`. This build ignores it. It does not turn the renderer off.

### In the game

Open the mod configuration menu, then "MGE XE", then "Open settings window".

- The Rendering page has the shader list. Click a shader's name to switch it on or off.
- "Parameters" opens the numbers of a shader. A change shows at once, and it is not saved. The rows
  "(renderer)" open the renderer's own numbers: water, lights, statics, shadow and grass.
- "Save" writes the menu's settings into mgeXE.toml.

## Switch the renderer off

1. Close the game.
2. In mgeXE.toml, below `[runtime]`, change `disabled = false` to `disabled = true`.
3. To remove the build: follow "Uninstall" in `MGE XE Renderer Readme.md`, and put your copy of `MWSE.dll` back.

## What it can do

| Feature | Notes |
| --- | --- |
| Distant land and distant statics | From the files that the MGE XE generator makes. |
| Grass | MGE XE's grass. |
| Water | Reflections of the land, the near statics and the sky. |
| Water volumes | The water volumes of True Water. |
| Sun shadows | Up to the game's view range. |
| Sky | The game's sky, with the sun, the moons and the weathers. |
| Per-pixel lighting | On in a new install. |
| Post shaders | MGE XE's post shaders as `.wgsl` files. 25 packs port the shaders of other mods. |
| Far from the world's centre | The near scene is drawn relative to the camera, so objects far from the centre (province mods) do not shimmer. |
| Vulkan or Direct3D 12 | One setting, `renderer_backend`. |
| A lost graphics device | When the graphics device is lost, the game saves an autosave, shows a box and closes. Load that save to go on. |
| Picture capture for bug reports | F11 writes a capture file of the frame. |

## Known issues

- The renderer needs the `MWSE.dll` of the archive.
- The sun shadow ends at the game's view range (7168 units). The distant land and the distant statics take no sun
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

| Test | Result |
| --- | --- |
| Long session: one game session of 8.5 hours | PASS. No crash. The game and the renderer together stayed under 4 GB of memory. |
| A lost graphics device during a game load, on Vulkan and on Direct3D 12 | PASS. The game saved an autosave and closed with a box. The other saves did not change. A load of the autosave put the player back at the same place. |
| Direct3D 12 in a window: a load from the main menu, 3 more loads, weapons, spells, a torch, the menus, under water, snow | PASS. 0 GPU errors in each start. The saves did not change. |
| Each change to the code | 1114 automatic tests in the last round (530 of the plugin, 562 of the renderer, 22 on the graphics card), all PASS. |
| Each change that can change the picture | The saved test frames are drawn again and compared with the accepted pictures. |

Not done yet: the Direct3D 12 tests in fullscreen.

## Report a problem

Read the known issues in the release notes first. Then use the bug report form of the
[issues](https://github.com/StormAtronach/nirender-plugin/issues) of this repo. Name the archive that you installed.

Attach:

1. `mgeXE.log`, `MWSE.log` and `nirender-host.log` from the Morrowind folder.
2. After a crash: `MWSE_MiniDump.dmp`, and `numidium.dmp` if it is there. Copy `MWSE_MiniDump.dmp` before you start
   the game again. The next start deletes it.
3. Your mgeXE.toml and a save (`.ess`), in a zip. GitHub does not take those file types as they are.
4. For a wrong picture: press F11 at the place. The plugin writes a capture file into the folder
   `nirender-captures` of the Morrowind folder. Zip it and attach it, or put it on a file host and paste the link.

## Check the download (optional)

You do not need this to install the build. The release also has
`MGE-XE-G7-v0.21.0-nirender-v0.5.0-verify.zip`, with a `.sha256` and a `.sig` file for each archive. The release
notes say how to use them.

## License

MIT (`LICENSE`).
