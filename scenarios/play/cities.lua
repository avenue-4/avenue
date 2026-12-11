-- scenarios/play/cities.lua: the founded cities shipped in the regions, loaded (each runner uses
-- its own copy of the region: the port's -UserDir, the original's temporary Documents) and played
-- for years: a snapshot a month (scenarios/lua/play.lua), roads and zones extended into a cleared
-- box, taxes kept sane by the budget guard. One case per city.
--
-- The box (cells x1 z1 of a 25x22 area) is cleared with Demolish first, then: a road along its
-- west and north sides, three roads across it, R and C zones between them (month 1), I zones and a
-- power line from the box to the old city (month 6), a second R block (month 12). Kensington's box
-- is the undeveloped corner scenarios/diff/power_line_lot.lua uses; the other cities use their
-- south-east corner.
-- Arguments: those of lua/family.lua, plus months:<n> (default 36), speed:, month_frames:.
-- The Berlin cities need the region copied on the original side: tools/sc4diff.py --regions
-- London,Berlin.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")
use("play")

-- { region, city, box x1, box z1 } (nil box: the south-east corner of the city), plus what the
-- original does with the plan (its own run of this file, .tasks/play-diff/cities/original/
-- cities.<name>/result.txt, 2026-11-17; the extend stage is unchanged since): `refused`, the
-- roads its PlaceNetwork answers 2 for (something of the old city is in their way: the clear
-- stage removes nothing there, `s.extend.clear 0 0`), and `empty_end`, the cities that end the
-- 36 months with no population (B0297: Kensington goes from 7633 people to 0 by month 8, its
-- power import stopping in month 1; Fulham starts and ends with 0). `months`: a shorter plan
-- than the default 36 where the original cannot play the whole one: Fulham's process passes the
-- 4 GB memory guard in month 25 under Rosetta (its run of 2026-11-18 for
-- scenarios/evidence/original-snapshots/, killed after the m25 snapshot).
local CITIES = {
  { "London", "Kensington", 92, 12, empty_end = true },
  { "London", "Fulham", refused = { west = true, road2 = true, road3 = true }, empty_end = true, months = 24 },
  { "Berlin", "Tegel" },
  { "Berlin", "Spandau", refused = { road1 = true, road2 = true } },
}
-- London's Sydenham and Woolwich are left out: `LoadCity "Sydenham" any` (and Woolwich) answers
-- status 2 in the original and in the port alike (measured 2026-11-17).

local function plan_for(c)
  local stages = {}
  local function stage(name, at, run) table.insert(stages, { name = name, at = at, run = run }) end
  local bx, bz
  stage("extend", 1, function()
    local w, h = city_size()
    bx, bz = c[3] or (w - 30), c[4] or (h - 28)
    value("box", bx .. "," .. bz)
    step_demolish(bx - 1, bz - 1, bx + 25, bz + 22, "clear")
    local refused = c.refused or {}
    local function road(x1, z1, x2, z2, tag)
      local want = 0
      if refused[tag] then want = 2 end
      step_net("Road", x1, z1, x2, z2, tag, want)
    end
    road(bx, bz, bx, bz + 21, "west")
    road(bx, bz, bx + 24, bz, "north")
    road(bx, bz + 7, bx + 24, bz + 7, "road1")
    road(bx, bz + 14, bx + 24, bz + 14, "road2")
    road(bx, bz + 21, bx + 24, bz + 21, "road3")
    step_zone(1, bx + 1, bz + 1, bx + 16, bz + 6, "R")
    step_zone(4, bx + 17, bz + 1, bx + 24, bz + 6, "C")
  end)
  stage("industry", 6, function()
    step_zone(8, bx + 1, bz + 15, bx + 24, bz + 20, "I")
    step_net("PowerLine", bx + 25, bz + 1, bx + 25, bz + 20, "line")
  end)
  stage("more_R", 12, function()
    step_zone(2, bx + 1, bz + 8, bx + 24, bz + 13, "R2")
  end)
  PLAY.tax = 9
  table.insert(stages, { name = "tax_guard", at = 6, every = 6, run = function(s)
    local inc, exp = snapnum(s, "month_income"), snapnum(s, "month_expense")
    if inc < exp and PLAY.tax < 10 then PLAY.tax = PLAY.tax + 0.5 else return end
    step_taxes({ all = PLAY.tax }, "tax" .. PLAY.tax)
  end })
  return {
    months = argnum("months", c.months or 36),
    stages = stages,
    expect = function(s)
      local first = PLAY.snaps[1]
      value("end.pop", snapnum(s, "pop"))
      value("start.pop", snapnum(first, "pop"))
      if c.empty_end then
        expect_eq(snapnum(s, "pop"), 0, "population at the end (the original ends with none)")
      else
        expect(snapnum(s, "pop") > 0, "the city has no population at the end")
      end
      expect(snapnum(s, "lots_powered") > 0, "no powered lot at the end")
    end,
  }
end

local cases = {}
local i = 1
while CITIES[i] do
  local c = CITIES[i]
  table.insert(cases, { name = c[2], c = c, run = function(k) run_plan(plan_for(k.c)) end })
  i = i + 1
end

main(function()
  run_family("cities", cases, {
    compare_original = true,
    open = function(k) return play_open_city(k.c[1], k.c[2]) end,
  })
end)
