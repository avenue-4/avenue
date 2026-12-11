-- scenarios/diff/civic_funding_strike_and_recovery.lua: civic buildings whose funding is slashed and then restored.
--   all_services_strike_recovery: school, hospital, police and fire station placed; every department they create is
--     cut to 0 percent for three months (strike / underfunded state), then restored to 100 for four; each month
--     records funds, the month's expense, the department sums and the advisor count;
--   partial_cut_stepwise: the same four buildings stepped 100 -> 40 -> 10 -> 100 percent, two months each;
--   strike_save_reload: the cut held, the city saved and checked in the middle of the strike, then restored.
-- Run: tools/sc4diff.py scenarios/diff/civic_funding_strike_and_recovery.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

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
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if port_has("dump") then
    expect(s ~= nil and tonumber(s.month_income) ~= nil and tonumber(s.month_expense) ~= nil,
      tag .. ": the snapshot is missing or has no month_income / month_expense row")
  end
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".advices", snapnum(s, "advices"))
  local ideal, exp = 0, 0
  for _, v in pairs(dept_table()) do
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
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- A powered, watered town with the four services on the west side of the road; returns their departments.
local function town()
  if not play_new_city("Timbuktu", "small") then return nil end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 50, "road")
  step_zone(1, 12, 6, 15, 36, "zone.R")
  step_net("Pipe", 13, 5, 13, 36, "pipe")
  step_lot("tower", 13, 5, 0, "tower")
  local keys = {}
  local roles = { "school", "hospital", "police", "fire" }
  local z, i = 10, 1
  while roles[i] do
    local before = dept_table()
    local lot = lot_named(PLAY.LOTS[roles[i]])
    step_lot(roles[i], 11 - lot.w, z, 0, "svc" .. i)
    local k, j = grown(before, dept_table()), 1
    while k[j] do
      table.insert(keys, k[j])
      j = j + 1
    end
    z = z + 8
    i = i + 1
  end
  value("departments", table.getn(keys))
  return keys
end

-- Distinct keys only: two services may share one department.
local function uniq(keys)
  local seen, out, i = {}, {}, 1
  while keys[i] do
    if not seen[keys[i]] then
      seen[keys[i]] = true
      table.insert(out, keys[i])
    end
    i = i + 1
  end
  return out
end

main(function()
  case("civic_funding_strike_and_recovery.all_services_strike_recovery", function()
    local keys = town()
    if not keys then return end
    keys = uniq(keys)
    look("m0")
    if not run_months(1, 2) then return end
    local healthy = snapnum(PLAY.last, "month_expense")
    set_funding_of(keys, 0, "cut")
    look("cut")
    if not run_months(3, 5) then return end
    local struck = snapnum(PLAY.last, "month_expense")
    value("expense.healthy_vs_struck", tostring(healthy) .. " -> " .. tostring(struck))
    set_funding_of(keys, 1.0, "restore")
    look("restore")
    if not run_months(6, 9) then return end
    local recovered = snapnum(PLAY.last, "month_expense")
    value("expense.struck_vs_recovered", tostring(struck) .. " -> " .. tostring(recovered))
    expect(recovered >= struck, "the expenses stayed below the strike level after the funding came back")
    leave_city()
  end)

  case("civic_funding_strike_and_recovery.partial_cut_stepwise", function()
    local keys = town()
    if not keys then return end
    keys = uniq(keys)
    look("m0")
    local steps = { 1.0, 0.4, 0.1, 1.0 }
    local month, i = 0, 1
    while steps[i] do
      set_funding_of(keys, steps[i], "step" .. i)
      look("step" .. i)
      if not run_months(month + 1, month + 2) then return end
      month = month + 2
      i = i + 1
    end
    leave_city()
  end)

  case("civic_funding_strike_and_recovery.strike_save_reload", function()
    local keys = town()
    if not keys then return end
    keys = uniq(keys)
    if not run_months(1, 2) then return end
    set_funding_of(keys, 0, "cut")
    if not run_months(3, 4) then return end
    local pre = look("pre")
    expect_save_reload_same()
    local post = look("post")
    expect_eq(snapnum(post, "month_expense"), snapnum(pre, "month_expense"), "the monthly expense changed over the save check")
    set_funding_of(keys, 1.0, "restore")
    run_months(5, 7)
    leave_city()
  end)
end)
