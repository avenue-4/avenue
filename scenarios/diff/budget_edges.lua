-- scenarios/diff/budget_edges.lua: budget edge cases over a few months.
--   bond_10k / bond_50k: a bond at the limit and one above it (refused); bond_repay: the payments of
--   an open bond over six months; school_zero, hospital_zero, police_fire_zero, utility_zero: the
--   departments of those buildings funded at 0 percent (strike, closed buildings, no upkeep);
--   deficit: no tax income and several services with the budget guard off; surplus: a large deposit
--   with the services unfunded. Each month compares funds, month income/expense and department sums.
-- Run: tools/sc4diff.py scenarios/diff/budget_edges.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "budget_edges.bond_10k", "budget_edges.bond_50k", "budget_edges.bond_repay", "budget_edges.deficit", "budget_edges.hospital_zero", "budget_edges.police_fire_zero", "budget_edges.school_zero", "budget_edges.surplus", "budget_edges.utility_zero" })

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

-- The departments whose ideal funding or expenses grew between two tables.
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

local function set_funding_of(keys, fraction, tag)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value(tag .. "." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    i = i + 1
  end
  if not keys[1] then value(tag .. ".none", "no department grew") end
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  local t = dept_table()
  local ideal, exp = 0, 0
  for _, v in pairs(t) do
    ideal = ideal + v[1]
    exp = exp + v[2]
  end
  value(tag .. ".dept.ideal", ideal)
  value(tag .. ".dept.expenses", exp)
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      value("stopped.m" .. k, "the date did not move")
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Coal plant, road x = 11, residential x 12..15, pipe and tower; services go on the west side of the road.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

local function bond(tag, amount)
  local ok, borrowed = port("bond", amount)
  value(tag, tostring(ok) .. " " .. tostring(borrowed) .. " funds " .. tostring(play_funds()))
  return ok
end

-- Places `role` on the west of the road at row z (x = 11 - width); returns the departments it created.
local function service(role, z, tag)
  local before = dept_table()
  local lot = lot_named(PLAY.LOTS[role] or role)
  step_lot(role, 11 - lot.w, z, 0, tag)
  local keys = grown(before, dept_table())
  value(tag .. ".departments", table.getn(keys))
  return keys
end

-- A case: a town, one service group funded at `fraction`, then months.
local function funded(roles, fraction, months)
  if not town() then return end
  local keys, z, i = {}, 20, 1
  while roles[i] do
    local k = service(roles[i], z, "svc" .. i)
    local j = 1
    while k[j] do
      table.insert(keys, k[j])
      j = j + 1
    end
    z = z + 5
    i = i + 1
  end
  look("m0")
  if run_months(1, 1) then
    set_funding_of(keys, fraction, "funding")
    look("funded")
    run_months(2, months)
  end
  leave_city()
end

main(function()
  case("budget_edges.bond_10k", function()
    if not town() then return end
    look("m0")
    bond("bond", 10000)
    look("bonded")
    run_months(1, 3)
    leave_city()
  end)
  case("budget_edges.bond_50k", function()
    if not town() then return end
    look("m0")
    bond("bond", 50000)
    look("bonded")
    run_months(1, 3)
    leave_city()
  end)
  case("budget_edges.bond_repay", function()
    if not town() then return end
    bond("bond", 10000)
    look("bonded")
    run_months(1, 6)
    leave_city()
  end)
  case("budget_edges.school_zero", function() funded({ "school" }, 0, 4) end)
  case("budget_edges.hospital_zero", function() funded({ "hospital" }, 0, 4) end)
  case("budget_edges.police_fire_zero", function() funded({ "police", "fire" }, 0, 4) end)
  case("budget_edges.utility_zero", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    PLAY.debt = false
    local before = dept_table()
    step_lot("coal", 9, 12, 0, "plant")
    local keys = grown(before, dept_table())
    value("plant.departments", table.getn(keys))
    before = dept_table()
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    local wk = grown(before, dept_table())
    value("tower.departments", table.getn(wk))
    local i = 1
    while wk[i] do
      table.insert(keys, wk[i])
      i = i + 1
    end
    look("m0")
    if run_months(1, 1) then
      set_funding_of(keys, 0, "funding")
      look("funded")
      run_months(2, 4)
    end
    leave_city()
  end)
  case("budget_edges.deficit", function()
    if not town() then return end
    PLAY.debt = true
    step_lot("police", 8, 20, 0, "police")
    step_lot("hospital", 7, 25, 0, "hospital")
    step_lot("school", 8, 31, 0, "school")
    step_taxes({ all = 0 }, "tax0")
    look("m0")
    run_months(1, 4)
    PLAY.debt = false
    leave_city()
  end)
  case("budget_edges.surplus", function()
    if not town() then return end
    local ok, paid = port("deposit", 200000)
    value("deposit", tostring(ok) .. " " .. tostring(paid) .. " funds " .. tostring(play_funds()))
    step_taxes({ all = 15 }, "tax15")
    look("m0")
    run_months(1, 3)
    leave_city()
  end)
end)
