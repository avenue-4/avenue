-- scenarios/regress/mega_19_utility_stress_peak_load.lua: City pushed to its power and water capacity, then extra plants and pumps added; recovery without deadlock.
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

MG.run("mega_19_utility_stress_peak_load", function()
  if not MG.city() then return end
  MG.grid({ plants = { "wind" }, pumps = 1, towers = 1, zone = MG.mixed_zone })
  MG.months(3, "stress")
  local un0 = snapnum(MG.snap, "unpowered")
  value("unpowered.stress", un0)
  value("power.stress", snapnum(MG.snap, "power_prod") .. "/" .. snapnum(MG.snap, "power_cons"))
  call("SimSpeedPause")
  local prod0 = snapnum(MG.snap, "power_prod")
  local plants = 0
  if MG.lot("coal", 6, 4, 0) then plants = plants + 1 end
  if MG.lot("gas", 11, 4, 0) then plants = plants + 1 end
  if MG.lot("oil", 16, 4, 0) then plants = plants + 1 end
  MG.lot("pump", 4, 14, 0)
  MG.lot("pump", 4, 20, 0)
  MG.lot("tower", 4, 24, 0)
  MG.lot("tower", 4, 30, 0)
  MG.lot("treatment", 56, 10, 0)
  MG.months(3, "recover")
  value("unpowered.recover", snapnum(MG.snap, "unpowered"))
  MG.soft(snapnum(MG.snap, "unpowered") <= un0, "brownout_not_worse")
  -- A burning plant adds its output to the grid (the wind plant makes far less than a coal, gas or oil one).
  MG.soft(plants >= 1, "recovery_plants_placed")
  if MG.snap and plants >= 1 then MG.soft(snapnum(MG.snap, "power_prod") > prod0, "power_production_rose") end
  MG.close()
 end)

finish()
