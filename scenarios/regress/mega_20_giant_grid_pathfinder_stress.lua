-- scenarios/regress/mega_20_giant_grid_pathfinder_stress.lua: 40x40 road grid joining a residential north to commercial/industrial south with bus and subway; 4 months.
-- Lua 5.0 only; the MG.* harness is scenarios/lua/mega.lua (tolerant placement wrappers; every MG.soft claim is an
-- expect, plus the date, NaN, crash and city invariants checks).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("mega")

MG.run("mega_20_giant_grid_pathfinder_stress", function()
  if not MG.city() then return end
  MG.grid({ x1 = 8, z1 = 12, x2 = 50, z2 = 52, plants = { "coal", "gas" }, zone = function(i, j)
    if j < 3 then return 3 end
    if i < 4 then return 6 end
    return 8
  end })
  MG.net("Avenue", 26, 12, 26, 52)
  MG.net("Avenue", 8, 30, 50, 30)
  MG.net("Subway", 8, 36, 50, 36)
  MG.lot("subway_station", 14, 36, 0)
  MG.lot("subway_station", 40, 36, 0)
  MG.lot("bus_station", 20, 31, 0)
  MG.lot("bus_station", 34, 31, 0)
  MG.lot("bus_station", 20, 53, 0)
  MG.months(4, "m")
  MG.soft(not MG.bad(MG.pop), "population_finite")
  if MG.snap then
    MG.soft(lots_of(MG.snap, "R") > 0 and lots_of(MG.snap, "C") > 0 and lots_of(MG.snap, "I") > 0, "all_classes_have_lots")
  end
  MG.close()
 end)

finish()
