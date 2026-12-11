-- scenarios/golden/pipe_surface_view.lua: a water pipe in the normal (surface) view, in the
-- original and in the port (tools/sc4golden.py). In a new small Timbuktu tile, paused, a pipe
-- along row 32 from cell 20 to cell 44 (PlaceNetwork Pipe), no tool current. The original draws
-- nothing of an underground occupant in the surface view: the model maker hides every occupant
-- the view filter leaves out, and the pipe's trench and walls only show in the underground view
-- (B0019). Shots:
--   before  the tile before the pipe
--   after   the same camera after the pipe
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
  case("golden.pipe_surface_view", function()
    if not play_new_city("Timbuktu", "small") then return end
    local x1, x2, z = 20, 44, 32
    -- The closest zoom first; ui_show_cells zooms out until both ends are on screen.
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    local ok, why = ui_show_cells(x1, z - 2, x2, z + 2)
    if not ok then return fail_at(1, "view: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    ui_settle(4)
    frames(20)
    shot("before")
    frames(2)
    if not step_net("Pipe", x1, z, x2, z, "pipe") then return end
    value("pipes", count("Network", x1, z, x2, z) or "nil")
    frames(20)
    shot("after")
    frames(2)
    leave_city()
  end)
end)
