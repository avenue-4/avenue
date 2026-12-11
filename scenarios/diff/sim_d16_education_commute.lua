-- scenarios/diff/sim_d16_education_commute.lua: education and commute effects on residents.
-- The original's residential simulator keeps an education quality grid (EQ) raised by funded schools
-- and libraries, and the residents' commute to jobs (industrial zones nearby, transit stops on the
-- road) feeds the demand and land value of the residential tracts. These cases compare, every month,
-- EQ, life expectancy, population, the residential demands and land value:
--   school_100    a funded school beside the residential strip.
--   library_100   a funded library beside the strip.
--   jobs_near     residential strip with an industrial zone across the road (a short commute).
--   jobs_none     the same strip with no job zone at all (residents have nowhere to commute to).
--   station       the jobs_near town plus a passenger rail station on the east road.
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d16_education_commute.jobs_near",
  "sim_d16_education_commute.jobs_none",
  "sim_d16_education_commute.library_100",
  "sim_d16_education_commute.school_100",
  "sim_d16_education_commute.station",
})

local COAL = tonumber("02000002", 16)

-- The values compared every month: residents, the three residential demands, quality grids, money.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dR2", snapnum(s, "dR2"))
  value(tag .. ".dR3", snapnum(s, "dR3"))
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    month_values(string.format("m%02d", k))
    k = k + 1
  end
  return true
end

-- Coal plant, road x=11, residential 12..15, second road x=21; an industrial zone 7..10 when jobs.
local function build_town(jobs)
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(2, 12, 6, 15, 40, "zoneR")
  if jobs then step_zone(8, 7, 6, 10, 40, "zoneI") end
end

local function play(name, jobs, role, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town(jobs)
    if role then
      local lot = lot_named(PLAY.LOTS[role] or role)
      step_lot(role, 21 - lot.w, 20, 0, role)
    end
    month_values("m00")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  play("sim_d16_education_commute.school_100", false, "school", 10)
  play("sim_d16_education_commute.library_100", false, "library", 10)
  play("sim_d16_education_commute.jobs_near", true, nil, 10)
  play("sim_d16_education_commute.jobs_none", false, nil, 10)
  play("sim_d16_education_commute.station", true, "rail_station", 10)
end)
