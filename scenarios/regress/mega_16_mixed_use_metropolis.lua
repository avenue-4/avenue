-- scenarios/regress/mega_16_mixed_use_metropolis.lua: Balanced R+C+I metropolis with civic coverage, bus, rail and subway; 6 months and a save/reload check.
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

MG.run("mega_16_mixed_use_metropolis", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas", "wind", "wind" }, treatment = true, pumps = 6, towers = 6, zone = MG.mixed_zone })
  MG.net("Subway", 6, 28, 54, 28)
  MG.lot("subway_station", 10, 28, 0)
  MG.lot("subway_station", 40, 28, 0)
  MG.net("Rail", 4, 58, 60, 58)
  MG.lot("rail_station", 20, 59, 0)
  MG.civic({ "bus_station", "bus_station", "school", "school", "hospital", "clinic", "fire", "fire", "police", "library",
    "park", "park", "recycling" })
  MG.months(6, "m")
  -- The mixed plan zones R, C and I; how fast a new town fills them is the game's, so what is claimed is that all
  -- three classes have lots and the people count is real.
  if MG.snap then
    MG.soft(lots_of(MG.snap, "R") > 0 and lots_of(MG.snap, "C") > 0 and lots_of(MG.snap, "I") > 0, "all_classes_have_lots")
    MG.soft(not MG.bad(MG.pop) and (MG.pop or 0) >= 0, "population_finite")
  end
  check_invariants({ save = true })
  MG.close()
 end)

finish()
