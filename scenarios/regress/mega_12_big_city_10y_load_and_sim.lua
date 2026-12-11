-- scenarios/regress/mega_12_big_city_10y_load_and_sim.lua: Loads E2E-Big-City-10y.sc4 and simulates 3 months under load; population, power and water stay healthy.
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

MG.run("mega_12_big_city_10y_load_and_sim", function()
  local ok, why = MG.load_big()
  if not ok then
    MG.unstage()
    return skip(why)
  end
  snapshot("before")
  MG.record(PLAY.last)
  local p0 = MG.pop or 0
  local d0 = sim_day()
  value("pop.start", p0)
  -- The shipped fixture is 18193 people at its start and about 18800 a year on, with power 10786 made against 4888
  -- used and water 69479 made against 14024 used (scenarios/fixtures/E2E-Big-City-10y.result.txt).
  if PLAY.last then MG.soft(p0 > 5000, "fixture_is_big") end
  MG.months(3, "m")
  if MG.snap then
    MG.soft((MG.pop or 0) > p0 * 0.8, "population_healthy")
    MG.soft(snapnum(MG.snap, "power_prod") >= snapnum(MG.snap, "power_cons"), "power_healthy")
    MG.soft(snapnum(MG.snap, "water_used") > 0 and snapnum(MG.snap, "water_cap") >= snapnum(MG.snap, "water_used"),
      "water_healthy")
  end
  local d1 = sim_day()
  expect(d0 == nil or d1 == nil or d1 > d0, "the date did not move over the run")
  MG.close()
  MG.unstage()
 end)

finish()
