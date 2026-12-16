# Numidium: when something goes wrong

The install is in [the main page](../README.md#install-and-first-start) and in [the install guide](INSTALL.md).
[Where your files are](INSTALL.md#where-your-files-are) says where the logs, the dumps and `mgeXE.toml` are.

## If the game or the renderer fails

- The renderer draws in its own program, `numidium.exe`. That program can crash, hang, stop answering, or lose its
  graphics device, for example after a driver reset. Then the game saves first, as "MGE XE autosave" with the date
  and the time, and a new `numidium.exe` starts. A message on the screen says what happened, and you play on. The
  picture comes back when the new renderer has loaded the scene again.
- The game starts a new renderer at most 3 times in a row. Each 5 minutes of play without a failure takes one
  restart off that count. At the next failure a message box says what happened, and the game closes. Load the
  autosave to go on. The game saves only at the first failure of a row, so the box names that autosave.
- When another program ended `numidium.exe`, or when the files of the install come from two versions, no new
  renderer starts: the message box comes at once.
- Each new renderer writes its own log: `nirender-host-restart1.log`, then `nirender-host-restart2.log`, beside
  `nirender-host.log`. A crash of one gives its own minidump, for example `numidium-restart1.dmp`.
- If no save is possible, for example when no game is loaded, the message box says so.
- A fault of the graphics card that is not a lost device does not stop the game. A part of the picture can be
  missing, and `nirender-host.log` has lines with `gpu error`.
- A crash of the game itself gives no autosave. Load your last save.
- Alt+F4 closes the game. The game does not ask, and it does not save.
- After a crash, copy `MWSE_MiniDump.dmp` before you start the game again. Without Root Builder, the next start
  deletes it.
- With Root Builder, `MWSE_MiniDump.dmp` is in the `Root` folder of Overwrite after the game closes. Copy it from
  there before you start the game again.
- Then report the problem. See [Report a problem](#report-a-problem).

## Message boxes at the start

When the renderer cannot be used, a message box at the start says why and what to do. Each item below starts with
the first words of its box. The fixes:

- **"Numidium, the renderer of MGE XE, is not in use in this session."** The game then runs as it does without MGE XE, on its own
  Direct3D 8. You get no distant land and no MGE XE graphics. In `mgeXE.log`, a line starts with
  `!! wgpu renderer: not in use`. The next part of the box gives the cause:
  - "A part of MGE XE is missing": `numidium.exe` or `MWSE.dll` is not in the Morrowind folder. A virus scanner can
    take a program away, and an archive can be extracted only in part. Install the archive again.
  - "This MWSE.dll does not have MWSE's native interface": the `MWSE.dll` is not the archive's own. `mgeXE.log`
    says "MWSE has no native ABI of version 1". Put the archive's `MWSE.dll` back, and do not run
    `MWSE-Update.exe`.
  - "MWSE is turned off in MGE XE's settings": "Disable MWSE support" is ticked on the In-Game tab of
    `MGEXEgui.exe`. Then MGE XE does not load MWSE, so the game also runs without MWSE and its mods, and
    `MWSE.log` says nothing. Close the game, untick the box, and close `MGEXEgui.exe` to save the change.
  - "MWSE refused a function that the renderer needs": `MWSE.log` says why.
  - "The plugin of Numidium (akulakhan.dll) did not start": `MWSE\lib\akulakhan.dll` is missing or does not load.
    See [Check the install](INSTALL.md#check-the-install).
  - "The plugin of Numidium (akulakhan.dll) refused": the box names the cause, and the lines of `mgeXE.log` that
    start with `akulakhan.dll:` have the details. Report the problem.
- **"Numidium, the renderer of MGE XE, could not start: its plugin (akulakhan.dll) refused after it had changed
  the game's code."** The renderer found a change in the game's code that it does not know. It knows the changes of the
  Morrowind Code Patch 2.4 and 2.5 beta 19, with each of their options on or off. Another version of the Code
  Patch can make a change that the renderer does not know. So can another mod that writes into the game's renderer
  code, such as a DLL or a Lua script that writes into the game's memory. Mods that only use MWSE's Lua events and
  objects do not cause this. The game closes when you close the box. `mgeXE.log` has the reasons. When the change is
  in a part that a Code Patch option changes, `mgeXE.log` names that option. Report the problem. Until we know the
  cause, play without MGE XE. See [Turn MGE XE off and on again](#turn-mge-xe-off-and-on-again).
- **"Numidium, the renderer of MGE XE, cannot use this graphics device."** The graphics card or its driver lacks a
  feature. The box names, for each graphics API, the card and what it lacks. When a graphics API did not load or
  names no card, the box tells you to update the graphics driver. The game closes when you close the box.
  `nirender-host.log` has the details.
- **"Numidium, the renderer of MGE XE, cannot start on this graphics device."** The next line of the box says that the
  graphics driver gave no answer for 30 s, and names the graphics API and the step. This happens at the start. The
  game closes when you close the box. Update the graphics driver.

## Turn MGE XE off and on again

This turns off the new renderer and all of MGE XE. You get no distant land and no MGE XE graphics, and no message
box at the start. After the first game load, a message in the game says that the renderer is not in use. To stop
that message, put `"offNotice": false` into `Data Files\MWSE\config\nirender.json`. If the file is not there, make
it with the text `{ "offNotice": false }`.

1. Close the game.
2. Start `MGEXEgui.exe`. On the In-Game tab, tick "Disable MGE in-game". Then close `MGEXEgui.exe` to save the change.

To turn MGE XE on again, close the game. Then untick the box in the same place and close `MGEXEgui.exe`.

## Some textures draw white

The renderer keeps the textures of a frame in one list on the graphics card. The size of the list is
`renderer_texture_slots` below `[runtime]` in `mgeXE.toml`. The default, `0`, lets the renderer choose what the
card allows, but at most 16384.

If some textures of a place draw white, look in `nirender-host.log` for a line that starts with
`texture slots: the room of`. If it is there, close the game and set a larger number:

```toml
renderer_texture_slots = 32768
```

The F10 panel shows the slots in use in the line `textures`.

## The frame rate drops after hours of play

The memory use of the game grows in long sessions. See "Memory use grows in long sessions" in
[Known issues](../README.md#known-issues).

To see the memory, press F10 in the game. A panel shows:

- the frame rate;
- the time of each of the last 600 frames, as a graph with the long frames in red;
- the memory of the renderer and of the graphics card;
- the memory of the game, with its address space and the largest free block of it.

The game is a 32-bit program. The panel shows its address space as "address space <in use> of <total> MB". The
total is 4096 MB with the Large Address Aware flag of the Code Patch, and 2048 MB without it. With 4096 MB, our
working limit is 3712 MB: 4096 MB less a reserve of 384 MB. Above that limit, or when the largest free block is
small, the game is near a crash for lack of memory. The panel's MB are the MiB of the README. The panel is not in
screenshots.

The line `picture` of the panel tells how old the picture is, in milliseconds, when the renderer gives it to the
window. If the mouse pointer of the menus follows your hand late, send us this line.

The F10 key is `overlayKey` in `Data Files\MWSE\config\nirender.json`. The value `"none"` turns it off.

## Old shaders do not run

The new renderer runs only post shaders in `.wgsl` files, in `Data Files\shaders\XEshaders`. It skips a shader of
the shader chain that has no `.wgsl` file, and `mgeXE.log` names it. Old shaders in `.fx` files do not run.

- The nine stock shaders of MGE XE come as `.wgsl` files in the archive.
- 25 shader packs port the shaders of other mods. See [Shader packs](INSTALL.md#shader-packs).
- `mgeXE-shaders.txt` says whether each post shader compiled. See
  [Where your files are](INSTALL.md#where-your-files-are).

## Report a problem

You need a GitHub account. First read the known issues in the release notes. Then use the bug report form on the
[issues page](https://github.com/StormAtronach/nirender-plugin/issues), and name the archive that you installed.
There is no other address.

Attach these files (see [Where your files are](INSTALL.md#where-your-files-are)):

1. `mgeXE.log`, `MWSE.log` and `nirender-host.log`. The line of `mgeXE.log` that starts with
   `akulakhan.dll: nirender v` and the line of `nirender-host.log` that starts with `nirender-host v` name the versions. The `adapter:` line
   names the graphics card (see [The graphics API in use](INSTALL.md#the-graphics-api-in-use)).
2. After a crash, `MWSE_MiniDump.dmp`, and `numidium.dmp` if it is there.
3. Your `mgeXE.toml` and a save (`.ess`), in a zip. GitHub does not take those file types as they are.
4. A screenshot.
5. For a wrong picture, a missing object, or an object that comes late, press F11 at the place. Tell us the place.
   The renderer writes the next 3 frames into a capture file in the `nirender-captures` folder. We can draw
   that file without your game and your mods. The file does not hold the distant land: we draw the distant land
   from our own files, so it can differ from yours. The file can be a few hundred MB. Zip it and attach it. If it is too
   large, put it on a file host and paste the link. Some menu pictures are not in the file, so a menu can have
   blank parts in it. The F11 key is `captureKey` in `Data Files\MWSE\config\nirender.json`.

If the game does not start or shows nothing, send the same logs. Meanwhile, you can play without MGE XE. See
[Turn MGE XE off and on again](#turn-mge-xe-off-and-on-again).
