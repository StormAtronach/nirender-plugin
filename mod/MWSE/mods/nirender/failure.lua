-- The failure path of the renderer (the failure-path design, section 6; the restart design of
-- W849). When the helper numidium.exe has stopped or lost its graphics device, the game has no
-- picture: the game is saved as "numidium-autosave", then a new helper takes over, or the
-- plugin shows its message box, which names the save. The plugin says so through
-- `nirender.hostState()`, which is nil while the helper is well (no table, no garbage), and
-- which says whether to save (the first failure of a series only) and whether a new helper
-- takes over. The save is tried again at each frame for 10 s when the engine refuses it (a
-- load, a menu); with no game loaded there is nothing to save. No save is tried between the
-- `load` event and its `loaded`: a save there could write a game that is only half loaded. The
-- tries wait for the end of the load, in the same 10 s. After a restart the handler stays for
-- the next failure. The plugin shows the box by itself when this file does not ask in 3 s, or
-- asks and does not answer in 15 s.

local nirender = include("nirender")
if not nirender then return end

local FILE = "numidium-autosave"
local RETRY_SECONDS = 10

local failure = nil
local loading = false
local onFrame

local function answer(saveName, why)
    failure = nil
    local text = nirender.failureHandled(saveName, why)
    if text then
        mwse.log("[nirender] %s", text)
        tes3.messageBox(text)
    else
        event.unregister("enterFrame", onFrame)
    end
end

onFrame = function()
    if not failure then
        local state = nirender.hostState()
        if not state then return end
        if not state.save then
            mwse.log("[nirender] the renderer %s: no save, the series has its save", state.word)
            answer(nil, nil)
            return
        end
        failure = { since = os.clock(), tries = 0 }
        mwse.log("[nirender] the renderer %s: the game is saved first", state.word)
    end
    if loading then
        if os.clock() - failure.since > RETRY_SECONDS then
            mwse.log("[nirender] the load did not end in %d s: no save", RETRY_SECONDS)
            answer(nil, "during a load")
        end
        return
    end
    if not tes3.player then
        mwse.log("[nirender] no game is loaded: nothing to save")
        answer(nil, "with no game loaded")
        return
    end
    local name = string.format("Numidium autosave %s", os.date("%Y-%m-%d %H:%M"))
    failure.tries = failure.tries + 1
    if tes3.saveGame({ file = FILE, name = name }) then
        mwse.log("[nirender] the game is saved as %s (\"%s\"), try %d", FILE, name, failure.tries)
        answer(name, nil)
    elseif os.clock() - failure.since > RETRY_SECONDS then
        mwse.log("[nirender] no save was possible in %d s (%d tries)", RETRY_SECONDS, failure.tries)
        answer(nil, "in this state")
    end
end

event.register("enterFrame", onFrame)
-- The lowest priority, so that the handler sees a block of another handler: a blocked load
-- never starts and has no `loaded`. A handler can set `e.block` and go on, without claiming
-- the event.
event.register("load", function(e) loading = not e.block end, { priority = -1000 })
event.register("loaded", function() loading = false end)
-- The main menu: no load runs (a load that failed in the engine has no `loaded`).
event.register("uiActivated", function() loading = false end, { filter = "MenuOptions" })
