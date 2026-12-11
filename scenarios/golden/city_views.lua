-- scenarios/golden/city_views.lua: the city view of London/Kensington in the original and in the
-- port (tools/sc4golden.py), with the overlays a player sees: the network tool's cell grid and
-- hovered-cell outline (cSC4ViewInputControlNetworkTool::OnMouseMove 0x10038e4ba, the
-- "local_grid" and "local_tile_outline" decal effects), the terraform brush (the mayor raise
-- tool), and the tree and building shadows (cSTEOverlayManager::DrawShadows 0x10072aee0) at each
-- zoom and rotation. Paused, so nothing moves between the two runs. Shots:
--   city            the camera the city was saved with
--   road            the road tool current, the cursor on the view's centre
--   raise           the mayor raise-terrain brush, the cursor on the view's centre
--   rot1..rot3      RotateCW once, twice, three times (then back to rot0)
--   zoom<k>         after ZoomIn to the closest zoom, each ZoomOut step
-- Arguments: those of the prelude, plus tools:1 (only the city and the two tool shots).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

local SETTLE = 30

local function shot(name)
  frames(SETTLE)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

-- The cursor on the view's centre (a hover, no button), as a player points before pressing.
local function hover_centre()
  sc4test.mouse(512, 384)
  ui_settle(4)
  sc4test.mouse(516, 388)
  ui_settle(4)
end

main(function()
  case("golden.city_views", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    shot("city")

    -- The road tool by its key (the view's accelerator maps 'R' to the Road command 0x6a935dc0,
    -- cSC4View3DWin::ProcessCommand 0x10078e2e0 -> a cSC4ViewInputControlNetworkTool of type 0):
    -- the catalog entries are port-only, the key is the same input in both binaries.
    sc4test.key("r")
    ui_settle(5)
    if not wait_until(function() return port("tool") == UIR.NET_TOOL end, 5, 30) then
      return fail_at(1, "road tool: key r gave " .. tostring(port("tool")))
    end
    local ok, why
    hover_centre()
    shot("road")
    call("Cancel")
    ui_settle(5)

    ok, why = ui_tool_button("raise", UIR.TERRAIN_TOOL)
    if not ok then return fail_at(1, "raise tool: " .. tostring(why)) end
    hover_centre()
    shot("raise")
    call("Cancel")
    ui_settle(5)
    sc4test.mouse(1000, 20)
    ui_settle(4)
    if argval("tools") then
      leave_city()
      return
    end

    for r = 1, 3 do
      call("RotateCW")
      shot("rot" .. r)
    end
    call("RotateCW")
    frames(5)

    for _ = 1, 5 do call("ZoomIn") frames(3) end
    shot("zoom5")
    for k = 4, 1, -1 do
      call("ZoomOut")
      shot("zoom" .. k)
    end
    leave_city()
  end)
end)
