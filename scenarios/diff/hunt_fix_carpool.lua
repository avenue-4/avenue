-- scenarios/diff/hunt_fix_carpool.lua: the Carpool Incentive ordinance on its own.
-- In the original, Carpool Incentive charges its monthly cost like any simple ordinance but its
-- exemplar carries no travel strategy, so the traffic simulator never changes how the commuters
-- choose to travel: the commute (trip length and congestion grids, and through them the demand
-- and the growth) must stay what it would be without the ordinance, and only the money moves.
-- Shuttle Service does carry a travel strategy and changes the commute. A community fix gives
-- Carpool Incentive a car-sharing strategy in live play only; with fixes off the port must write
-- exactly the original's values here.
--   carpool_alone: Carpool Incentive enacted at the start of month 2 (the clean first case).
--   shuttle_alone: Shuttle Service enacted at the start of month 2 (the ordinance that does act).
--   no_ordinance: the same town with no ordinance (the baseline the two are read against).
-- Compared each month: funds, income, expense, population, demand, buildings, the commute grid
-- hashes of the dump, and the ordinance's state.
-- Run: tools/sc4diff.py scenarios/diff/hunt_fix_carpool.lua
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
  "hunt_fix_carpool.carpool_alone",
  "hunt_fix_carpool.no_ordinance",
  "hunt_fix_carpool.shuttle_alone",
})

-- Ordinance id from the catalog, by its name (nil when missing).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Availability and on state of the ordinance as the game reports them.
local function state(id, tag)
  if not id then
    value(tag, "no ordinance")
    return
  end
  local av, on = port("ordinance", id)
  value(tag .. "." .. string.format("%08x", id), tostring(av) .. " " .. tostring(on))
end

-- The commute grids of the dump (their hashes) and the residential record.
local GRIDS = { traffic_congestion = true, traffic_triplength = true, traffic_commercial = true,
  respop1 = true, respop2 = true, landvalue_total = true }

local function commute_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".commute", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".commute", "dump unreadable")
    return
  end
  for line in f:lines() do
    local _, _, g, h = string.find(line, "^grid (%S+) %S+ %S+ (%x+)")
    if g and GRIDS[g] then value(tag .. ".grid." .. g, h) end
  end
  f:close()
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
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dR2", snapnum(s, "dR2"))
  value(tag .. ".dCs1", snapnum(s, "dCs1"))
  value(tag .. ".dIR", snapnum(s, "dIR"))
  value(tag .. ".dID", snapnum(s, "dID"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.C", count("Building", 7, 6, 10, 22))
  value(tag .. ".buildings.I", count("Building", 7, 24, 10, 40))
  commute_rows(tag)
  return s
end

-- One case: new town; the ordinance `name` (none when nil) goes on at the start of month `lead + 1`.
local function play(case_name, name, lead, months)
  case(case_name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    build_town()
    local id = name and oid(name)
    if name then state(id, "avail") end
    month_values("m00")
    local k = 1
    while k <= months do
      if id and k == lead + 1 then
        step_ordinances({ id }, true, "on")
        state(id, "after_on")
      end
      if not advance_month() then
        note("month " .. k .. " did not complete")
        break
      end
      month_values(string.format("m%02d", k))
      k = k + 1
    end
    if id then state(id, "end") end
    leave_city()
  end)
end

main(function()
  play("hunt_fix_carpool.carpool_alone", "Ordinance - Carpool Incentive", 1, 10)
  play("hunt_fix_carpool.shuttle_alone", "Ordinance - Shuttle Service", 1, 10)
  play("hunt_fix_carpool.no_ordinance", nil, 1, 10)
end)
