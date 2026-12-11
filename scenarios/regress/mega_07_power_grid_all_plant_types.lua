-- scenarios/regress/mega_07_power_grid_all_plant_types.lua: All power plant types on one grid; capacity and upkeep; 3 months.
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

MG.run("mega_07_power_grid_all_plant_types", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas", "oil", "solar", "wind", "wind", "Up4x5_NuclearPowerPlant",
    "Up4x4_HydrogenPowerPlant", "wte" }, zone = MG.mixed_zone })
  local e0 = 0
  MG.months(3, "m")
  if MG.snap then
    local prod, cons = snapnum(MG.snap, "power_prod"), snapnum(MG.snap, "power_cons")
    value("power.prod", prod)
    value("power.cons", cons)
    value("power.plants", tostring(MG.snap.power_plants))
    MG.soft(prod > 0, "capacity_positive")
    MG.soft(prod >= cons, "capacity_covers_load")
    MG.soft(snapnum(MG.snap, "power_plants") >= 4, "several_plants_counted")
  end
  MG.close()
 end)

finish()
