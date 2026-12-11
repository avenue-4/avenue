-- scenarios/regress/mega_17_mass_redevelopment_upgrade.lua: Low-density town grown 3 months, core re-zoned to high density with parks and transit, 4 more months.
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

MG.run("mega_17_mass_redevelopment_upgrade", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas" }, zone = function(i, j) if i < 5 then return 1 end return 4 end })
  MG.civic({ "school", "clinic", "fire", "police" })
  MG.months(3, "low")
  local p1 = MG.pop or 0
  call("SimSpeedPause")
  local i = 1
  while MG.blocks[i] do
    local b = MG.blocks[i]
    if b.i >= 1 and b.i <= 6 and b.j >= 1 and b.j <= 5 then
      call("Demolish", b.x, b.z, b.x + b.w - 1, b.z + b.d - 1, "None")
      frames(1)
      if b.i < 4 then MG.zone(3, b.x, b.z, b.x + b.w - 1, b.z + b.d - 1) else MG.zone(6, b.x, b.z, b.x + b.w - 1, b.z + b.d - 1) end
    end
    i = i + 1
  end
  MG.net("Subway", 6, 22, 54, 22)
  MG.lot("subway_station", 14, 22, 0)
  MG.lot("subway_station", 38, 22, 0)
  MG.civic({ "park", "park", "plaza", "hospital", "school" }, { z = 54 })
  MG.months(4, "high")
  value("pop.low_phase", p1)
  MG.soft(not MG.bad(MG.pop), "population_finite")
  -- Blocks 0 (residential) and 7 (commercial) lie outside the redeveloped range, so both classes still have lots.
  if MG.snap then MG.soft(lots_of(MG.snap, "R") > 0 and lots_of(MG.snap, "C") > 0, "redeveloped_town_has_lots") end
  MG.close()
 end)

finish()
