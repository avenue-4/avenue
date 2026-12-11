-- scenarios/regress/mega_08_water_mega_network.lua: Extensive pipe grid with pumps, towers and a treatment plant under a dense city; 4 months.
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

MG.run("mega_08_water_mega_network", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "coal", "gas" }, pumps = 8, towers = 8, treatment = true, zone = MG.mixed_zone })
  MG.civic({ "pump", "pump", "tower", "tower", "treatment", "clinic", "school" }, { z = 50 })
  MG.months(4, "m")
  if MG.snap then
    value("pipes", tostring(MG.snap.pipes))
    value("watered", tostring(MG.snap.watered))
    value("water_cap", tostring(MG.snap.water_cap))
    MG.soft(snapnum(MG.snap, "water_cap") > 0, "water_capacity_positive")
    MG.soft(snapnum(MG.snap, "pipes") > 0, "pipes_laid")
  end
  MG.close()
 end)

finish()
