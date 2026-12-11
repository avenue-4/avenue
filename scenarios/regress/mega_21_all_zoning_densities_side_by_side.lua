-- scenarios/regress/mega_21_all_zoning_densities_side_by_side.lua: All 9 zone types in distinct serviced districts of one city; 4 months.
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

MG.run("mega_21_all_zoning_densities_side_by_side", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas", "coal" }, zone = function(i, j)
    local col = math.floor(i / 3)
    local row = math.floor(j / 2)
    if col > 2 then col = 2 end
    if row > 2 then row = 2 end
    return row * 3 + col + 1
  end })
  MG.civic({ "school", "clinic", "fire", "police", "park" })
  MG.months(4, "m")
  if MG.snap then
    value("lots.R", lots_of(MG.snap, "R"))
    value("lots.C", lots_of(MG.snap, "C"))
    value("lots.I", lots_of(MG.snap, "I"))
    MG.soft(lots_of(MG.snap, "R") > 0, "residential_districts_have_lots")
  end
  MG.close()
 end)

finish()
