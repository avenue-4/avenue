-- scenarios/diff/rosetta2_ordinance_revenue_vs_cost.lua: an ordinance that brings money in against ordinances that
--   cost money every month, alone and together, so each one's monthly share of the budget and their net sum are
--   compared. The catalog's revenue ordinance is legalized gambling (it has no parking fines ordinance).
--   gambling_revenue: legalized gambling enacted after month 1, three more months;
--   costly_pair: tourist promotion and free clinics enacted after month 1, three more months;
--   revenue_offsets_cost: all three enacted after month 1, three more months.
--   Every switch records its answer, the availability and state read back and the funds before and after (paused);
--   each month records the snapshot (money, tax income, crime, EQ, HQ, LE, population), the funds, the month net,
--   every budget row of the dump and the state of the case's ordinances.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_ordinance_revenue_vs_cost.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local REVENUE = { "Ordinance - Gambling" }
local COSTLY = { "Ordinance - Tourist Promotion", "Ordinance - Free Clinics" }
local BOTH = { "Ordinance - Gambling", "Ordinance - Tourist Promotion", "Ordinance - Free Clinics" }

-- Hex id of an ordinance by its catalog name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Short lower-case key of an ordinance name ("Ordinance - Free Clinics" -> "free_clinics").
local function short(name)
  local s = string.gsub(name, "^Ordinance %- ", "")
  s = string.gsub(string.lower(s), "[^a-z]+", "_")
  return s
end

-- Availability and on state of each named ordinance as values.
local function states(tag, names)
  local i = 1
  while names[i] do
    local id = oid(names[i])
    if id then
      local av, on = port("ordinance", id)
      value(tag .. ".ord." .. short(names[i]), tostring(av) .. " " .. tostring(on))
    else
      value(tag .. ".ord." .. short(names[i]), "not in catalog")
    end
    i = i + 1
  end
end

-- Every `budget <row> <value>` record of the dump as a value.
local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  for line in f:lines() do
    local _, _, k, v = string.find(line, "^budget (%S+) (%S+)")
    if k then value(tag .. ".budget." .. k, v) end
  end
  f:close()
end

local function look(tag, names)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  budget_rows(tag)
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  states(tag, names)
  return s
end

local function run_months(first, last, names)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k, names)
    k = k + 1
  end
  return true
end

-- Every ordinance of `names` switched on; the answer and the funds right after each.
local function enact(names)
  local i = 1
  while names[i] do
    local id = oid(names[i])
    local tag = "enact." .. short(names[i])
    if expect(id ~= nil, "no catalog ordinance " .. names[i]) then
      local f0 = play_funds()
      local ok = port("set_ordinance", id, true)
      local f1 = play_funds()
      local av, now = port("ordinance", id)
      value(tag, tostring(ok) .. " avail " .. tostring(av) .. " on " .. tostring(now))
      if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f1 - f0) end
    end
    i = i + 1
  end
end

-- The populated town of the ordinance cases: coal plant 7..10 x 2..5, roads x = 11 and x = 21, homes 12..15,
-- light industry 7..10, a pipe at x = 16 with a tower, and a precinct, fire station, clinic and school beside the
-- east road.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  local rows = { { "police", 9 }, { "fire", 13 }, { "clinic", 17 }, { "school", 21 } }
  local i = 1
  while rows[i] do
    local lot = lot_named(PLAY.LOTS[rows[i][1]])
    step_lot(rows[i][1], 21 - lot.w, rows[i][2], 0, rows[i][1])
    i = i + 1
  end
  return true
end

-- One month as founded, the ordinances of `names` enacted, three more months.
local function enact_after_month1(names)
  if not town() then return end
  look("m0", names)
  if not run_months(1, 1, names) then return end
  enact(names)
  look("enacted", names)
  if run_months(2, 4, names) then leave_city() end
end

main(function()
  case("rosetta2_ordinance_revenue_vs_cost.gambling_revenue", function()
    enact_after_month1(REVENUE)
  end)

  case("rosetta2_ordinance_revenue_vs_cost.costly_pair", function()
    enact_after_month1(COSTLY)
  end)

  case("rosetta2_ordinance_revenue_vs_cost.revenue_offsets_cost", function()
    enact_after_month1(BOTH)
  end)
end)
