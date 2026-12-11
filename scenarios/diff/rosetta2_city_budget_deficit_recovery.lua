-- scenarios/diff/rosetta2_city_budget_deficit_recovery.lua: a small town that overspends on civic services (seven
--   civic lots, every civic department funded at 120 percent) and runs a monthly deficit, then two ways out of it.
--   raise_taxes_cut_funding: after month 2 every tax rate goes to 12 percent and every civic department to 80
--     percent; months 3..6 must earn more per month on average (months 4..6) than the deficit month 2 did;
--   bond_instead_of_cut: after month 2 a 25000 bond is issued and nothing else changes; months 3..6 show the cash
--     it brings and the repayments it adds to the expenses.
--   A fixed 100000 deposit after the founding keeps the treasury above zero, so the deficit shows in the monthly
--   net and not as a closed city. Every civic lot records its answer, its cost and the departments it changed;
--   each month records the snapshot (money, tax income, estimates, crime, EQ, HQ, LE, population, the mayor rating),
--   the funds, the month net, every budget row of the dump and all twelve tax rates.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_city_budget_deficit_recovery.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The civic lots beside the east road: { PLAY.LOTS role or exemplar name, top row, tag }.
local CIVIC = {
  { "police", 9, "police" }, { "fire", 13, "fire" }, { "clinic", 17, "clinic" }, { "school", 21, "school" },
  { "hospital", 25, "hospital" }, { "CV4x3_9-12LargeSchool", 29, "high_school" }, { "library", 34, "library" },
}

-- Tax indices of the budget simulator: R$ R$$ R$$$, Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT.
local TAX_NAMES = { [0] = "R1", "R2", "R3", "Cs1", "Cs2", "Cs3", "Co2", "Co3", "IR", "ID", "IM", "IHT" }

-- PlaceLot of a catalog lot whose site the original has not answered yet: the status and the buildings in its
-- footprint are recorded, nothing is expected. true when it was placed.
local function try_lot(role, x1, z1, facing, tag)
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not expect(lot ~= nil, "no catalog lot for " .. role) then return false end
  facing = facing or 0
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", lot.id, x1 + math.floor(w / 2), z1 + math.floor(d / 2), facing, false, false)
  frames(2)
  value(tag, tostring(st) .. " " .. lot.name .. " " .. x1 .. "," .. z1 .. " " .. w .. "x" .. d)
  value(tag .. ".buildings", count("Building", x1, z1, x1 + w - 1, z1 + d - 1))
  return st == 0
end

-- The department table of the dump: { key = { ideal, expenses } }.
local function dept_table()
  local t = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return t end
  local f = io.open(path, "r")
  if not f then return t end
  for line in f:lines() do
    local _, _, k, ideal, exp = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then t[k] = { tonumber(ideal) or 0, tonumber(exp) or 0 } end
  end
  f:close()
  return t
end

-- The departments whose figures changed between two tables, sorted; each change is a value.
local function changed(tag, before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] ~= b[1] or v[2] ~= b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  local i = 1
  while keys[i] do
    local k = keys[i]
    local b = before[k] or { 0, 0 }
    value(tag .. ".upkeep." .. k, (after[k][1] - b[1]) .. " " .. (after[k][2] - b[2]))
    i = i + 1
  end
  return keys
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

-- The monthly net of each look, by tag.
local NET = {}

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  budget_rows(tag)
  local i = 0
  while i <= 11 do
    value(tag .. ".tax." .. TAX_NAMES[i], tostring(port("tax", i)))
    i = i + 1
  end
  if s then
    NET[tag] = snapnum(s, "month_income") - snapnum(s, "month_expense")
    value(tag .. ".net", NET[tag])
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Every civic department the lots changed, in one sorted list.
local CIVIC_DEPTS = {}

-- Every civic department at `fraction`, each answer a value.
local function fund_all(fraction, tag)
  local i = 1
  while CIVIC_DEPTS[i] do
    local ok = port("set_funding", tonumber(CIVIC_DEPTS[i], 16), fraction)
    value(tag .. "." .. CIVIC_DEPTS[i], tostring(ok) .. " " .. fraction)
    i = i + 1
  end
end

-- Coal plant 7..10 x 2..5, roads x = 11 and x = 21 (z 6..40), homes 12..15, light industry 7..10, a pipe at x = 16
-- with a tower at 17,6, the seven civic lots west of the east road (x 17..20, rows 9..35), every civic department
-- at 120 percent, then the 100000 deposit.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  NET, CIVIC_DEPTS = {}, {}
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  local seen = {}
  local i = 1
  while CIVIC[i] do
    local e = CIVIC[i]
    local lot = lot_named(PLAY.LOTS[e[1]] or e[1])
    if expect(lot ~= nil, "no catalog lot for " .. e[1]) then
      guard()
      local before = dept_table()
      local f0 = play_funds()
      try_lot(e[1], 21 - lot.w, e[2], 0, e[3])
      local f1 = play_funds()
      if f0 ~= nil and f1 ~= nil then value(e[3] .. ".cost", f0 - f1) end
      local keys = changed(e[3], before, dept_table())
      local j = 1
      while keys[j] do
        if not seen[keys[j]] then
          seen[keys[j]] = true
          table.insert(CIVIC_DEPTS, keys[j])
        end
        j = j + 1
      end
    end
    i = i + 1
  end
  table.sort(CIVIC_DEPTS)
  value("civic.departments", table.concat(CIVIC_DEPTS, ","))
  expect(CIVIC_DEPTS[1] ~= nil, "no civic department changed when the civic lots were placed")
  fund_all(1.2, "overfund")
  port("deposit", 100000)
  value("deposit", 100000)
  return true
end

-- The average monthly net of months first..last (nil when one is missing).
local function mean_net(first, last)
  local sum, n = 0, 0
  local k = first
  while k <= last do
    if NET["m" .. k] == nil then return nil end
    sum = sum + NET["m" .. k]
    n = n + 1
    k = k + 1
  end
  return sum / n
end

main(function()
  case("rosetta2_city_budget_deficit_recovery.raise_taxes_cut_funding", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 2) then return end
    step_taxes({ all = 12 }, "taxes_up")
    fund_all(0.8, "cut")
    look("fixed")
    if not run_months(3, 6) then return end
    local before, after = NET["m2"], mean_net(4, 6)
    value("recovery", tostring(before) .. " -> " .. tostring(after))
    if before ~= nil and after ~= nil then
      expect(after > before, "the monthly net did not improve after the tax rise and the funding cut: "
        .. before .. " -> " .. after)
    end
    expect((play_funds() or 1) > 0, "the treasury is empty at month 6")
    leave_city()
  end)

  case("rosetta2_city_budget_deficit_recovery.bond_instead_of_cut", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 2) then return end
    local f0 = play_funds()
    local ok, borrowed = port("bond", 25000)
    local f1 = play_funds()
    value("bond", tostring(ok) .. " " .. tostring(borrowed))
    if f0 ~= nil and f1 ~= nil then value("bond.funds_delta", f1 - f0) end
    look("bonded")
    if not run_months(3, 6) then return end
    value("trend", tostring(NET["m2"]) .. " -> " .. tostring(mean_net(4, 6)))
    expect((play_funds() or 1) > 0, "the treasury is empty at month 6")
    leave_city()
  end)
end)
