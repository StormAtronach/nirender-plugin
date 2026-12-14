# nirender: for developers

Written for: a person or an agent who works on this repo. The player's page is `README.md`.

nirender is an MWSE plugin for Morrowind. It replaces the renderer of the game. The game
makes no Direct3D device. The plugin writes each frame as records into a shared-memory ring.
A 64-bit helper, `numidium.exe` of a fork of MGE XE G7, reads the ring and draws the frame with wgpu.

## The parts

| Part | Path | Builds to |
| --- | --- | --- |
| The plugin (32-bit) | `src/` | `target/i686-pc-windows-msvc/release/akulakhan.dll` |
| The `d3d8.dll` of the game folder (32-bit) | `d3d8/` | a `d3d8.dll` that loads the plugin and gives `Direct3DCreate8` to it; it takes the place of the `d3d8.dll` of MGE XE |
| The host crate `nirender_wgpu` (64-bit) | `host/` | a library; the helper of MGE XE G7 depends on it by path. The same crate is the program `nirender-host` (`host/src/main.rs`), which draws a capture file without the game |
| The contract of the render link | `contract/mge_render_link.h` | the C side of `src/link.rs`; `tools/check_contract.py` compares the two |
| The Lua side of the plugin | `mod/MWSE/mods/nirender/` | installed with the DLL; `mod/meshes/` has the NIF test level |
| The tools | `tools/` | Python scripts (Python 3.12 with Pillow; the batch files take the interpreter from `local.bat`) |
| The spike | `spikes/wgpu32/` | the test of 2026-10-10 that wgpu runs in a 32-bit process; kept for its numbers |

The helper is in the repo [MGE-XE-G7](https://github.com/StormAtronach/MGE-XE-G7), branch
feature/wgpu-renderer; the tools expect its worktree next to this repo as
`MGE-XE-G7-render-link`. A change of `host/` changes the helper build. Build the plugin before `cargo xtask build` of that repo.

## Known items

- **The renderer needs our MWSE fork.** Use the test line of our MWSE fork (today the branch
  test/abi-fixes-25 of [StormAtronach/MWSE](https://github.com/StormAtronach/MWSE)). Stock MWSE does not have the native ABI that the plugin
  and MGE XE use. It also does not have the fixes of the MWSE risks that the project closed in
  the fork (risks 25, 31 and 36; the owner's D158).
- **The list of the fork-only changes** is kept apart from this repo. We check it each week
  against MWSE upstream (the owner's D157).
- **The project may keep the MWSE fork for a while** (the owner's D159).

## How the plugin works

- The ports: Rust functions that replace the renderer functions of the game, one for one.
  `PORTING.md` says how to write one. `src/ports/` holds them.
- The records: the plugin writes the objects, the shapes, the geometry, the materials, the
  lights and the draws of a frame into the ring (`src/capture.rs`). A capture file
  (`.nircap`) holds the same records, for a replay offline.
- The display: `src/ports/scene.rs` holds the 7 ports of the display of a shape (the states,
  the accumulator, the controllers, the render call) and of the destructor of a geometry.
  The traversal of the nodes is the engine's own code.
- The retained instances: `src/instance_stream.rs` keeps a table of the shapes the helper
  holds. The plugin skips their display and sends a record only when a shape changes (the
  records 23 to 26 and 28). It also sends the list of the instances that the engine displayed in
  the main view (INSTANCE_SHOWN, 49; form D). The helper draws them from its own table (`host/src/retained.rs`).
- The modes: `NIRENDER_RETAINED=off|gpu`, default `gpu`. `off` is the reference: the
  engine's own path. `nirender.retained(mode)` changes the mode in a live game; another mode
  changes nothing and writes a line to the log.
- The threads: a port runs its Rust code on the main thread only. The cell worker's calls
  run the engine function and reach the plugin as events (`src/worker_events.rs`). A table
  of the main thread opens only for a proof that the caller is on it
  (`src/main_thread.rs`): the dispatch of a port gives the proof to a port declared with
  `rust_main`, and the Lua gate and the frame hook claim it.
- The views (D82): each render of the engine that the table serves (a `NiCamera::Click`) is
  a scene of a view, and each view has a slot (`src/view_slots.rs`); the helper keeps its
  side in `host/src/engine/views.rs`. A mod asks for the parts of MGE XE in a view that it
  draws itself with `mge.camera.setViewOptions` (`src/view_options.rs`); with
  `intoTextures` the options are the camera's default for each texture it draws into (D93).
- The count writes: MWSE locks the reference count writes of the engine's objects at 40
  sites (its setting `LockReferenceCounts`, W329), and the Rust ports change counts
  atomically (risk 56). The census knows MWSE's locks at those sites (`src/count_locks.rs`)
  and does not count them as another mod's change. The plugin's log says once whether the
  sites hold MWSE's locks: `count locks: 40 of 40 count sites hold MWSE's lock (...)`, or
  `count locks: the count sites are not locked (...)`.
- The pass report (`host/src/pass_report.rs`, W341 step A): the helper's log says which parts
  of a frame ran, and which did not run and why. It is always on, and no draw reads it. The
  first frame prints its whole set, "pass report, frame F: N parts", with one line for each
  part: that is set 1. After it, at the end of a frame, a set of parts that was not seen before
  prints one block, "pass report, frame F: a set of parts not seen before (N distinct sets)",
  then one line for each change against the frame before (`-` for an entry that went, `+` for
  a new one): that set is set N. A change to a set seen before prints one line, "pass report,
  frame F: back to set N (first printed at frame G)", the first time that the frame goes from
  that set before to set N (W373). The same change again is only counted, as a menu over the world goes
  back and forth each frame. A part that an earlier frame noted, with no note in this frame, is
  "not run, reason unknown". At the exit one line gives the totals: the frames, the distinct
  sets, the changes not printed, the parts with the reason unknown, and "N changes printed as
  back to a set"; then one line for each part and outcome with its frames.
- The comparison rig (the cargo feature `rig`, not in a player's build): a port can also
  run in the mode shadow, which runs the Rust and the engine function both and compares
  them call by call (`src/shadow.rs`), and the frame comparison compares the device calls
  of two frames (`src/frame.rs`). The rig needs a real Direct3D 8 device, so it runs only in a
  test run with `tools/rig/`, never in a player's game.

## Build and test

```text
cargo build --release                   the plugin
cargo test --release                    the tests of the plugin
cargo test --release --features rig     the tests of the plugin with the comparison rig
cd host && cargo test --release         the tests of the host crate (its own workspace)
```

### Sealed build sets

A test run, a replay and a game by hand take every binary from one sealed build set (W521):
one folder with the plugin, the `d3d8.dll`, the helper, `MWSE.dll`, `lua51.dll` and the MWSE
core Lua, built from three commits (nirender, render-link and MWSE). Nothing writes into a set
after it is made. The tools check the set before they start, and a folder that is not a set
stops them.

```text
python -I tools/build_set.py [--nirender C] [--render-link C] [--mwse C]   make a set (default: the tips)
python -I tools/sets.py <set folder>                                    check one set
python tools/run_own_device.py --label L [--mge-build <set>]           a test run of the game
python tools/replay.py <capture> <picture.png> [--mge-build <set>]     a frame of a capture, offline
python tools/play.py [--mge-build <set>]                                a game by hand
python -I tools/make_play_set.py                                        the set of the tips, tested
```

Without `--mge-build`, a tool takes the current set, the one that `current.bat` of the sets
names. `--archive <folder>` in place of a set names an unpacked release archive, for the
release check of `tools/release.py`. The form of a set, its parts and its check are in
`tools/sets.py`.

### The gate

The gate of a change: `tools/validate_retained.py [--mge-build <set>]`. The stages `capture`,
`baseline` and `only` run by default:

1. `capture`: a run at Seyda Neen and at Narsis with a capture, the counts, a replay.
2. `baseline`: the kept captures of `results/baseline-records` against the accepted pictures.
3. `only`: a run with the frame rate, the port times and the busy time of the helper.
4. `clusters`: two replays of the capture, with the light clusters and with the lights of the
   draws, compared; then the frame rate and the GPU time of each.
5. `weathers`: the frame rate in each of the 10 weathers, two passes.
6. `tour`: the test level in one session; at each stop two frames in mode gpu and two in mode
   off, which `tools/validate_tour.py` replays and compares.
7. `order`: each kept capture (the tour's too) replayed with `MGE_XE_TABLE_ORDER=grouped` and
   with `engine`, the pictures and the order digests compared (W535). `tools/merge_step.py`
   runs it when a change touches a file of the table's order.

`results/` is not in git. The accepted pictures live only on disk.

The checks of the repo itself: `tools/checks.py plugin` runs the content checks of the commit
hook, among them `tools/check_readme.py` (every switch the code reads is in this file; every
path this file names exists) and `tools/check_contract.py` (the header and `src/link.rs`
agree).

Other tools: `tools/picture_diff.py` and `tools/diff_crops.py` (two pictures compared),
`tools/capture_dump.py` (the records of a capture), `tools/lights_count.py` (what clustered
distant lights would hold, from a `lights.data`). `tools/README.md` lists every tool.

### The numbers behind the safety tests of README.md

- Every change: the merge round of each change (`tools/merge_step.py`) runs the tests before the merge goes in.
  The round of e830732 (2026-12-08) passed 8 of 8 stages: 530 tests of the plugin, 562 of the host crate and 22
  GPU tests of the host crate, the clippy baseline, `tools/checks.py`, `tools/docs.py`, the set and its deploy. A
  change that can change the picture also runs the gate above: the kept captures are replayed and compared with
  the accepted pictures.
- The 8-hour session: the night of W723 (set A, 2026-12-07 18:17 to 2026-12-08 02:49, exit 0). At 8 hours the game
  and the helper together had 3029.4 MiB committed (the most 3060.8 MiB), and the helper's GPU memory was at most
  4358 MiB.
- The lost device: W729 (a loss inside a game load) and its repeat on Direct3D 12, both PASS on 2026-12-08: the
  autosave, the box, the close; the load of the autosave at the same place; the other saves unchanged.
- Direct3D 12 in a window, 2026-12-08: a load from the main menu and 3 more loads, then a live part. The runner's
  line was "check gpu errors: 63848 judged, 0 faults". The fullscreen starts are not done yet.

The records of these results are kept apart from this repo, as the plan is.

## Switches

Never for a player. Each is an environment variable of the game process. The helper's own
switches (`MGE_XE_*`) are in `host/src/switches.rs`.

The run:

- `NIRENDER_HOST_EXE=<path>`: the host program to start; without it, the one in the folder
  of the plugin.
- `NIRENDER_HOST_ARGS=<text>`: more arguments for the host program.
- `NIRENDER_HOST_LOG=<path>`: the file for the text of the host program; without it,
  `nirender-host.log` in the folder of the game.
- `NIRENDER_BACKEND=vulkan|dx12`: the backend of the host program.
- `NIRENDER_PLUGIN_DIR=<path>`: the plugin's folder for `cargo xtask` of MGE XE; without it,
  the sibling folder. `tools/merge_step.py` removes it from its stages.
- `NIRENDER_RING_MB=<n>`: the size of the ring in MB, 1 to 512, default 128 (a texture
  level must fit it whole; a 4096 x 4096 ARGB level is 64 MiB); a value outside is named
  in the plugin's log and 128 is taken.
- `NIRENDER_PLUGIN_DLL=<path>`: retired (W521). A run takes the plugin of its sealed set, and
  `tools/run_own_device.py` stops with one line when the variable has any value: an A/B whose arms named their plugins
  by it would run one plugin twice. `tools/play.py` prints one line and goes on. One arm of an A/B is another set
  (`tools/build_set.py`).
- `MGE_XE_TEXTURE_TIER=a|c`: the texture binding tier of the helper, for an A/B on one
  machine. `a`: the binding arrays (the default when the adapter has them). `c`: no binding
  arrays, a small group of the 6 textures and 6 samplers of each set (the default on an
  adapter without them). The helper's log says `texture tier: a` or `c`. Tier
  `a` forced on an adapter without the arrays is a refusal (the code 20).
- `MGE_XE_OLD_GPU=least|downlevel`: the helper takes the graphics card as an
  old one, for a test of the path of old hardware on any machine: the BC compression and the
  line mode are the only features (texture tier C, no float depth, no time stamps, no first
  instance or count of indirect draws), and the device has the limits of the profile, so that
  wgpu refuses anything above them. `least`: the least that the renderer asks for (32 sampled
  textures in a stage, wgpu's defaults for the rest), with textures of 16384 as every
  Direct3D 12 card has. `downlevel`: wgpu's downlevel limits, which the live start refuses
  with the lacks named. The log says `MGE_XE_OLD_GPU=<profile>`. Not emulated: the
  sample counts of multisampling and the formats' capabilities stay those of the real card.
- `MGE_XE_MEMORY_MINUTES=<n>`: the helper's log gets a memory report at the first frame and
  then every n minutes, as `memory:` lines: the GPU memory of wgpu's allocator by the kind of
  object (the label, its numbers as `#`), the counts of wgpu's objects, the size of each
  grow-only buffer with its peak need since the last report, and the game's textures by their
  larger side; 0 or unset, none. For a long run (risk 43).
- `MGE_XE_GPU_BUDGET_MB=<n>`: the helper takes n MiB as the budget of GPU memory in place of the
  driver's Vulkan budget, for the check of a small card on a large one (W719). The use stays the
  driver's. Everything that reads the budget takes it: the statics' cap, the views and the made
  levels. Without a Vulkan budget (Direct3D 12, or a driver without `VK_EXT_memory_budget`) it
  does nothing. The log says `gpu budget:` at the start.
- `MGE_XE_MEMORY_HINTS=performance|memory`: the memory hints of the helper's device.
  `performance` (the default): wgpu's large blocks. `memory`: `MemoryUsage`, smaller blocks with
  less free space in them. The log says `memory hints:` at the start.
- `MGE_XE_BOX_SECONDS=<n>`: a message box of the plugin, of the helper or of MGE XE's
  d3d8.dll closes itself after n seconds, and its text is in that part's log as `box:` lines
  (always); unset or 0, the box waits for the click. The runner sets 5.
- `NIRENDER_FOREGROUND=1`: the tools run the game in the foreground; a run is a background
  run without it. For a background run the runner stages a copy of the instance's MWSE.json
  with MWSE's setting `RunInBackground = true` into the run mod; the mod patches nothing.
- `NIRENDER_WALK_MINUTES=<n>`: the minutes of the walk of a land walk batch (the batch's
  default without it, 60 in the hour walks). The runner refuses a run whose `--budget` is
  shorter than the walk and 120 s.
- `NIRENDER_NOTIFIER=0`: the mod does not load the stand-in Lua change notifier.

The places of this machine (the harness, the mwse-mcp package, the OBS recorder, the video
folder, the Code Patch files of the unit test) are in `local.json` at the repo root, and the
places of the batch files (the Python interpreter, the MGE XE build, the Outlander-test
instance) in `local.bat`. Neither is tracked; `local.example.json` and `local.example.bat`
name the keys. A key that is not there takes the tool's default: a place next to this repo or
under the home folder.

The A/B:

- `NIRENDER_PORT_TIMING=1` times each live port call.
- `NIRENDER_COMPACT_MOVES=check` sends a move of a retained instance as `INSTANCE_MOVE` and as
  the whole `INSTANCE` record, and the helper counts the moves whose values differ from the
  full record's.
- `NIRENDER_UV_STEPS=check` sends a new revision of a geometry under a UV controller as
  `GEOMETRY_UV` and whole, and the plugin compares the step from the sent coordinates with the
  engine's (the geometry line of the log).
- `NIRENDER_MORPH_WEIGHTS=check` sends a new revision of a geometry under a morph controller
  as `MORPH_WEIGHTS` and whole, and the plugin compares the weighted targets with the engine's
  positions (the geometry line of the log).
- `NIRENDER_GEOMETRY_CENSUS=1` counts the geometries sent again, by the controllers of their
  shape, and logs the census at each stream mark (`geometry_stream::census_take`).
- `NIRENDER_EFFECT_TURN_CHECK=1` (a test switch): at the end of each world scene the plugin
  sends the engine's projection of each texture effect under a turning billboard, after the
  billboard's display, and clears the billboard's displayed flag. The helper compares it with
  its own (`host/src/effect_turn.rs`) and reports the largest difference by the pair of modes.
- `NIRENDER_EFFECT_CACHE_COUNT=1` (a test switch, W255, W620): the plugin copies the engine's
  one-entry cache of the effect stages (`setTexturePipeline`, `field_B04`) over the streamed
  draws and the retained draws (at the place where the engine would draw each), and counts,
  for the environment map and the fog map apart and for each source apart, the draws whose
  stage words differ from the words the cache keeps, by their cause (an input of the effect,
  the camera, other). For the retained draws it also counts the effects whose words in the
  table's copy differ from the words at the draw (the effects with a turning chain apart).
  Also the resets by their kind and the calls of `BeginPaint` in each frame
  (`src/effect_cache_count.rs`; a log line every 600 frames).
- `MGE_XE_DEPTH_FORMAT=24` keeps the depth of the frame in `Depth24PlusStencil8` when the
  adapter has `Depth32FloatStencil8` (the format before 2026-10-27; the helper's log line
  `depth:` names the format in use).
- `MGE_XE_TABLE_ORDER=grouped|engine`: the order of the table's unsorted draws
  (`host/src/table_order.rs`). Both values are the engine's order, from the list of the shapes
  that the engine displayed. `grouped` (the default, also for a value that is not known) joins
  the draws whose order cannot show into groups, and draws a shape with texture layers as one
  unit of a group. `engine` draws every shape at its place, with no group. The switch goes
  over the player's setting `render.table_order` of mgeXE.toml (W563; a replay reads the
  mgeXE.toml beside the helper). The helper's log line `table order:` names the value in use,
  and the line `table order from:` its source: the switch, the setting or the default. A
  replay prints the line `table order digest:
  frame <N> <hash> <count> draws` for each frame of which it writes a picture: two replays of
  one capture with the two values have equal counts, and equal hashes when the grouping moved
  no draw of that frame.
- `NIRENDER_ANIMATION=view|shadows|all`: which actors animate (`nirender.animationPolicy`);
  default the view and the shadow reach.
- `NIRENDER_NOTE_EVERY=1`: the material and the geometry of every retained shape are noted at
  every display, not every 64th frame (`nirender.noteEvery`).
- `NIRENDER_SKIP_PORT=<name>`: one port left uninstalled, to measure its cost. Only a port
  whose function is not the renderer's.
- `NIRENDER_SKY=count` keeps the sky on the engine's records and logs each sky shape once.
  The default: the sky's instances in the table.
- `NIRENDER_WEATHER=on` puts the rain, snow and storm drops (class 9) into the table, drawn at
  the engine's places as the sky is (`nirender.weatherDraws(false)` turns their draws back to
  the engine's records in a session); `NIRENDER_WEATHER=count` logs each drop shape once. The
  default (`off`): the engine's records; the takeover of the drops is milestone 11.
- `NIRENDER_CAPTURE_READS_MS=N`: the time in milliseconds for a capture's reads of the
  rendered textures, 500 by default, for a test of the stop (`src/own_host.rs`).
- `NIRENDER_PACE_LEAD_US=<n>`: the lead of the pacing of the game to the helper
  (`src/pacing.rs`) in microseconds (default 200): the frame is complete this long before the
  helper is free for it. For a test.

The instruments and the tests:

- `NIRENDER_ENTRY_TRACE=1`: an entry into the plugin made while another is live writes the
  outer entry, the call into the engine between them and the inner entry to the log, once
  for each triple (`src/entry_trace.rs`; the re-entrancy map in the docs reads these lines).
- `NIRENDER_FILL_FREED=1`: every block the engine frees is filled with a pattern first; a
  read of freed memory faults at the read (`src/freed_fill.rs`).
- `NIRENDER_REFUSE_AFTER_INSTALL=1`: the plugin refuses the renderer after its detours are in,
  at the point of a real refusal (`src/install.rs`). MGE XE's `d3d8.dll` then shows its box
  and closes the game with the exit code 12. A test of that close; it can only refuse.
- `NIRENDER_STATE_SUMMARY=1`: `nirender.stateSummary()` gives a summary of the state of the
  engine and of the plugin by part, for the test that a capture leaves the game as it found it
  (`src/state_summary.rs`).
- `NIRENDER_FORCE_GROWTH=<frames>`: the helper makes its record buffer again every so many
  world frames, as a growth does; with `NIRENDER_GROWTH_SHOTS=<prefix>` it takes the picture
  of each growth frame and of the frame after it (`host/src/player/items.rs`).
- `NIRENDER_FORCE_SEGMENT_GROWTH=<n>`: the segment of the table doubles in the frame of the
  n-th draw into a small rendered texture (a fog texture of the map), for the test of a growth
  in the middle of a frame (`host/src/player/draws.rs`).
- `NIRENDER_FOG_CHECK=1`: each lock of a fog texture also reads the GPU and compares it with
  the CPU copy; `NIRENDER_FOG_DUMP=<folder>` writes the first 8 pairs that differ.
- `NIRENDER_MAP_TILES_HOLD=<N>`: a map tile completes only N Presents after it opened, so that
  a save or a purge soon after a cell cross finds open tiles.
- `NIRENDER_MCPATCH=<folders>` and `NIRENDER_VANILLA_EXE=<path>`: the inputs of the unit
  test that checks every Morrowind Code Patch record inside a ported function
  (`src/install.rs`); without them the test uses the paths of this machine.
- `NIRENDER_MWSE_DLL=<path>`: the MWSE.dll that the unit test `every_mwse_site_in_a_port_is_followed`
  checks against the ports (`src/mwse_sites.rs`); `tools/check_mwse_sites.py` sets it. Without it
  the test is skipped; with it and no file, the test fails.
- `NIRENDER_TESTS_NEED_INPUTS=1`: a unit test that lacks its input (the three above, a Direct3D 8
  device of Windows) fails with "NOT RUN in a round: <what is missing>" in place of a skip
  (`input_missing` in `src/switches.rs`). `tools/merge_step.py` sets it for the plugin's tests,
  with the three inputs from `local.json`.

The helper's diagnostic and test switches (`host/src/switches.rs`, read once; none is a
setting). The one of the A/B list above (`MGE_XE_DEPTH_FORMAT`) is there too. MGE XE's own
switches are in the RENDERER.md of the MGE-XE-G7 render-link worktree. One of them,
`MGE_XE_CORE_MODS=0` (no core mod joins the shaders), is set by the baseline gate for its
replays. Two more are set by the gate's second pass, the hook fixtures (W528 item 5):
`MGE_XE_CORE_MODS_DIR=<folder>` (the core mods only from `tools/hook-fixtures/`, never from the
game folder; W317) and `MGE_XE_CORE_MOD_MARKERS=<folder>` (the build markers of the core mods
in a new folder of the pass, never in the user's). `tools/replay.py --core-mods` sets the first
one, or `MGE_XE_CORE_MODS=0` with `off`.

- `MGE_XE_CLUSTERS=1` or `0`: the clusters of the lights on or off, over the setting. The
  baseline gate replays with both.
- `MGE_XE_LIGHTS=world` (the default): a lit draw of the world takes the point lights of the
  world that reach it. A draw lit for each pixel takes them for each pixel, through the
  clusters. A draw lit for each vertex (`per_pixel_lighting = false`) takes them as its own
  list, by its bound. A frame with no set of the world's lights (no light events of MWSE)
  keeps the draws' own lights. `engine`: the lights the engine chose for the draw's node, for
  the A/B.
- `NIRENDER_BLIND_LIGHT_KEY=0`: a draw lit for each pixel whose colour cannot take light (the
  diffuse and the ambient colours from the material and black) keeps its lights. On by
  default, the draw drops them (`host/src/light_keys.rs`); the picture is the same.
- `NIRENDER_ZERO_LIGHT_KEY=0`: a draw lit for each pixel with no lights keeps the light loop in
  its shader. On by default, the draw takes `NO_LIGHTS_BIT` and its stage key leaves the loop
  out; the picture is the same.
- `NIRENDER_OBJECTS_WARN_ALL=1`: each steady frame that makes GPU objects gives its warning
  line in the log (`host/src/objects.rs`). Unset, the first 10 such frames give one, and then
  each 600th; the report at the end counts them all.
- `MGE_XE_INDIRECT=0`: one draw call for each retained draw, no indirect runs: it rules the
  indirect runs out when a picture is wrong, and goes around a driver's fault in them.
- `MGE_XE_SAMPLES=<n>`: the samples for each pixel of the targets of the frame (1, 2, 4 or 8),
  over the setting of the extension. A count the device cannot use is lowered: without
  TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES only 1 and 4 stand (`host/src/request.rs`,
  `choose_samples`). The log says `samples: asked N, using M`.
- `MGE_XE_FRAME_LATENCY=<n>` (1 to 3): the frames that may wait for the GPU, over the setting
  of the extension: for an A/B of the mouse's lag.
- `MGE_XE_WAIT_YIELDS=<n>`: the looks with a yield before the helper blocks on the ring's event
  when no record waits (256 without it); 0 blocks at once, also while the game writes its
  frame. For the A/B of the helper's CPU in its wait for the game.
- `NIRENDER_WAKE_BATCH=<bytes>|0` (4096 to 1073741824; not set: 65536): the wake for a batch,
  read by the plugin and the helper, on by default (W467). The game wakes a sleeping helper
  when the records since the last wake reach this many bytes (each record counts up to 16 KiB),
  after the records of a frame's end, at a full ring, and after a pixel or tile request. The
  helper sleeps as soon as it has no record, except while a tile read is in progress. `0` turns
  it off: the game wakes the helper after every record and the helper waits awake while the
  game writes its frame, the wait of before W467. A bad value takes 65536. The helper's log
  names the state at the start ("the wake for a batch"), and the plugin's log names the wakes a
  frame at the end of the stream.
- `MGE_XE_PRESENT=immediate|mailbox|fifo|auto`: the present mode of the window, over the vsync
  setting of the extension (`graphics.vsync` of mgeXE.toml: FIFO with vsync on, else
  `AutoNoVsync`).
- `MGE_XE_WINDOW=game`: the surface goes on the window of the game itself, not on a child
  window of it: for an A/B of the mouse's lag.
- `MGE_XE_WATCHDOG=0`: no watchdog of the frame thread in the helper (`host/src/watchdog.rs`):
  for a test of the plugin's own limit, the allowance plus 5 s, on a helper that reads no record.
  It also turns off the limit of the request of the device (30 s, then the box "The graphics
  driver gave no answer" and the exit code 21): the plugin's limit of 60 s then ends a hang at
  the start, with the exit code 31.
- `MGE_XE_REQUEST_STALL=instance|surface|adapter|device`: the request of the device sleeps
  120 s at the start of that step of its first backend, for the test of the limit of a hang at
  the start: after 30 s the helper's box names the backend and the step, and the helper ends
  with the exit code 21.
- `MGE_XE_CORES=0`: the threads of the helper are left to the scheduler.
- `MGE_XE_PBR=1`: PBR lighting (W755), off by default. The plugin reads the PBR maps of each
  texture with a file (`<name>_nh.dds` or `<name>_n.dds`, and `<name>_spec.dds`, as the PBR
  texture packs name them; `src/pbr_maps.rs`) and sends them in `TEXTURE_COMPANIONS` records.
  The helper lights a draw whose base texture has a spec map with the PBR path of the extension
  (`PBR_BIT`). Every spec map counts as a PBR map (the owner's D1118). Both the game and a replay
  read the switch: a replay of a capture with the maps and without the switch draws as before.
  With PBR materials, a shadow removes the sun's light; the shadow colour of a shadow shader mod
  acts only on draws without PBR maps.
- `MGE_XE_PBR_GREEN_FLIP=1`: with `MGE_XE_PBR=1`, the green of each normal map points the other
  way. It is for the test of the sign (W755 T5).
- `MGE_XE_NO_MADE_LEVELS=1`: the helper makes no mip levels. Without it, a block texture (DXT1,
  DXT3, DXT5) with one level, both sides 8 or more, that the game does not write again, gets all
  its levels from the helper, with PBR on or off (W755; `host/src/made_levels.rs`). The texture
  draws its level 0 until its levels are made at the start of later frames, within a GPU time
  of each frame (W770, `MGE_XE_MADE_LEVELS_MS`); a replay makes all of them in each frame. The
  levels stay in
  the block format: a filter of the texture's role (a colour in linear light, a normal map
  renormalized, a spec map as stored) into an `Rgba16Float` level, then the block encoder of
  block_compression (MIT; the submodule `third_party/block_compression`). A DXT1 texture with a
  transparent texel keeps its one level. The counts file has the line `made mip levels: ...`.
  The levels of 64 texels or less (the tail of a texture) are made in one batch for many textures
  (W762; `host/src/made_levels/tail.rs`): one compute pass with one workgroup for each texture,
  one encoder dispatch for each block format, and one copy for each level.
  The made levels of a texture start at its first use (W762): a draw outside the UI scene with a
  stage that reads its levels (a filter between levels). A texture that only the UI draws, or
  only a stage with a point filter, gets no levels made; a texture that a slot of the table
  pins at its load starts at once. The line `made mip levels: ...` counts the textures that
  waited for a use.
- `MGE_XE_MADE_LEVELS=budget|all`: the stop of the made levels in each frame (W762). `budget`:
  the time budget (below), also in a replay. `all`: all the queued levels in each frame, also in
  the live game (the arm "all at once"). Without it, the live game keeps the budget and a replay
  makes all: the owner's default after W762 M2 and M3. The line `made mip levels: ...` names the
  arm.
- `MGE_XE_MADE_LEVELS_MS=<ms>` (above 0; not set: 0.5): the GPU time of a frame's made levels
  where the budget stops (W770; `host/src/made_levels/clock.rs`). A pair of time stamps goes
  around each of the two parts of a frame's made levels: the per-level path and the tail
  batches. Each part has prices over its last 16 readings: ms per level and ms per encoded block
  of the per-level path, ms per tail of the batches. A level costs the larger of the price of a
  level and the price of its blocks. The fill stops where the prices of the frame's work
  pass the target less a margin (2 standard deviations of the error of the last 16 timed frames,
  over the square root of 5), and inside the reach of each part (2 times its most levels, blocks
  or tails in a reading; the blocks never under `BLOCKS_PER_FRAME`). The first level or tail of a
  frame always runs. Before the first reading of the batches a tail costs the price of a level;
  before the first reading of the per-level path its levels stop at `BLOCKS_PER_FRAME` blocks; on
  a device with no time stamps in an encoder (`TIMESTAMP_QUERY_INSIDE_ENCODERS`), and after 8 bad
  readings in a row, the whole fill does. The line `made mip levels: ...` says which, and gives
  the readings of each part, the frames above the target, the prices, the margin and the reach.
- `MGE_XE_MADE_LEVELS_FRAMES=1`: a log line for each reading of the GPU time of the made levels
  (W770 M4): the frame, its levels and tails with their blocks, the predicted and the measured
  ms, the frame of the reading, the time of each part, and the limit of the frame's fill (the
  aim, the margin, the prices and the reach). A measuring switch.
- `MGE_XE_MIP_NEAREST=1`: each sampler reads the nearest mip level and has no anisotropy (wgpu
  takes anisotropy only with all filters linear). Without it, a sampler takes the game's filter
  between levels (linear for the engine's TRILERP mode) and MGE XE's anisotropy. It is for the
  softness test of the made levels (W755 test 8): a replay at anisotropy 1 with and without it
  shows the share of the linear filter between levels. A test switch only.
- `MGE_XE_ROUND_DRAWS=1`: each draw into the scene rounds its rgb (not its alpha, the blend
  factor) to 1/255 after its store clamp (W766, test T1: it shows how much of the difference of
  the float scene the blends make). The shader rounds before the blend; the store of an 8-bit
  scene rounds after it, so a blended draw can still differ. A test switch only; W766's commit 9
  removes it.
- `MGE_XE_NO_DITHER=1`: the output pass and the 8-bit point convert the float scene to 8 bits
  with no dither (W766, tests T1, T3 and T8: the difference of the float scene without the noise
  of the dither). A test switch only; W766's commit 9 removes it.
- `MGE_XE_DITHER=A0|A1|A2|A3|A4|A5`: the form of the dither of the output pass and the 8-bit
  point, for stage 2 of the W766 dither study: A0 interleaved gradient noise with the triangular
  remap (the dither of 9888e07); A1 A0 with a noise for each channel; A2 Peters' blue noise
  (third_party/blue_noise_peters); A3 the blue noise with a channel for each channel; A4 (the
  default, the study's winner) the R2 sequence with the same remap; A5 the ordered 4 x 4 Bayer
  cell. A test switch only; W766's commit 9 removes it.
- `MGE_XE_DITHER_SHIFT=<sx>,<sy>`: whole numbers added to the pixel coordinates of the dither's
  noise (the tile of the blue noise, the phase of the Bayer cell), for the same study. A test
  switch only; W766's commit 9 removes it.
- `MGE_XE_T4_COUNTS=<file>`: a replay counts, before each draw whose blend reads the
  destination, the pixels of the scene above 1 in the draw's screen box, and writes a line to
  the file for each draw with a count above 0, a line for each frame with its draws by blend,
  and the totals for each blend pair at the end (W766, test T4). A replay only; the live mode
  does not read it. A test switch only; W766's commit 10 removes it.
- `MGE_XE_ARRAY_CAP=<n>`: the room of the texture arrays at most n, for the test of a full
  room; below 256 the adapter goes to texture tier C. With `MGE_XE_TEXTURE_TIER=a` the request
  refuses it, for the test of the live start with a GPU the renderer cannot use (the exit
  code 20); `MGE_XE_OLD_GPU=downlevel` is the other way.
- `MGE_XE_RECORD_LIMIT=<n>`: at most n draw records (at least 1024), for the test of the
  guard of the device's limit.
- `MGE_XE_GPU_TIME=1`: GPU time stamps of the parts of the frame, live and in a replay
  (`host/src/stamps.rs`; `make_timing` in `host/src/renderer.rs`). Off by default.
  - The device needs `TIMESTAMP_QUERY`: without it, the switch has no effect. A stamp outside a
    pass also needs `TIMESTAMP_QUERY_INSIDE_ENCODERS`, and a stamp inside a pass
    `TIMESTAMP_QUERY_INSIDE_PASSES`: without them, those stamps are not written.
  - The stamps cost GPU time at the end of each frame. Do not compare a frame time with the
    switch against a frame time without it.
  - At the end of each frame the helper resolves the stamps into one of three staging buffers.
    It reads a buffer when its map is done, a few frames later, and it never waits for the GPU.
    A frame that finds all three buffers busy is not timed.
  - The numbers come in three places. Each mark (`nirender.streamMark(text)` live, or
    `--marks-every` in a replay) prints a `gpu:` line for the timed frames since the mark before.
    The counts at the end of a session or a replay print the `gpu:` line of all timed frames, then
    `gpu by part` (the parts of `host/src/player/items.rs`: the game's draws before, in and after
    the world, the interface, the views and the extension's parts), `gpu copies and resolves`, and
    `gpu details` (for example each post shader of MGE XE). With `MGE_XE_LOAD_WATCH=1`, each
    `load watch:` line has the GPU frame times that the frame read back: they are of earlier
    frames.
  - The `gpu:` line: the time in the passes; the time of the frame, which is the sum of its parts
    (the GPU's commands without its waits between the parts); the count of timed frames; and the
    span from the first stamp of the frame to its last, with the waits.
  - MGE XE has one more timer with this switch, for its work before the frame (the shadow map
    and the reflection). It waits for the GPU, so it runs in a replay only (RENDERER.md).
- `MGE_XE_LOAD_WATCH=1`: one `load watch: frame N` line for each frame of the helper from a frame
  with no world (a loading screen) to 20 s after the last such frame: the QueryPerformanceCounter
  at the frame's end in ms (the clock of a batch's frame recorder), the frame's interval, its busy
  time, the GPU times read back (with `MGE_XE_GPU_TIME=1`), the uber-shader's draws by cause,
  the stage pipelines given back with their thread time, and the list's pipelines left
  (`host/src/load_watch.rs`; W640). MGE XE adds its own `load watch:` lines (RENDERER.md). Off by
  default.
- `MGE_XE_STAGE_SHADERS=0`: no fragment shader for each stage state of the draws
  (`host/src/stage_shaders.rs`); the world shader's own `fs` (the uber-shader) draws every
  draw. On by default; the A/B and the look test of W293 compare the two.
- `MGE_XE_CORE_MOD_FAULT=world key` (W317's test): the pipeline of the first world key fails
  whatever the world shader's text, a fault that is no core mod's (`world_key_fault` in
  `host/src/lib.rs`). The build of that key with the extension's built-in text fails too, and
  the extension drops no core mod. The other values of the switch are MGE XE's (RENDERER.md).
- `MGE_XE_STAGE_SLOW_MS=<ms>` (W640 part 3's test): the helper's thread sleeps that long before
  each stage pipeline of the list, so that the list ends after the distant statics, as with a cold
  driver (about 30 ms a pipeline). Off by default; the helper prints one line when it is on.
- `MGE_XE_PIPELINE_LIST=<file>`: the list of the stage pipelines of a live session, in place of
  `%LOCALAPPDATA%\MGE XE\numidium-stage-pipelines-<format>-<install>.txt`. The install part is a
  hash of the helper's working folder (the Morrowind folder): each install has one list, which
  a new world shader or a changed core mod keeps (W640 part 1). An install that moves starts
  with no list. The next start makes the pipelines of the list on the helper's thread before
  they are needed; a list that is missing, of another format, or that cannot be written leaves
  each pipeline to its first use.
- `MGE_XE_GRASS_HASH=1`: the helper prints one line for each grass call with the hash of its records (MGE XE's
  RENDERER.md has the form). `tools/instance_ab.py` sets it for its replays.
- `MGE_XE_RUNS_DUMP=1`: the runs of the table of each frame.
- `MGE_XE_DRAW_DUMP=<geometry handle, hex>`: the words of each draw of that geometry.
- `MGE_XE_HELD_DUMP=<folder>`: a mark whose text starts with `held dump ` writes the geometries
  that the helper holds to `<folder>/held-<the rest of the text, spaces as _>.tsv`: a header, then
  one line for each geometry, split by tabs: the serial, the unique id (`-` for the quads of
  particles), the vertices (a count, not bytes), the index entries, `strips` or `list`, the fvf
  in hex, the bones needed, particles (0 or 1), the frame of the last draw (0: never drawn) and
  the frame of the dump (W723 step B). The mark report gets one `held dump:` line. Off when it
  is not set or is empty.
- `MGE_XE_REPLAY_DEBUG=1`: a line for each draw a replay issues, and the values of the
  world's start.

## Since the last release

The last release is v0.5.0 (the tag v0.5.0). Each merge on master after that tag gets a line
here.

- W720 (65049c8): the sweep of the material handles (each 1024 frames) also sends
  `MATERIAL_GONE` for a sent material record that no instance names and that no note found
  since the sweep before. Before, a record went only when one of its textures was freed.

Work that is not merged is not in this list.

## Where the plan is

The plan and the record of each step are kept apart from this repo.
