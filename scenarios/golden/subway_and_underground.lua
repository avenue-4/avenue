-- scenarios/golden/subway_and_underground.lua: a road with pipes, a subway line and two subway
-- stations in a new small Timbuktu tile, seen on the surface and in the two underground views, in
-- the original and in the port (tools/sc4golden.py). The views are switched with the game's own
-- tool commands (PipesTool, SubwayTool; Cancel leaves the view), as in
-- scenarios/regress/econ_10_underground_pipe_subway_view.lua. Paused. Shots:
--   surface              the road, stations and tower, nothing underground drawn
--   pipes-underground    the pipe tool's view
--   subway-underground   the subway tool's view
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("play")

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

-- Switches to the view of one underground tool, shoots it and leaves it.
local function underground(command, name)
  must(command)
  ui_settle(5)
  value("tool." .. name, tostring(port("tool")))
  sc4test.mouse(1000, 20)
  ui_settle(4)
  shot(name)
  call("Cancel")
  ui_settle(5)
end

main(function()
  case("golden.subway_and_underground", function()
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    step_net("Road", 20, 32, 44, 32, "road")
    step_net("Pipe", 20, 30, 44, 30, "pipe")
    step_net("Pipe", 32, 26, 32, 38, "pipe_cross")
    step_net("Subway", 20, 33, 44, 33, "subway")
    step_net("Subway", 36, 33, 36, 40, "subway_branch")
    step_lot("subway_station", 23, 33, 0, "station_west")
    step_lot("subway_station", 41, 33, 0, "station_east")
    step_lot("tower", 32, 26, 0, "tower")

    sc4test.mouse(1000, 20)
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    call("SetViewTarget", "cell", 32, 33)
    frames(5)
    shot("surface")
    underground("PipesTool", "pipes-underground")
    underground("SubwayTool", "subway-underground")
    leave_city()
  end)
end)
