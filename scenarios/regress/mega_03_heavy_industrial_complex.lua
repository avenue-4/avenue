-- scenarios/regress/mega_03_heavy_industrial_complex.lua: Dirty/manufacturing industrial district, coal and oil power, rail freight and highway; 5 months.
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

MG.run("mega_03_heavy_industrial_complex", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "coal", "oil" }, zone = function(i, j) return 8 end })
  MG.net("Rail", 4, 49, 58, 49)
  MG.lot("freight_station", 10, 50, 0)
  MG.lot("freight_station", 30, 50, 0)
  MG.net("Highway", 58, 8, 58, 60)
  MG.civic({ "clinic", "fire", "fire", "police", "recycling", "school" }, { z = 54 })
  MG.months(5, "m")
  if MG.snap then
    MG.soft(lots_of(MG.snap, "I") > 0, "industrial_lots_exist")
    value("crime", tostring(MG.snap.crime))
    value("landvalue", tostring(MG.snap.landvalue))
  end
  MG.soft((MG.funds or 0) > -2000000, "budget_stable")
  MG.close()
 end)

finish()
