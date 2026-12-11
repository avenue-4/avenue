-- scenarios/regress/mega_05_agricultural_rural_sprawl.lua: Wide farming plus rural residential village, wind power and water towers; 5 months.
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

MG.run("mega_05_agricultural_rural_sprawl", function()
  if not MG.city() then return end
  MG.grid({ pitch = 8, plants = { "wind", "wind", "wind", "wind", "wind", "wind" }, pumps = 3, towers = 6,
    zone = function(i, j)
      if math.mod(i, 3) == 0 and j < 3 then return 1 end
      return 7
    end })
  MG.civic({ "clinic", "school", "fire", "park_small" })
  MG.months(5, "m")
  MG.soft((MG.funds or 0) > 0, "budget_positive")
  MG.close()
 end)

finish()
