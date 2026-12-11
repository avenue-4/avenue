-- scenarios/diff/budget_b_loans_strikes.lua: budget loans and department strikes, one hypothesis per case.
--   two_bonds_stacked: two bonds in sequence, the combined monthly payment and funds over three months;
--   max_bonds_cap: bonds asked for until the loan limit refuses, then two months of interest;
--   bond_early_repay: one bond, two months, then the point where the original has no early-repay entry
--     (the scripts cannot repay), so the amortisation of the open loan is followed for two more months;
--   school_strike_trigger: a funded school grows for two months, then is cut to 0 percent for four;
--   school_strike_recovery: a school cut to 0 percent for two months, then restored to 100 for three;
--   hospital_strike_recovery: the same cut and restore for a hospital;
--   police_funding_ramp: a precinct stepped 0 -> 50 -> 100 -> 120 percent, one month each;
--   transit_funding_cut: roads, a bus station and a rail station funded 100 percent for two months,
--     then their departments cut to 20 percent for three.
--   Each month compares funds, month income/expense and the department sums (as budget_edges).
-- Run: tools/sc4diff.py scenarios/diff/budget_b_loans_strikes.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "budget_b_loans_strikes.bond_early_repay", "budget_b_loans_strikes.hospital_strike_recovery", "budget_b_loans_strikes.max_bonds_cap", "budget_b_loans_strikes.police_funding_ramp", "budget_b_loans_strikes.school_strike_recovery", "budget_b_loans_strikes.school_strike_trigger", "budget_b_loans_strikes.transit_funding_cut", "budget_b_loans_strikes.two_bonds_stacked" })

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

-- A town with one service; then stages { fraction, months }: the funding is set at the start of each
-- stage (fraction nil keeps it), and the months run one by one with a reading each.
local function staged(role, stages)
  if not town() then return end
  local keys = service(role, 20, "svc")
  look("m0")
  local month, i = 0, 1
  while stages[i] do
    local st = stages[i]
    if st[1] then
      set_funding_of(keys, st[1], "stage" .. i)
      look("stage" .. i)
    end
    if not run_months(month + 1, month + st[2]) then
      leave_city()
      return
    end
    month = month + st[2]
    i = i + 1
  end
  leave_city()
end

main(function()
  case("budget_b_loans_strikes.two_bonds_stacked", function()
    if not town() then return end
    look("m0")
    bond("bond1", 10000)
    look("bond1")
    if not run_months(1, 1) then return end
    bond("bond2", 10000)
    look("bond2")
    run_months(2, 3)
    leave_city()
  end)
  case("budget_b_loans_strikes.max_bonds_cap", function()
    if not town() then return end
    look("m0")
    local k = 1
    while k <= 6 do
      bond("try" .. k, 10000)
      k = k + 1
    end
    look("limit")
    run_months(1, 2)
    leave_city()
  end)
  case("budget_b_loans_strikes.bond_early_repay", function()
    if not town() then return end
    look("m0")
    -- The per-bond limit may refuse 50000; the refusal is part of what is compared.
    if not bond("bond50k", 50000) then bond("bond10k", 10000) end
    look("bonded")
    if not run_months(1, 2) then return end
    -- No early-repay entry exists in the scripts: the payments of the open loan go on.
    look("repay_point")
    run_months(3, 4)
    leave_city()
  end)
  case("budget_b_loans_strikes.school_strike_trigger", function()
    staged("school", { { 1.0, 2 }, { 0, 4 } })
  end)
  case("budget_b_loans_strikes.school_strike_recovery", function()
    staged("school", { { 0, 2 }, { 1.0, 3 } })
  end)
  case("budget_b_loans_strikes.hospital_strike_recovery", function()
    staged("hospital", { { 0, 2 }, { 1.0, 3 } })
  end)
  case("budget_b_loans_strikes.police_funding_ramp", function()
    staged("police", { { 0, 1 }, { 0.5, 1 }, { 1.0, 1 }, { 1.2, 1 } })
  end)
  case("budget_b_loans_strikes.transit_funding_cut", function()
    if not town() then return end
    local keys, z, i = {}, 20, 1
    step_net("Rail", 4, 30, 4, 40, "rail")
    local roles = { "bus_station", "rail_station" }
    while roles[i] do
      local before = dept_table()
      if roles[i] == "rail_station" then
        step_lot("rail_station", 5, 31, 0, "svc2")
      else
        step_lot("bus_station", 10, z, 0, "svc1")
      end
      local k = grown(before, dept_table())
      local j = 1
      while k[j] do
        table.insert(keys, k[j])
        j = j + 1
      end
      i = i + 1
    end
    look("m0")
    if run_months(1, 2) then
      set_funding_of(keys, 0.2, "funding")
      look("funded")
      run_months(3, 5)
    end
    leave_city()
  end)
end)
