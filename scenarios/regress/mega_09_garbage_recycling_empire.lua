-- scenarios/regress/mega_09_garbage_recycling_empire.lua: Dense population with landfill zone, recycling centers and waste-to-energy; 4 months.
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

MG.run("mega_09_garbage_recycling_empire", function()
  if not MG.city() then return end
  MG.grid({ plants = { "wte", "coal", "gas" }, zone = function(i, j) if i < 6 then return 3 end return nil end })
  MG.zone(14, 56, 20, 61, 30)
  MG.civic({ "recycling", "recycling", "recycling", "wte", "clinic", "school", "park" }, { z = 49 })
  MG.months(4, "m")
  MG.soft(not MG.bad(MG.pop) and (MG.pop or 0) >= 0, "population_sane")
  MG.soft((MG.funds or 0) > -2000000, "garbage_costs_bounded")
  MG.close()
 end)

finish()
