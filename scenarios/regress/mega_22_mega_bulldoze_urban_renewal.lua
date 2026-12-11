-- scenarios/regress/mega_22_mega_bulldoze_urban_renewal.lua: Grows a 20x20 block, bulldozes a 10x10 corridor, builds avenue, parks and plazas; 2 more months.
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

MG.run("mega_22_mega_bulldoze_urban_renewal", function()
  if not MG.city() then return end
  MG.grid({ x1 = 20, z1 = 14, x2 = 38, z2 = 38, plants = { "coal", "gas" }, pumps = 2, towers = 2,
    zone = function(i, j) if i < 2 then return 3 end return 6 end })
  MG.months(3, "grow")
  local b0 = count("Building", 25, 25, 34, 34)
  value("buildings.before", b0)
  call("SimSpeedPause")
  local st = call("Demolish", 25, 25, 34, 34, "None")
  value("demolish.status", st)
  frames(5)
  local b1 = count("Building", 25, 25, 34, 34)
  value("buildings.after", b1)
  -- Demolish clears every building of the box (ave_17 checks the same count after it).
  MG.soft(st == 0, "demolish_accepted")
  if b0 and b1 then MG.soft(b1 == 0, "corridor_cleared") end
  MG.net("Avenue", 29, 14, 29, 38)
  MG.lot("plaza", 25, 25, 0)
  MG.lot("park", 31, 25, 0)
  MG.lot("park", 25, 31, 0)
  MG.lot("plaza", 31, 31, 0)
  MG.months(2, "renew")
  MG.soft(not MG.bad(MG.pop), "population_finite")
  MG.close()
 end)

finish()
