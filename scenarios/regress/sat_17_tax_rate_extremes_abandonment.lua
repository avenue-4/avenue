-- scenarios/regress/sat_17_tax_rate_extremes_abandonment.lua: a punitive 20 percent tax stops growth and the town
--   shrinks and decays, while a low tax lets the same town keep its people.
--   one town layout (a coal plant, a road, homes and light industry beside it, a pipe and a tower), three histories:
--     rates_read_back: the sliders set to 20 and to 2 read back exactly, for all twelve tax groups;
--     punitive_tax_shrinks_and_abandons: four months at the default rates, then every rate at 20 percent for six
--       more; the population falls and lots turn abandoned after the jump;
--     low_tax_keeps_people: every rate at 2 percent from the founding, eight months;
--     punitive_vs_low_tax: the two towns compared with each other (population, abandoned lots, homes standing).
-- Behaviour: a tax slider holds the rate it was given; after the rates go to 20 percent no new homes are built, the
--   people living there leave month by month and some lots go abandoned, so the town ends smaller than the same
--   town taxed at 2 percent, which keeps its people and abandons nothing.
-- Why: the layout and the steps are those of diff/sim_d17_tax_jump.lua (jump_all and cut_all), whose values the
--   original game produced twice (evidence/original-snapshots/sim_d17_tax_jump.jump_all.txt and .cut_all.txt): the
--   population 157 at month 4 falls to 129 at month 8 and 119 at month 10 with 4 abandoned residential lots (state 4)
--   at the end, while at 2 percent it stays 219, 215 and 209 at months 4, 6 and 8 and no residential lot is
--   abandoned. Only the orderings and the exact rates are checked here, not the original's counts.
-- Port only (the dump's population and lot states are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_17
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- What each town reads at the end, filled by the town cases.
local TOWNS = {}

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 16, 16, 16, 30, "pipe")
  step_lot("tower", 17, 16, 0, "tower")
  return true
end

-- Months first..last, returning the snapshot of the last one.
local function run_months(first, last)
  local k = first
  local s = nil
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return nil
    end
    k = k + 1
  end
  return snapshot("m" .. last)
end

-- Every one of the twelve rates reads back as `want`.
local function all_rates_are(want, what)
  local i = 0
  while i <= 11 do
    expect_eq(port("tax", i), want, what .. ": tax group " .. i)
    i = i + 1
  end
end

local function readout(s)
  return {
    pop = snapnum(s, "pop"),
    lotsR = lots_of(s, "R"),
    abandonedR = snapnum(s, "lots_R_s4"),
    income = snapnum(s, "tax_income"),
  }
end

main(function()
  case("regress.sat_17_tax_rate_extremes_abandonment.rates_read_back", function()
    if not town() then return end
    step_taxes({ all = 20 }, "tax20")
    all_rates_are(20, "after setting 20")
    step_taxes({ all = 2 }, "tax2")
    all_rates_are(2, "after setting 2")
    step_taxes({ [0] = 20, [9] = 0 }, "mixed")
    expect_eq(port("tax", 0), 20, "the R$ rate after a mixed change")
    expect_eq(port("tax", 9), 0, "the dirty industry rate after a mixed change")
    expect_eq(port("tax", 1), 2, "an untouched rate keeps its value")
    leave_city()
  end)

  case("regress.sat_17_tax_rate_extremes_abandonment.punitive_tax_shrinks_and_abandons", function()
    if not port_has("dump") then return skip("port only: population and lot states are read from the state dump") end
    if not town() then return end
    local before = run_months(1, 4)
    if not before then return end
    local b = readout(before)
    expect(b.pop > 0, "nobody lives in the town after four months at the default rates")
    step_taxes({ all = 20 }, "tax20")
    all_rates_are(20, "the punitive rate")
    local after = run_months(5, 10)
    if not after then return end
    local a = readout(after)
    expect(a.pop < b.pop, "the population " .. a.pop .. " did not fall below " .. b.pop .. " after six months at 20 percent")
    expect(a.abandonedR > 0, "no residential lot turned abandoned after six months at 20 percent")
    expect(a.abandonedR > b.abandonedR, "abandoned homes " .. a.abandonedR .. " did not grow past " .. b.abandonedR)
    value("pop", a.pop)
    TOWNS.punitive = a
    leave_city()
  end)

  case("regress.sat_17_tax_rate_extremes_abandonment.low_tax_keeps_people", function()
    if not port_has("dump") then return skip("port only: population and lot states are read from the state dump") end
    if not town() then return end
    step_taxes({ all = 2 }, "tax2")
    all_rates_are(2, "the low rate")
    local mid = run_months(1, 4)
    if not mid then return end
    local m = readout(mid)
    local last = run_months(5, 8)
    if not last then return end
    local e = readout(last)
    expect(m.pop > 0, "nobody lives in the low tax town after four months")
    expect(e.pop >= m.pop - 20, "the low tax town lost people: " .. m.pop .. " to " .. e.pop)
    expect_eq(e.abandonedR, 0, "abandoned homes in the low tax town")
    value("pop", e.pop)
    TOWNS.low = e
    leave_city()
  end)

  case("regress.sat_17_tax_rate_extremes_abandonment.punitive_vs_low_tax", function()
    if not port_has("dump") then return skip("port only: population and lot states are read from the state dump") end
    local p, l = TOWNS.punitive, TOWNS.low
    if not expect(p ~= nil and l ~= nil, "a town of the two did not finish its months") then return end
    expect(l.pop > p.pop, "the low tax town " .. l.pop .. " is not larger than the punitive one " .. p.pop)
    expect(l.lotsR >= p.lotsR, "the low tax town has fewer residential lots than the punitive one")
    expect(p.abandonedR > l.abandonedR, "the punitive town has no more abandoned homes than the low tax one")
  end)
end)
