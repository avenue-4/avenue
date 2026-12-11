-- scenarios/ui/god_tree_brush.lua: the God mode tree brush on a new tile (B0376). In a tile not
-- yet founded the main panel shows the God tab; its terraform button 0x49e95d2b opens the
-- secondary menu 0x49923239, whose button 0x899231e6 is the forest brush: DoLandscapeMenu
-- (0x10078c690) does ApplyDefaultTerrainBrush(6, true) (0x100790b4a) -> GetBrushExemplarID(6)
-- = 0x2a31304e (the "FloraBrush" exemplar of SimCity_1.dat) -> InvokeLandscapeTool, a
-- cSC4ViewInputControlTerrainScrubber. Dragging it applies brush function 1, BrushFnFlora
-- (0x100732a0e), which plants with AddNewFloraOccupantAt(0, ...). The other God catalogs
-- (mountains 0xc99231da, valleys 0x152231f3, level/smooth 0x29923215, animals 0x6a3d638c) hold
-- no flora brush. Values: the tool, the flora of the dragged block before and after.
-- Arguments: steps:<n> (drag steps, default 40).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

local TERRAFORM, FOREST = "0x49e95d2b", "0x899231e6"

main(function()
  case("ui.god_tree_brush", function()
    if not (sc4test and sc4test.map_drag and sc4test.map_point) then return skip("no sc4test map entries") end
    if not open_region("Timbuktu") then return end
    if not new_city("small") then return end
    call("SimSpeedPause")
    frames(30)
    local ok, why = ui_do("click:" .. TERRAFORM)
    value("click_terraform", ok and "ok" or tostring(why))
    frames(5)
    ok, why = ui_do("click:" .. FOREST)
    value("click_forest", ok and "ok" or tostring(why))
    ui_settle(5)
    value("tool", tostring(port("tool")))
    local x1, z1, x2, z2 = 20, 20, 30, 30
    local n0 = count("Flora", x1, z1, x2, z2) or 0
    value("flora.before", n0)
    ok, why = ui_show_cells(x1, z1, x2, z2)
    if not ok then value("view", tostring(why)) return end
    local sx, sy = ui_cell_point(x1, z1)
    sc4test.mouse(sx, sy)
    ui_settle(2)
    ok, why = sc4test.map_drag(x1, z1, x2, z2, "left", argnum("steps", 40))
    value("drag", ok and "ok" or tostring(why))
    ui_settle(5)
    local n1 = count("Flora", x1, z1, x2, z2) or 0
    value("flora.after", n1)
    expect(n1 > n0, "the God forest brush planted nothing (" .. n0 .. " -> " .. n1 .. ")")
  end)
end)
