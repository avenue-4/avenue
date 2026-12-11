-- scenarios/golden/road_drag_preview.lua: a road dragged with the button held, in the original
-- and in the port (tools/sc4golden.py). In a new small Timbuktu tile, paused, the road tool by its
-- key ('R', the view's accelerator for the Road command), then a left-button drag along row 32
-- from cell 20 to cell 44 in 40 steps. While the button is down the network tool solves the
-- dragged cells and hands them to its preview (cSC4NetworkTool::AddCellPreview ->
-- cSC4NetworkPreview), a view object of the renderer drawn every frame (B0024). Shots:
--   before  the tool current, the cursor on the first cell, no button
--   mid     halfway through the drag (button still down)
--   end     on the last cell, button still down
--   after   after the release (the road built)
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
use("play")

local function shot(name)
  value("shot_" .. name, port("shot", name))
end

main(function()
  case("golden.road_drag_preview", function()
    if not play_new_city("Timbuktu", "small") then return end
    local x1, x2, z = 20, 44, 32
    -- The closest zoom first; ui_show_cells zooms out until both ends are on screen.
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    local ok, why = ui_show_cells(x1, z - 2, x2, z + 2)
    if not ok then return fail_at(1, "view: " .. tostring(why)) end
    sc4test.key("r")
    ui_settle(5)
    if not wait_until(function() return port("tool") == UIR.NET_TOOL end, 5, 30) then
      return fail_at(1, "road tool: key r gave " .. tostring(port("tool")))
    end
    local sx, sy = ui_cell_point(x1, z)
    if not sx then return fail_at(1, "cell " .. x1 .. "," .. z .. ": " .. tostring(sy)) end
    sc4test.mouse(sx, sy)
    ui_settle(4)
    frames(10)
    shot("before")
    frames(2)
    ok, why = sc4test.map_drag(x1, z, x2, z, "left", 40)
    if not ok then return fail_at(1, "drag: " .. tostring(why)) end
    -- One op per frame: the press, then a move each frame; the release one frame after the last.
    frames(21)
    shot("mid")
    frames(19)
    shot("end")
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    frames(10)
    shot("after")
    value("roads", count("Network", x1, z, x2, z) or "nil")
    call("Cancel")
    ui_settle(5)
    leave_city()
  end)
end)
