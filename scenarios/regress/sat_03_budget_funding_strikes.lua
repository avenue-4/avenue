-- scenarios/regress/sat_03_budget_funding_strikes.lua: department funding slashed and restored, and what the budget
-- lines say at every step.
--   police_ramp: a precinct funded 0, 50, 100 and 120 percent, a month at each, from the first month close on;
--   school_strike_restore / hospital_strike_restore: a school (a hospital) cut to 0 percent for a month, then restored;
--   four_services_cut_restore: a precinct, a fire station, a school and a hospital all cut to 0, then half funded, then
--     restored, with the budget read at the same instant each time.
-- Behaviour: a department's expense is its ideal funding times the funding slider (plus a floor the other
--   departments pay), the budget shows the new expense at once (before the month closes), the ideal funding does not
--   move with the slider, and a department set back to 100 percent costs exactly what it cost before the cut.
-- Why: the town, the placement and the stages are those of diff/budget_b_loans_strikes.lua, whose month expenses the
--   original game produced twice (evidence/original-snapshots/budget_b_loans_strikes.*.txt: 437 for the precinct,
--   712 for the school and 1512 for the hospital at 100 percent, 312 with the department cut to 0, 375 at half and
--   462 at 120 percent for the precinct); the combined case has no recording and only compares the budget with itself.
-- Port only (the funding sliders and the dump are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_03
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The expense the budget keeps when every service department is cut to 0 (the original's own number for this town).
local FLOOR = 312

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

-- Distinct keys only.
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

-- Every listed department to `fraction`; each must exist.
local function fund(keys, fraction, tag)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value(tag .. "." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    expect_eq(ok, true, "set_funding of department " .. keys[i] .. " to " .. tostring(fraction))
    i = i + 1
  end
end

-- A snapshot, and the sums of the departments' ideal funding and expenses: s, ideal, expenses.
local function look(tag)
  local s = snapshot(tag)
  local ideal, exp = 0, 0
  for _, v in pairs(dept_table()) do
    ideal = ideal + v[1]
    exp = exp + v[2]
  end
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".dept.ideal", ideal)
  value(tag .. ".dept.expenses", exp)
  return s, ideal, exp
end

-- One month (the date must move) and its snapshot.
local function month(tag)
  if not advance_month() then
    fail_at(1, "the date did not move at " .. tag)
    return nil
  end
  return look(tag)
end

-- Coal plant, road x = 11, residential x 12..15, pipe and tower (the town of diff/budget_b_loans_strikes.lua).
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

-- `role` on the west side of the road at row z (x = 11 - width); returns the departments it created.
local function service(role, z, tag)
  local before = dept_table()
  local lot = lot_named(PLAY.LOTS[role] or role)
  step_lot(role, 11 - lot.w, z, 0, tag)
  local keys = grown(before, dept_table())
  value(tag .. ".departments", table.getn(keys))
  return keys
end

-- One service, cut to 0 for a month and restored: the budget at each step against the original's numbers.
local function strike_case(name, role, full, departments)
  case("regress.sat_03_budget_funding_strikes." .. name, function()
    if not port_has("set_funding") then return skip("port only: the sliders are the test kernel's") end
    if not town() then return end
    local keys = uniq(service(role, 20, "svc"))
    expect_eq(table.getn(keys), departments, role .. ": departments the building brings")
    local s0, i0, e0 = look("m0")
    expect_eq(snapnum(s0, "month_expense"), full, role .. ": monthly expense at 100 percent")
    expect_eq(i0, full, role .. ": ideal funding")
    expect_eq(e0, full, role .. ": department expenses at 100 percent")

    fund(keys, 0, "strike")
    local s1, i1, e1 = look("cut")
    expect_eq(snapnum(s1, "month_expense"), FLOOR, role .. ": monthly expense with the department cut to 0 (at once)")
    expect_eq(i1, full, role .. ": the ideal funding moved with the slider")
    expect_eq(e1, FLOOR, role .. ": department expenses with the department cut to 0")
    local s2 = month("m1")
    if not s2 then return end
    expect_eq(snapnum(s2, "month_expense"), FLOOR, role .. ": monthly expense after a month of strike")

    fund(keys, 1.0, "restore")
    local s3, i3 = look("restored")
    expect_eq(snapnum(s3, "month_expense"), full, role .. ": monthly expense with the department funded again (at once)")
    expect_eq(i3, full, role .. ": ideal funding after the restore")
    local s4 = month("m2")
    if not s4 then return end
    expect_eq(snapnum(s4, "month_expense"), full, role .. ": monthly expense a month after the restore")
    leave_city()
  end)
end

main(function()
  case("regress.sat_03_budget_funding_strikes.police_ramp", function()
    if not port_has("set_funding") then return skip("port only: the sliders are the test kernel's") end
    if not town() then return end
    local keys = uniq(service("police", 20, "svc"))
    expect_eq(table.getn(keys), 1, "departments the precinct brings")
    -- The other departments' share settles at the first month close (the original's own max_bonds_cap recording
    -- reads 309 before it and 312 after; the first case of a run reads 308 here), so the ramp starts a month in,
    -- where every number below is the original's.
    local s0, i0 = month("m0")
    if not s0 then return end
    expect_eq(snapnum(s0, "month_expense"), 437, "monthly expense with the precinct funded")
    expect_eq(i0, 437, "ideal funding with the precinct funded")
    -- fraction, expense the budget shows at once, expense of the month that follows (the original's numbers).
    local steps = { { 0, 312 }, { 0.5, 375 }, { 1.0, 437 }, { 1.2, 462 } }
    local i = 1
    while steps[i] do
      local f, want = steps[i][1], steps[i][2]
      fund(keys, f, "stage" .. i)
      local s, ideal = look("stage" .. i)
      expect_eq(snapnum(s, "month_expense"), want, "monthly expense at once with the precinct at " .. f)
      expect_eq(ideal, i0, "ideal funding with the precinct at " .. f)
      local m = month("m" .. i)
      if not m then return end
      expect_eq(snapnum(m, "month_expense"), want, "monthly expense a month after the precinct went to " .. f)
      i = i + 1
    end
    leave_city()
  end)

  strike_case("school_strike_restore", "school", 712, 2)
  strike_case("hospital_strike_restore", "hospital", 1512, 2)

  case("regress.sat_03_budget_funding_strikes.four_services_cut_restore", function()
    if not port_has("set_funding") then return skip("port only: the sliders are the test kernel's") end
    if not town() then return end
    local all = {}
    local roles = { "police", "fire", "school", "hospital" }
    local z, i = 20, 1
    while roles[i] do
      local got = service(roles[i], z, "svc" .. i)
      expect(table.getn(got) >= 1, roles[i] .. ": the building brought no department")
      local j = 1
      while got[j] do
        table.insert(all, got[j])
        j = j + 1
      end
      z = z + 6
      i = i + 1
    end
    local keys = uniq(all)
    -- The precinct (1), the school (2) and the hospital (2) own five departments between them.
    expect(table.getn(keys) >= 5, "only " .. table.getn(keys) .. " departments for the four services")
    local s_full, i_full, e_full = look("full")
    fund(keys, 0, "cut")
    local s_cut, i_cut, e_cut = look("cut")
    fund(keys, 0.5, "half")
    local s_half, i_half, e_half = look("half")
    fund(keys, 1.0, "restore")
    local s_back, i_back, e_back = look("restored")
    local x_full, x_cut = snapnum(s_full, "month_expense"), snapnum(s_cut, "month_expense")
    local x_half, x_back = snapnum(s_half, "month_expense"), snapnum(s_back, "month_expense")
    value("expense.full_cut_half_back", x_full .. " " .. x_cut .. " " .. x_half .. " " .. x_back)
    expect(x_cut < x_full, "cutting four services to 0 did not lower the monthly expense")
    expect(x_cut < x_half and x_half < x_full, "half funding is not between the strike and full funding")
    expect_eq(x_back, x_full, "monthly expense after the restore")
    expect_eq(e_back, e_full, "department expenses after the restore")
    expect_eq(i_cut, i_full, "ideal funding moved with the slider (cut)")
    expect_eq(i_half, i_full, "ideal funding moved with the slider (half)")
    expect_eq(i_back, i_full, "ideal funding after the restore")
    expect(e_cut < e_half and e_half < e_full, "department expenses are not ordered strike < half < full")
    leave_city()
  end)
end)
