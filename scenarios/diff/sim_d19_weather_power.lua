-- scenarios/diff/sim_d19_weather_power.lua: weather-dependent utilities over a year.
--   Wind power output depends on the ambient wind that the weather simulator produces, and the
--   weekly weather update moves it over the year; the solar plant and the coal plant are the
--   steady references. Each case powers the same small residential road from a different source
--   and records power production and use, funds and the population every month for twelve
--   months, so any difference in the wind or weather series shows as a difference in power_prod.
-- Run: tools/sc4diff.py scenarios/diff/sim_d19_weather_power.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({
  "sim_d19_weather_power.wind",
  "sim_d19_weather_power.solar",
  "sim_d19_weather_power.coal_reference",
})

local function town(plant, x, z)
  step_lot(plant, x, z, 0, "plant")
  step_net("Road", 11, 16, 11, 40, "net")
  step_zone(2, 12, 16, 15, 34, "zone.res")
  step_net("Pipe", 12, 15, 12, 34, "pipe")
  step_lot("tower", 12, 15, 0, "tower")
end

local function run(build, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  build()
  snapshot("m0")
  value("m0.funds", play_funds())
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return
    end
    snapshot("m" .. k)
    value("m" .. k .. ".funds", play_funds())
    k = k + 1
  end
  leave_city()
end

main(function()
  case("sim_d19_weather_power.wind", function()
    run(function()
      town("wind", 11, 14)
      step_lot("wind", 8, 14, 0, "plant2")
    end, 12)
  end)
  case("sim_d19_weather_power.solar", function()
    run(function()
      town("solar", 5, 10)
      step_zone(2, 7, 16, 10, 34, "zone.res.left")
    end, 12)
  end)
  case("sim_d19_weather_power.coal_reference", function()
    -- The 4x4 plant one cell west of the usual 9,12: there it would cover the tower's cell 12,15.
    run(function() town("coal", 8, 12) end, 12)
  end)
end)
