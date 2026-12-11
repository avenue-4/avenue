-- scenarios/golden/options_dialogs.lua: the Play Options and Graphic Options dialogs of the city
-- view, in the original and in the port (tools/sc4golden.py). Each is opened the way a player does
-- (the main panel's "..." button shows the options strip, then the strip's gear or monitor button;
-- cSC4View3DWin::ProcessCommand 0x10078e2e0, cases 0x6a935e2a and 0x6a935e2d) and closed with
-- Cancel (id 0x6a57da48 in both dialogs, HandleControlMessage 0x1003a357e; EndDialog 0x1003a2dbe
-- ends the modal loop and destroys the window), so the second shot shows the city with nothing of
-- the dialog left. Paused. Shots:
--   play_open      Play Options open
--   play_closed    after Cancel
--   graphic_open   Graphic Options open
--   graphic_closed after Cancel
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

local OPTIONS_STRIP = "0x8988bc94"   -- the main panel's "..." button
local STRIP_PLAY = "0xca58ebb7"      -- the strip's gear button (Play Options)
local STRIP_GRAPHIC = "0x098f4f6c"   -- the strip's monitor button (Graphic Options)
local CANCEL = "0x6a57da48"
-- The options strip's open state: a window the "..." click creates under the main panel
-- (0x6a5e44b6). It stays after a dialog of the strip closes, in both binaries, and covers the
-- "..." button, so the strip is still open for the next round.
local STRIP_OPEN = "0x0000aaaa"

-- Whether the window tree holds a window with this id.
local function in_ui_tree(id)
  local t = port("ui_tree")
  return t ~= nil and string.find(t, " " .. id .. " ", 1, true) ~= nil
end

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

-- Opens one dialog from the options strip (opening the strip first unless it is still open),
-- shoots it, cancels it and shoots the city again.
local function round(label, button)
  local ok, why
  if not in_ui_tree(STRIP_OPEN) then
    ok, why = ui_do("click:" .. OPTIONS_STRIP)
    if not ok then return fail_at(1, label .. " options strip: " .. tostring(why)) end
    sc4test.mouse(0, 0)
    ui_settle(4)
  end
  ok, why = ui_do("click:" .. button)
  if not ok then return fail_at(1, label .. " button: " .. tostring(why)) end
  sc4test.mouse(1000, 20)
  shot(label .. "_open")
  ok, why = ui_do("click:" .. CANCEL)
  if not ok then return fail_at(1, label .. " cancel: " .. tostring(why)) end
  sc4test.mouse(1000, 20)
  ui_settle(10)
  if ui_modal_nest() ~= 0 then
    return fail_at(1, label .. ": a modal dialog is still open after Cancel")
  end
  shot(label .. "_closed")
  return true
end

main(function()
  case("golden.options_dialogs", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    if not round("play", STRIP_PLAY) then return end
    if not round("graphic", STRIP_GRAPHIC) then return end
    frames(2)
    leave_city()
  end)
end)
