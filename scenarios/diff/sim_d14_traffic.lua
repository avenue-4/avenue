-- scenarios/diff/sim_d14_traffic.lua: carpool, shuttle service and everything at once.
-- Carpool Incentive and Shuttle Service lower the traffic of the commuters and their monthly
-- cost is charged like any simple ordinance; the effects reach the town through traffic and
-- the demand caps. The last case switches on all eleven social ordinances at once to compare
-- the summed enactment cost and the monthly expense, and whether any availability rule
-- (population thresholds) keeps one of them off in the original: 'avail' and 'after_on' record that.
-- Compared each month: funds, income, expense, crime, EQ/HQ/LE, demand, population, buildings.
-- Run: tools/sc4diff.py scenarios/diff/sim_d14_traffic.lua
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
  "sim_d14_traffic.all_social",
  "sim_d14_traffic.carpool_shuttle",
})

-- Hex id of an ordinance from the catalog, by its name (nil when missing).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

local function ids_of(names)
  local out = {}
  local i = 1
  while names[i] do
    local id = oid(names[i])
    if id then table.insert(out, id) end
    i = i + 1
  end
  return out
end

-- Availability and on state of each ordinance as the game reports them.
local function states(ids, tag)
  local i = 1
  while ids[i] do
    local av, on = port("ordinance", ids[i])
    value(tag .. "." .. string.format("%08x", ids[i]), tostring(av) .. " " .. tostring(on))
    i = i + 1
  end
end

-- Coal plant, road x=11, residential zone east of it, commercial and industrial zones west.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(4, 7, 6, 10, 22, "zoneC")
  step_zone(8, 7, 24, 10, 40, "zoneI")
end

-- The values compared every month.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".crimes", snapnum(s, "crimes"))
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dCs1", snapnum(s, "dCs1"))
  value(tag .. ".dCo2", snapnum(s, "dCo2"))
  value(tag .. ".dID", snapnum(s, "dID"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.C", count("Building", 7, 6, 10, 22))
  return s
end

-- One case: new town; `names` go on after `lead` months (none when names is empty); `months` in all.
local function play(name, names, lead, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    local ids = ids_of(names)
    states(ids, "avail")
    month_values("m00")
    local k = 1
    while k <= months do
      if k == lead + 1 and ids[1] then
        step_ordinances(ids, true, "on")
        states(ids, "after_on")
      end
      if not advance_month() then note("month " .. k .. " did not complete") break end
      month_values(string.format("m%02d", k))
      k = k + 1
    end
    states(ids, "end")
    leave_city()
  end)
end

main(function()
  play("sim_d14_traffic.carpool_shuttle", { "Ordinance - Carpool Incentive", "Ordinance - Shuttle Service" }, 2, 8)
  play("sim_d14_traffic.all_social", { "Ordinance - Youth Curfew", "Ordinance - Neighborhood Watch", "Ordinance - CPR Training", "Ordinance - Smoke Detectors", "Ordinance - Free Clinics", "Ordinance - Pro-reading campaign", "Ordinance - Junior Sports", "Ordinance - Gambling", "Ordinance - Tourist Promotion", "Ordinance - Carpool Incentive", "Ordinance - Shuttle Service" }, 2, 8)
end)
