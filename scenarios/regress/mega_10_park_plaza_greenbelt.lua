-- scenarios/regress/mega_10_park_plaza_greenbelt.lua: Dense R/C blocks laced with dozens of varied parks, plazas and sports fields; 4 months.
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

MG.run("mega_10_park_plaza_greenbelt", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas" }, zone = function(i, j, b)
    if math.mod(i + j, 3) == 0 then return nil end
    if i < 4 then return 3 end
    return 5
  end })
  local kinds = { "park_small", "park", "plaza", "playground", "ParkTennisCourt", "ParkSoccerField", "ParkBaseBall",
    "ParkBasketball", "Skate", "ParkFlowerGarden3", "ParkGreens3", "Plaza3", "gazebo", "ParkVictoryGarden1" }
  local n, k = 0, 1
  local i = 1
  while MG.blocks[i] do
    local b = MG.blocks[i]
    if math.mod(b.i + b.j, 3) == 0 then
      if MG.lot(kinds[k], b.x, b.z, 0) then n = n + 1 end
      k = k + 1
      if kinds[k] == nil then k = 1 end
    end
    i = i + 1
  end
  value("parks.placed", n)
  -- The 14 park kinds differ in size and the biggest do not fit a 4x5 block, so the floor is under half the sites.
  MG.soft(n >= 6, "parks_placed")
  MG.civic({ "school", "clinic", "fire", "police", "park", "park", "plaza" })
  MG.months(4, "m")
  MG.soft((MG.funds or 0) > -2000000, "park_budget_bounded")
  MG.close()
 end)

finish()
