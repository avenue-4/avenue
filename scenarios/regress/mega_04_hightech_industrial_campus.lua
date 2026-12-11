-- scenarios/regress/mega_04_hightech_industrial_campus.lua: Low-tax high-tech industry with clean power, parks and a college, no dirty neighbours; 5 months.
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

MG.run("mega_04_hightech_industrial_campus", function()
  if not MG.city() then return end
  MG.grid({ plants = { "solar", "Up4x4_HydrogenPowerPlant", "wind", "wind", "wind" }, zone = function(i, j) return 9 end })
  step_taxes({ all = 6, [11] = 5 }, "hightech_taxes")
  MG.civic({ "CityCollege", "school", "park", "park", "plaza", "park", "clinic", "fire", "police" })
  MG.months(5, "m")
  if MG.snap then MG.soft(lots_of(MG.snap, "I") > 0, "hightech_lots_exist") end
  MG.soft(not MG.bad(MG.funds), "funds_finite")
  MG.close()
 end)

finish()
