-- scenarios/golden/advisor_faces.lua: the advisor heads of the Mayor mode's Advisors panel, in the
-- original and in the port (tools/sc4golden.py). The info panel's button 0x49edf9b7 is
-- ShowMayorSubPanel's advisors panel (cSC4View3DWin::ShowMayorSubPanel 0x10078ad68 compares it
-- at 0x10078adb6); each of its seven slots is a cSC4AdvisorUIImageWinProc that draws the
-- advisor's animated S3D head (DoPaint 0x1002dd8ec). Paused, so only the heads move. Shots:
--   advisors   the panel open, after the heads' first animation frames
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

local MAYOR, ADVISORS = "0xc988bc79", "0xe9889775/0x49edf9b7"

main(function()
  case("golden.advisor_faces", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(SETTLE or 30)
    local ok, why = ui_route_open({ MAYOR, ADVISORS })
    if not ok then return fail_at(1, "advisors panel: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    frames(60)
    value("shot_advisors", port("shot", "advisors"))
    frames(2)
    leave_city()
  end)
end)
