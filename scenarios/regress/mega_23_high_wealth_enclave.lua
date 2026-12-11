-- scenarios/regress/mega_23_high_wealth_enclave.lua: Low-tax high-income enclave: clean power, parks, top services, ordinances; 5 months.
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

MG.run("mega_23_high_wealth_enclave", function()
  if not MG.city() then return end
  MG.grid({ plants = { "solar", "wind", "wind", "wind" }, pumps = 4, towers = 4, treatment = true,
    zone = function(i, j) if math.mod(i + j, 4) == 0 then return nil end return 3 end })
  step_taxes({ [0] = 4, [1] = 4, [2] = 4 }, "enclave_taxes")
  step_ordinances({ tonumber("e0d07233", 16), tonumber("62bf1db9", 16), tonumber("a2bf1e43", 16),
    tonumber("40d07236", 16), tonumber("815b4cef", 16) }, true, "enclave_ord")
  local n = 0
  local i = 1
  local kinds = { "park", "park_small", "plaza", "ParkGreens3", "ParkFlowerGarden3", "playground" }
  local k = 1
  while MG.blocks[i] do
    local b = MG.blocks[i]
    if math.mod(b.i + b.j, 4) == 0 then
      if MG.lot(kinds[k], b.x, b.z, 0) then n = n + 1 end
      k = k + 1
      if kinds[k] == nil then k = 1 end
    end
    i = i + 1
  end
  value("parks.placed", n)
  MG.civic({ "school", "9-12LargeSchool", "CityCollege", "MainCityLibrary", "hospital", "clinic", "fire", "fire", "police", "DeluxePrecinct" })
  MG.months(5, "m")
  -- Whether the enclave fills within five months is the game's; the claims are the plan's own: the low residential
  -- tax rates are held, the zoned blocks have lots, and some parks went in.
  MG.tax_is(4, "enclave", 0, 2)
  MG.soft(n >= 3, "enclave_parks_placed")
  if MG.snap then MG.soft(lots_of(MG.snap, "R") > 0, "enclave_lots_zoned") end
  MG.close()
 end)

finish()
