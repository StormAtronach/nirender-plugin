-- The mod of the plugin akulakhan.dll (Akulakhan, the owner's name since 2026-10-17; nirender
-- before): it loads the DLL and installs it. The Lua module is `akulakhan`; `nirender` stays an
-- alias of it (`package.loaded`), so `include("nirender")` keeps working after this file ran.
--
-- MWSE/config/nirender.json:
--   "mode":  "off" or "live", for every port after the game started; "shadow" with a build
--            of the comparison rig (cargo --features rig). "off" keeps the game code.
--            "shadow" runs the two functions and compares them. "live" runs the Rust code.
--   "early": true installs when this file loads, before the game creates its renderer.
--            It applies "mode" immediately, so the start of the game also runs in that mode.
--            false is the default. It installs at the "initialized" event.
-- A run spec starts the test scenario in nirender/test.lua. The run spec is
-- MWSE/config/nirender_test.json, and tools/run_test.py writes it. Without a run spec this
-- file only installs.

-- The pictures of a test run that ask for no step of the scenario, with or without the plugin.
-- `plugin` is the plugin's table, nil in a run without it.
local function testPictures(spec, plugin)
    -- A picture that a mod asks for before the first frame (`--early-picture` of
    -- run_own_device.py): MGE XE keeps the request until the renderer has a frame.
    if spec and spec.earlyPicture then
        local ok, problem = pcall(mge.saveScreenshot, { path = spec.earlyPicture })
        mwse.log("[nirender] early picture %s: %s %s", spec.earlyPicture, tostring(ok), tostring(problem or ""))
    end

    -- The first frames after a game load (`--after-load-pictures` of run_own_device.py): a
    -- picture at the event "loaded", then one every 0.1 s, 20 of them, as after-load-NN.png in
    -- the folder of the run (NN in tenths of a second).
    if spec and spec.afterLoadPictures and spec.dir then
        -- The harness's view of mge: in an engine-reference run, the engine's own picture (W486).
        local view = require("nirender.mgeview").of(spec)
        event.register("loaded", function()
            local n = 0
            local function take()
                view.saveScreenshot({ path = string.format("%s/after-load-%02d.png", spec.dir, n) })
                n = n + 1
            end
            take()
            timer.start({ type = timer.real, duration = 0.1, iterations = 20, callback = take })
            if not plugin then
                return
            end
            -- The work of the distant statics in the first frames: the places "not on the GPU".
            plugin.tune("statics report at-load")
            timer.start({ type = timer.real, duration = 0.3, callback = function() plugin.tune("statics report load+0.3s") end })
            timer.start({ type = timer.real, duration = 2.0, callback = function() plugin.tune("statics report load+2s") end })
        end)
    end
end

-- The Lua shapes of the debug views (W323): `nirender.debug.line(a, b [, options])`,
-- `box(min, max [, options])`, `sphere(centre, radius [, options])` and `clear([tag])`. A place
-- is a value with the numbers x, y and z (a tes3vector3, or a table), in world units. The
-- options, all optional: `color = { r, g, b }` from 0 to 1 (white), `seconds` (0: this frame
-- only), `onTop` (over everything; else tested against the frame's depth) and `tag` (a string
-- for `clear(tag)`). These functions check the arguments, raise an error that names the call
-- and the argument, and send one record through the plugin's `debug.shape`, which returns
-- false when it dropped the shape past the limit of the Lua segments of the frame, else true.
local function addDebugShapes(debug)
    local function fail(call, text)
        -- Level 0: the checks run at several depths, so the text names the call itself.
        error(string.format("nirender.debug.%s: %s", call, text), 0)
    end
    local function number(call, name, value)
        if type(value) ~= "number" then
            fail(call, string.format("%s must be a number, not %s", name, type(value)))
        end
        return value
    end
    local function place(call, name, value)
        local kind = type(value)
        if kind ~= "table" and kind ~= "userdata" then
            fail(call, string.format("%s must be a place with x, y and z, not %s", name, kind))
        end
        return number(call, name .. ".x", value.x), number(call, name .. ".y", value.y), number(call, name .. ".z", value.z)
    end
    local function tagOf(call, value)
        if value ~= nil and type(value) ~= "string" then
            fail(call, string.format("tag must be a string, not %s", type(value)))
        end
        return value
    end
    local function options(call, value)
        if value == nil then
            return false, nil, 0, 1, 1, 1
        end
        if type(value) ~= "table" then
            fail(call, string.format("options must be a table, not %s", type(value)))
        end
        local r, g, b = 1, 1, 1
        if value.color ~= nil then
            if type(value.color) ~= "table" then
                fail(call, string.format("options.color must be a table { r, g, b }, not %s", type(value.color)))
            end
            r = number(call, "options.color[1]", value.color[1])
            g = number(call, "options.color[2]", value.color[2])
            b = number(call, "options.color[3]", value.color[3])
        end
        local seconds = 0
        if value.seconds ~= nil then
            seconds = number(call, "options.seconds", value.seconds)
        end
        return value.onTop == true, tagOf(call, value.tag), seconds, r, g, b
    end

    function debug.line(a, b, opts)
        local ax, ay, az = place("line", "a", a)
        local bx, by, bz = place("line", "b", b)
        local onTop, tag, seconds, r, g, blue = options("line", opts)
        return debug.shape(1, onTop, tag, seconds, r, g, blue, ax, ay, az, bx, by, bz)
    end

    function debug.box(min, max, opts)
        local ax, ay, az = place("box", "min", min)
        local bx, by, bz = place("box", "max", max)
        local onTop, tag, seconds, r, g, blue = options("box", opts)
        return debug.shape(2, onTop, tag, seconds, r, g, blue, ax, ay, az, bx, by, bz)
    end

    function debug.sphere(centre, radius, opts)
        local x, y, z = place("sphere", "centre", centre)
        local size = number("sphere", "radius", radius)
        local onTop, tag, seconds, r, g, blue = options("sphere", opts)
        return debug.shape(3, onTop, tag, seconds, r, g, blue, x, y, z, size, 0, 0)
    end

    function debug.clear(tag)
        return debug.shape(4, false, tagOf("clear", tag), 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    end
end

local nirender = include("akulakhan")
if not nirender then
    -- A reference run without the plugin (`noPlugin` in the run spec): the scenario runs with
    -- the stand-in table, and the game runs no code of the plugin.
    local ok, spec = pcall(mwse.loadConfig, "nirender_test")
    if ok and spec and spec.noPlugin then
        local standIn = require("nirender.noplugin")
        package.loaded["nirender"] = standIn
        mwse.log("[nirender] no plugin: akulakhan.dll is not loaded, as the run spec asks; the scenario runs with the stand-in table")
        testPictures(spec, nil)
        event.register("initialized", function()
            require("nirender." .. spec.scenario)(standIn, spec)
        end)
        return
    end
    mwse.log("[nirender] akulakhan.dll not loaded. If you use a mod manager, check that it did not leave .dll files out.")
    return
end
package.loaded["nirender"] = nirender
addDebugShapes(nirender.debug)

local config = mwse.loadConfig("nirender", { mode = "off", early = false, captureKey = "f11", overlayKey = "f10", offNotice = true })

local spec = nil
do
    local ok, result = pcall(mwse.loadConfig, "nirender_test")
    if ok then spec = result end
end
-- The runner fails a run without the plugin on this line (tools/run_own_device.py).
if spec and spec.noPlugin then
    mwse.log("[nirender] ERROR: akulakhan.dll is loaded in a run whose spec asks for no plugin")
end

-- A test run in the background (`background` in the run spec). The runner stages MWSE.json
-- with `RunInBackground = true` for such a run (tools/session.py). With that setting MWSE keeps
-- the game's focus flag set and makes the main loop see the game's window as the active one.
-- Without it the game runs a few frames a minute out of the foreground, and the run stalls.
if spec and spec.background then
    ---@diagnostic disable-next-line: undefined-field  (MWSE's core/initialize.lua defines it)
    if mwse.getConfig("RunInBackground") then
        mwse.log("[nirender] background run: MWSE's RunInBackground is on")
    else
        mwse.log("[nirender] background run: MWSE's RunInBackground is OFF; the game idles out of the foreground")
    end
end

testPictures(spec, nirender)

local early = config.early
local startMode = config.mode
if spec then
    early = spec.startMode ~= nil
    startMode = spec.startMode or "off"
end

-- The game has the Direct3D 8 of the plugin, and no Direct3D device. The Rust code is then
-- the only renderer: it must be on before the game makes its renderer, with the link to the
-- host program and with all of its facts and kinds in use.
local ownDevice = nirender.ownDevice()
if ownDevice then
    early = true
    startMode = "live"
end

mwse.log("[nirender] version %s, %d ports, mode %s, early %s, test spec %s, renderer at load 0x%x", nirender.version,
    nirender.ports, startMode, tostring(early), spec and "present" or "absent", nirender.renderer())

local function install()
    local ok, message = nirender.install(spec and spec.logFile or nil)
    mwse.log("[nirender] install: %s", message)
    return ok
end

local installed = false
if early then
    installed = install()
    if installed then nirender.setMode("*", startMode) end
end
if ownDevice and installed then
    local ok, message = nirender.link()
    mwse.log("[nirender] own device, link: %s (%s)", tostring(ok), message)
    mwse.log("[nirender] own device, textures through the link: %s, facts %s, kinds %s", tostring(nirender.linkTextures(true)),
        tostring(nirender.linkUseFacts(4261413630)), tostring(nirender.linkUseKinds(15)))
elseif ownDevice then
    -- The renderer is refused for this session. When the plugin changed the game's code (a
    -- port cannot run as Rust), MGE XE closes the game when it asks for its Direct3D 8, and
    -- this message is not reached. Else the game runs on its own Direct3D 8, and the player
    -- sees why. When an option of the Morrowind Code Patch
    -- is the cause, the message names it and says whether it is on (MWSE reads the options
    -- that the Code Patch installed).
    local causes = {}
    for _, option in ipairs(nirender.refusalOptions and nirender.refusalOptions() or {}) do
        local on = tes3.hasCodePatchFeature(option.id)
        local state = on == true and "on" or (on == false and "off" or "unknown")
        causes[#causes + 1] = string.format("the Morrowind Code Patch option \"%s\" (%s)", option.name, state)
        mwse.log("[nirender] the renderer is refused because of the Morrowind Code Patch option \"%s\" (feature %d), which is %s", option.name, option.id, state)
    end
    local cause = nirender.refusalCause and nirender.refusalCause() or "not known"
    -- The message box names the first cause; the log has all of them.
    local parts = {}
    for part in (cause .. "; "):gmatch("(.-); ") do
        parts[#parts + 1] = part
    end
    local shown = #parts > 1 and string.format("%s; and %d more", parts[1], #parts - 1) or cause
    local message = string.format("MGE XE: the wgpu renderer is off for this session. The cause: %s. See MWSE.log, and the lines of mgeXE.log that start with \"nirender: \", in the Morrowind folder.", shown)
    -- A test run stops at this line, not at the end of its budget.
    if spec and spec.progressFile then
        local f = io.open(spec.progressFile, "ab")
        if f then
            f:write("[nirender] REFUSED: ", cause, "\n")
            f:close()
        end
    end
    if #causes > 0 then
        message = string.format("MGE XE: the wgpu renderer is off for this session. The cause is %s: change it with the Code Patch, or tell us. See the lines of mgeXE.log that start with \"nirender: \", in the Morrowind folder.",
            table.concat(causes, " and "))
    end
    event.register("loaded", function()
        tes3.messageBox(message)
    end, { doOnce = true })
end

-- The scan code of a key of the configuration, by its name in tes3.scanCode: the case of
-- the name does not matter (the table has "F10" and "a"). No code for "none"; a name that
-- the table does not have goes into the log.
local function keyOf(setting, value)
    local name = tostring(value or "none"):lower()
    if name == "none" then return nil end
    for key, code in pairs(tes3.scanCode) do
        if key:lower() == name then return code end
    end
    mwse.log("[nirender] %s = \"%s\" is not a key name of tes3.scanCode: no key for it", setting, tostring(value))
end

-- A capture of the next frames for a bug report: the key of the configuration ("none" for
-- no key) writes nirender-<date>.nircap into the folder nirender-captures of the game folder
-- (the plugin makes the folder), so that the captures stay out of the game folder's root.
local captureKey = ownDevice and installed and keyOf("captureKey", config.captureKey)
if captureKey then
    event.register("keyDown", function(e)
        if e.keyCode ~= captureKey or e.isAltDown or e.isControlDown or e.isShiftDown then return end
        local path = string.format("nirender-captures\\nirender-%s.nircap", os.date("%Y%m%d-%H%M%S"))
        local ok, problem = nirender.capture(path, 0, 3)
        tes3.messageBox(ok and ("nirender: 3 frames go into " .. path) or ("nirender: no capture: " .. tostring(problem)))
    end)
end

-- The debug overlay of the renderer (the frame rate, the long frames, the memory of the game
-- and of the renderer): the key of the configuration turns it on and off ("none" for no key).
local overlayKey = ownDevice and installed and keyOf("overlayKey", config.overlayKey)
if overlayKey then
    event.register("keyDown", function(e)
        if e.keyCode ~= overlayKey or e.isAltDown or e.isControlDown or e.isShiftDown then return end
        nirender.overlay()
    end)
end
mwse.log("[nirender] keys: capture %s, overlay %s", tostring(captureKey or "none"), tostring(overlayKey or "none"))

-- Plan C17: the stand-in change notifier for Lua writes, until the plugin's own notifier (the
-- optimization phase). NIRENDER_NOTIFIER=0 leaves it out (an A/B of its cost).
if ownDevice and installed and os.getenv("NIRENDER_NOTIFIER") ~= "0" then
    event.register("initialized", function()
        dofile("Data Files\\MWSE\\mods\\nirender\\notifier.lua")
    end)
end

-- The failure path of the renderer: the autosave and the message box when the helper stops.
if ownDevice and installed then
    dofile("Data Files\\MWSE\\mods\\nirender\\failure.lua")
end

event.register("initialized", function()
    nirender.loadingDone()
    if installed then
        -- It is possible that other mods changed the game code after this file loaded.
        nirender.recheck()
    elseif spec or startMode ~= "off" then
        installed = install()
        if not installed then return end
        if not spec then nirender.setMode("*", startMode) end
    else
        -- The wgpu renderer is not in use, and no test asks for the ports: the plugin does
        -- nothing. With its detours on the 301 functions of the renderer and its recorder on
        -- the device, each call of the game would go through code of the plugin for no use,
        -- and the game would be slower.
        mwse.log("[nirender] idle: the wgpu renderer is not in use (see mgeXE.log); nothing installed")
        -- The player sees it one time after a load. The cases: MGE XE is off
        -- (runtime.disabled of mgeXE.toml); MGE XE chose the game without its renderer and
        -- wrote the cause into mgeXE.log; or the d3d8.dll of the game folder is not MGE XE's
        -- or is from an older MGE XE, so it has no NirenderD3D8, and mgeXE.log can be missing
        -- or old. "offNotice": false in the configuration stops the message.
        if config.offNotice ~= false then
            event.register("loaded", function()
                tes3.messageBox("MGE XE: the renderer is not in use. If you turned MGE XE off and want to use it again, close the game. Then start MGEXEgui.exe and untick \"Disable MGE in-game\" on the In-Game tab. If not, see mgeXE.log for the cause.")
            end, { doOnce = true })
        end
    end
    if spec then
        -- The scenario is "test", "perf" or "video".
        require("nirender." .. spec.scenario)(nirender, spec)
    end
end)
