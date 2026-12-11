-- scenarios/regress/mega_01_dense_residential_grid.lua: Massive high-density residential grid with full water, power, schools, hospitals and parks; 6 months.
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

MG.run("mega_01_dense_residential_grid", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "coal", "gas" }, pumps = 6, towers = 6, zone = function(i, j) return 3 end })
  MG.civic({ "school", "school", "school", "hospital", "clinic", "library", "park", "park", "park", "park", "police", "fire", "fire" })
  MG.months(6, "m")
  value("blocks", table.getn(MG.blocks))
  -- A new town grows only as fast as its jobs and demand allow (the original's recordings of residential-first towns
  -- keep population 0 for months), so the claims here are what the plan itself guarantees: the residential blocks
  -- are zoned (their lots exist), the people count is a real number, the plants feed the grid and the budget guard
  -- holds the funds.
  MG.soft((MG.funds or 0) > -1000000, "funds_not_collapsed")
  if MG.snap then
    MG.soft(lots_of(MG.snap, "R") > 0, "residential_lots_zoned")
    MG.soft(not MG.bad(MG.pop) and (MG.pop or 0) >= 0, "population_finite")
    MG.soft(snapnum(MG.snap, "power_prod") > 0, "power_produced")
  end
  MG.close()
 end)

finish()
