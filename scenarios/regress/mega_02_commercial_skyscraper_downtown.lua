-- scenarios/regress/mega_02_commercial_skyscraper_downtown.lua: High-density commercial core on avenues with plazas, landmarks and subway stations; 6 months.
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

MG.run("mega_02_commercial_skyscraper_downtown", function()
  if not MG.city() then return end
  MG.grid({ road = "Avenue", plants = { "coal", "gas" }, zone = function(i, j) return 6 end })
  -- Subway under three road rows with stations on top, plazas and big plop buildings below.
  MG.net("Subway", 6, 22, 54, 22)
  MG.net("Subway", 6, 34, 54, 34)
  MG.net("Subway", 24, 10, 24, 46)
  local s = 0
  local x = 8
  while x <= 50 do
    if MG.lot("subway_station", x, 22, 0) then s = s + 1 end
    x = x + 12
  end
  value("subway_stations", s)
  MG.civic({ "plaza", "plaza", "park", "Museum", "MainCityLibrary", "CityCollege", "Grand", "Parkinglot", "police", "fire", "hospital" })
  MG.months(6, "m")
  if MG.snap then
    MG.soft(not MG.bad(MG.pop) and (MG.pop or 0) >= 0, "population_finite")
    MG.soft(lots_of(MG.snap, "C") > 0, "commercial_lots_zoned")
  end
  MG.close()
 end)

finish()
