-- scenarios/ui/speed_buttons.lua: a player runs the clock with the main panel's speed buttons
-- (B0282). With the city paused (SimSpeedPause), a click on the fast button 0x8998bbdf must run the
-- simulation again: cSC4View3DWin's speed command (ProcessCommand 0x10078e2e0, SimSpeedFast
-- 1788042421) does SetSimSpeed(2) and Resume when paused, then UpdateSpeedButtons (0x100787896),
-- which toggles the button of the current speed. The buttons 0x6a4fbb31 / 0x4a4fbb60 / 0x8998bbdf
-- are the game's UI resources (the same in both binaries); window ids, never pixels.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("ui")

local SLOW, MEDIUM, FAST = "0x6a4fbb31", "0x4a4fbb60", "0x8998bbdf"

local function enabled(t)
  local x, y, w, h, vis, en = sc4test.ui_find(t)
  if x == nil then return nil end
  return en
end

main(function()
  case("ui.speed_buttons", function()
    if not (sc4test and sc4test.click) then return skip("needs the sc4test UI entries") end
    if not play_open_city("Berlin", "Tegel") then return end
    frames(30)
    -- SimSpeedPause toggles the pause; toggle until the date stands still.
    local still = false
    for _ = 1, 2 do
      call("SimSpeedPause")
      frames(10)
      local d0 = sim_day()
      frames(90)
      if sim_day() == d0 then still = true break end
    end
    if not expect(still, "the city could not be paused with SimSpeedPause") then return end
    value("slow_enabled", tostring(enabled(SLOW)))
    value("medium_enabled", tostring(enabled(MEDIUM)))
    value("fast_enabled", tostring(enabled(FAST)))
    if not expect(enabled(FAST) ~= nil, "fast button 0x8998bbdf on screen") then return end
    expect(enabled(SLOW) and enabled(MEDIUM) and enabled(FAST), "the three speed buttons are enabled")
    ui_do("click:" .. FAST)
    local ran = days(2, 60)
    value("fast_runs", ran and "yes" or "no")
    expect(ran, "a click on the fast speed button did not run the clock")
  end)
end)
