-- scenarios/regress/mega_25_giant_city_save_reload_soak.lua: Dense multi-district city: 3 months, save/quit/reload twice with 3 months each; state integrity checked.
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

MG.run("mega_25_giant_city_save_reload_soak", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas", "wind", "wind" }, treatment = true, pumps = 6, towers = 6, zone = MG.mixed_zone })
  MG.net("Subway", 6, 28, 54, 28)
  MG.lot("subway_station", 12, 28, 0)
  MG.net("Rail", 4, 58, 60, 58)
  MG.lot("rail_station", 20, 59, 0)
  MG.civic({ "bus_station", "school", "school", "hospital", "clinic", "fire", "police", "library", "MainCityLibrary",
    "ScienceHistoryArtMuseum", "park", "plaza", "recycling" })
  MG.months(3, "a")
  local d1 = sim_day()
  local p1 = MG.pop
  value("save1.day", tostring(d1))
  value("save1.pop", tostring(p1))
  if not MG.save_reload() then return end
  expect(sim_day() == d1, "date after the first reload differs: " .. tostring(sim_day()) .. " vs " .. tostring(d1))
  snapshot("reload1")
  MG.record(PLAY.last)
  if p1 then MG.soft(MG.pop == p1, "population_same_after_reload1") end
  MG.months(3, "b")
  local d2 = sim_day()
  local p2 = MG.pop
  value("save2.day", tostring(d2))
  if d1 and d2 then expect(d2 > d1, "date did not advance after the reload") end
  if not MG.save_reload() then return end
  expect(sim_day() == d2, "date after the second reload differs: " .. tostring(sim_day()) .. " vs " .. tostring(d2))
  snapshot("reload2")
  MG.record(PLAY.last)
  if p2 then MG.soft(MG.pop == p2, "population_same_after_reload2") end
  check_invariants({ save = true })
  MG.close()
 end)

finish()
