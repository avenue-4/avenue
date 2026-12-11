-- scenarios/golden/zones_and_zots.lua: the nine R, C and I zones along a road in a new small
-- Timbuktu tile, in the original and in the port (tools/sc4golden.py): the zone colours and
-- arrows, then the zot icons of lots with no power and no water, then the same lots once a coal
-- plant, pipes and a water tower are in. Every shot is taken paused. Shots:
--   zones-raw      just zoned, no time passed
--   zones-zots     after one game month with no power and no water
--   zones-powered  after the plant and the water, one more month
-- Arguments: those of the prelude and of play.lua (month_frames, snap_day).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

main(function()
  case("golden.zones_and_zots", function()
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    step_net("Road", 8, 30, 52, 30, "road")
    -- North of the road: R low/medium/high, then C low/medium/high.
    step_zone(1, 10, 26, 15, 29)
    step_zone(2, 17, 26, 22, 29)
    step_zone(3, 24, 26, 29, 29)
    step_zone(4, 31, 26, 36, 29)
    step_zone(5, 38, 26, 43, 29)
    step_zone(6, 45, 26, 50, 29)
    -- South of it: agriculture, medium and high industry.
    step_zone(7, 10, 31, 21, 34)
    step_zone(8, 23, 31, 34, 34)
    step_zone(9, 36, 31, 50, 34)

    sc4test.mouse(1000, 20)
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    for _ = 1, 2 do call("ZoomOut") frames(3) end
    call("SetViewTarget", "cell", 29, 30)
    frames(5)
    shot("zones-raw")

    value("month1", tostring(advance_month()))
    shot("zones-zots")

    step_lot("coal", 6, 26, 0, "plant")
    step_net("Pipe", 10, 29, 52, 29, "pipe_north")
    step_net("Pipe", 10, 32, 50, 32, "pipe_south")
    step_net("Pipe", 30, 29, 30, 32, "pipe_link")
    step_lot("tower", 52, 29, 0, "tower")
    value("month2", tostring(advance_month()))
    shot("zones-powered")
    leave_city()
  end)
end)
