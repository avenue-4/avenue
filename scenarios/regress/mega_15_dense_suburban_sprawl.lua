-- scenarios/regress/mega_15_dense_suburban_sprawl.lua: Large low-density residential sprawl with local schools, clinics and strip malls; 4 months.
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

MG.run("mega_15_dense_suburban_sprawl", function()
  if not MG.city() then return end
  MG.grid({ pitch = 8, plants = { "gas", "coal" }, zone = function(i, j)
    if math.mod(j, 3) == 2 and i > 1 then return 4 end
    return 1
  end })
  MG.civic({ "school", "school", "clinic", "clinic", "fire", "kiosk", "park_small", "park_small", "playground" })
  -- Cul-de-sac loops: short dead-end streets off the south road.
  local x = 8
  while x < 52 do
    MG.net("Street", x, 46, x, 52)
    x = x + 8
  end
  MG.months(4, "m")
  if MG.snap then MG.soft(lots_of(MG.snap, "R") > 0, "residential_lots_zoned") end
  MG.close()
 end)

finish()
