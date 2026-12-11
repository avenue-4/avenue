-- scenarios/lua/zoning.lua: the base of the zoning differential scenarios (scenarios/diff/zoning_*.lua).
-- Loaded with use("zoning") after the prelude. Founds the city of diff/growth.lua (Timbuktu, small tile,
-- a coal plant at 9..12 x 2..5: zones conduct power into it), then plays a plan (play.lua run_plan: one
-- snapshot a month with demand, lots per state, power) and counts buildings per zone box.
-- The shared setup is growth.lua's (U10); nothing here chooses where a developer builds.
use("play")

ZN = { boxes = {} }

--- The plant, one road column at x = 11 from z = 6, the way growth.lua lays them. Call from stage 0.
function zn_base(ox, oz)
  ox, oz = ox or 0, oz or 0
  step_lot("coal", 9 + ox, 2 + oz, 0, "plant")
  step_net("Road", 11 + ox, 6 + oz, 11 + ox, 40 + oz, "road")
end

--- PlaceZone of a named box; the box is counted every month (`zn_count`).
function zn_zone(name, zone, x1, z1, x2, z2)
  step_zone(zone, x1, z1, x2, z2, "zone." .. name)
  ZN.boxes[name] = { x1, z1, x2, z2 }
end

--- value lines: buildings per box (the original's GetOccupantCount, readable on both sides).
function zn_count(tag)
  for name, b in pairs(ZN.boxes) do
    value(tag .. ".bld." .. name, count("Building", b[1], b[2], b[3], b[4]))
  end
end

--- Runs `plan` (play.lua) inside a founded city; a stage named "count" is added at the end of every month.
function zn_run(name, plan)
  main(function()
    case("diff.zoning." .. name, function()
      if not play_new_city(argval("region", "Timbuktu"), "small") then return end
      plan.months = plan.months or 6
      plan.expect = plan.expect or function() end
      local inner = plan.expect
      plan.expect = function(s)
        zn_count("final")
        inner(s)
      end
      table.insert(plan.stages, 1, { name = "base", at = 0, run = function() zn_base(0, 0) end })
      table.insert(plan.stages, { name = "count", at = 0, every = 1, run = function(s, m) zn_count(string.format("m%02d", m)) end })
      run_plan(plan)
      if not argval("stay") then leave_city() end
    end)
  end)
end
