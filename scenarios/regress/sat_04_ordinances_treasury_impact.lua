-- scenarios/regress/sat_04_ordinances_treasury_impact.lua: ordinances enacted and repealed, their flags and what they
-- do to the monthly expense and the treasury.
--   pile_on_and_repeal_cycle: eight ordinances on and off across month boundaries and in the middle of a month,
--     with every flag read after every step and the expense and the funds of every month checked;
--   flags_exact_without_time: the flags of the same eight ordinances in the town after its first month, with no more
--     time run: off, on, off, each alone, and enacting or repealing twice the same as once;
--   partial_enact_then_repeal: three ordinances, then four more, then all repealed, a month each.
-- Behaviour: an available ordinance is off in a new town, SetOrdinanceOn turns it on and off again, each flag is
--   independent of the others, an ordinance in force when the month closes raises the monthly expense and repealing
--   it brings the expense back down, and the treasury pays the month's bill one month later.
-- Why: the town and the sequence of pile_on_and_repeal_cycle are those of diff/adv_economy_bankruptcy.lua
--   (ordinance_pile_on); the original game answered 7 available ordinances out of the 8, a monthly expense of 1370 with
--   none, 1691 with all, 1440 after the repeal, and a treasury that paid the ordinance bill a month late
--   (evidence/original-snapshots/adv_economy_bankruptcy.ordinance_pile_on.txt). The amounts depend on the growth of the
--   month, so the checks are the orderings and flags that follow from the rules above, not those amounts.
-- Port only (the ordinance switches, the funds and the dump are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_04
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NAMES = { "Ordinance - Smoke Detectors", "Ordinance - Neighborhood Watch", "Ordinance - Free Clinics",
  "Ordinance - Junior Sports", "Ordinance - CPR Training", "Ordinance - Pro-reading campaign",
  "Ordinance - Youth Curfew", "Ordinance - Shuttle Service" }
-- The ordinance the town is too small to unlock in its first months (not available in the original's run).
local LOCKED = "Ordinance - Junior Sports"

-- The id of an ordinance by its catalog name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- The ids of NAMES (all of them must be in the catalog).
local function all_ids()
  local ids, i = {}, 1
  while NAMES[i] do
    local id = oid(NAMES[i])
    expect(id ~= nil, NAMES[i] .. " is not in the ordinance catalog")
    ids[i] = id
    i = i + 1
  end
  return ids
end

-- Available and on flags of an ordinance as booleans.
local function flags(id)
  local av, on = port("ordinance", id)
  return av == 1, on == 1
end

-- Every ordinance in `ids` that is available is on (when `want` is true) or off; the locked one is left alone when on.
local function expect_flags(ids, want, what)
  local i = 1
  while ids[i] do
    local av, on = flags(ids[i])
    if NAMES[i] == LOCKED then
      if not want then expect_eq(on, false, what .. ": " .. NAMES[i]) end
    elseif av then
      expect_eq(on, want, what .. ": " .. NAMES[i])
    end
    i = i + 1
  end
end

-- The number of available ordinances among `ids`.
local function available(ids)
  local n, i = 0, 1
  while ids[i] do
    local av = flags(ids[i])
    if av then n = n + 1 end
    i = i + 1
  end
  return n
end

-- Coal plant, road, a zoned town and civic services (the town of diff/adv_economy_bankruptcy.lua).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_zone(4, 12, 45, 15, 50, "zone.C")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  step_net("Road", 17, 16, 17, 44, "road2")
  step_lot("police", 18, 16, 0, "police")
  step_lot("fire", 18, 22, 0, "fire")
  step_lot("school", 18, 28, 0, "school")
  step_lot("clinic", 18, 34, 0, "clinic")
  return true
end

local function look(tag)
  local s = snapshot(tag)
  if s then value(tag .. ".expense", snapnum(s, "month_expense")) end
  return s
end

-- One month (the date must move) and its snapshot.
local function month(tag)
  if not advance_month() then
    fail_at(1, "the date did not move at " .. tag)
    return nil
  end
  return look(tag)
end

-- Unpaused for `n` days (a toggle in the middle of a month), then paused.
local function run_days(n)
  call("SimSpeedFast")
  days(n, 4000)
  call("SimSpeedPause")
  frames(2)
end

main(function()
  case("regress.sat_04_ordinances_treasury_impact.pile_on_and_repeal_cycle", function()
    if not port_has("set_ordinance") then return skip("port only: the switches are the test kernel's") end
    if not town() then return end
    local ids = all_ids()
    expect_eq(table.getn(ids), 8, "ordinances found in the catalog")
    expect_flags(ids, false, "off in a new town")
    local m0 = look("m0")
    local base = month("off1")
    if not base then return end
    -- Seven of the eight can be enacted at this size (the original's own answer); Junior Sports needs a bigger town.
    expect_eq(available(ids), 7, "ordinances available after the first month")
    expect_eq((flags(oid(LOCKED))), false, LOCKED .. " is available in a town this size")

    step_ordinances(ids, true, "on")
    expect_flags(ids, true, "enacted")
    local on = month("on2")
    if not on then return end
    expect(snapnum(on, "month_expense") > snapnum(base, "month_expense"), "the ordinances did not raise the monthly expense")
    expect_flags(ids, true, "still in force after the month")

    run_days(12)
    step_ordinances(ids, false, "mid_off")
    expect_flags(ids, false, "repealed in the middle of a month")
    look("mid_off")
    local mixed = month("mixed3")
    if not mixed then return end
    expect(snapnum(mixed, "month_expense") < snapnum(on, "month_expense"), "the repeal did not lower the monthly expense")
    -- The treasury pays the bill of the month the ordinances were in force one month later: the month after the
    -- enactment left more money than the month after the repeal.
    local d_base = snapnum(base, "funds") - snapnum(m0, "funds")
    local d_after_on = snapnum(mixed, "funds") - snapnum(on, "funds")
    value("delta.base_after_on", d_base .. " " .. d_after_on)
    expect(d_after_on < d_base, "the month that paid for the ordinances cost the treasury no more than a month without them")

    step_ordinances(ids, true, "on_again")
    expect_flags(ids, true, "enacted again")
    local on2 = month("on24")
    if not on2 then return end
    expect(snapnum(on2, "month_expense") > snapnum(mixed, "month_expense"), "the ordinances back in force did not raise the expense")
    step_ordinances(ids, false, "off_again")
    expect_flags(ids, false, "repealed again")
    local off2 = month("off25")
    if not off2 then return end
    local x_on, x_mixed, x_off = snapnum(on2, "month_expense"), snapnum(mixed, "month_expense"), snapnum(off2, "month_expense")
    value("expense.on_mixed_off", x_on .. " " .. x_mixed .. " " .. x_off)
    expect(x_off < x_on, "the second repeal did not lower the monthly expense")
    -- The repealed months cost about the same as each other and far less than the months in force.
    expect(math.abs(x_off - x_mixed) < x_on - x_off, "the repealed months differ more than the repeal saves")
    local d_on2 = snapnum(on2, "funds") - snapnum(mixed, "funds")
    local d_off2 = snapnum(off2, "funds") - snapnum(on2, "funds")
    value("delta.on2_off2", d_on2 .. " " .. d_off2)
    expect(d_off2 < d_on2, "the month that paid for the second enactment cost the treasury no more than the one before it")
    leave_city()
  end)

  case("regress.sat_04_ordinances_treasury_impact.flags_exact_without_time", function()
    if not port_has("set_ordinance") then return skip("port only: the switches are the test kernel's") end
    -- A bare new city has none of the eight available yet (the ordinance simulator unlocks them at a month close),
    -- so the flags are switched in the town after its first month, paused: no more time runs from here on.
    if not town() then return end
    local ids = all_ids()
    expect_flags(ids, false, "off in a new town")
    expect_eq(available(ids), 0, "ordinances available before the first month closes")
    if not month("m1") then return end
    local day = sim_day()
    expect_eq(available(ids), 7, "ordinances available after the first month")
    expect_eq((flags(oid(LOCKED))), false, LOCKED .. " is available in a town this size")
    expect_flags(ids, false, "off after the first month")
    -- One at a time: only the ordinance touched changes.
    local i = 1
    while ids[i] do
      local av = flags(ids[i])
      if av then
        expect_eq(port("set_ordinance", ids[i], true), true, "SetOrdinanceOn " .. NAMES[i])
        local j = 1
        while ids[j] do
          local _, on = flags(ids[j])
          expect_eq(on, j == i, NAMES[j] .. " while only " .. NAMES[i] .. " is on")
          j = j + 1
        end
        expect_eq(port("set_ordinance", ids[i], false), true, "SetOrdinanceOn(false) " .. NAMES[i])
        local _, on_after = flags(ids[i])
        expect_eq(on_after, false, NAMES[i] .. " after the repeal")
      end
      i = i + 1
    end
    -- Enacting twice is the same as once, on the first ordinance of the list the town can enact.
    local k = 1
    while ids[k] and not flags(ids[k]) do k = k + 1 end
    if not expect(ids[k] ~= nil, "no ordinance of the list is available in a new city") then return end
    local first = ids[k]
    expect_eq(port("set_ordinance", first, true), true, "SetOrdinanceOn " .. NAMES[k])
    expect_eq(port("set_ordinance", first, true), true, "SetOrdinanceOn " .. NAMES[k] .. " a second time")
    local _, on = flags(first)
    expect_eq(on, true, NAMES[k] .. " enacted twice")
    local j = 1
    while ids[j] do
      local _, other = flags(ids[j])
      expect_eq(other, j == k, NAMES[j] .. " while only " .. NAMES[k] .. " is enacted twice")
      j = j + 1
    end
    expect_eq(port("set_ordinance", first, false), true, "SetOrdinanceOn(false) " .. NAMES[k])
    expect_eq(port("set_ordinance", first, false), true, "SetOrdinanceOn(false) " .. NAMES[k] .. " a second time")
    _, on = flags(first)
    expect_eq(on, false, NAMES[k] .. " repealed twice")
    expect_flags(ids, false, "every ordinance off at the end")
    expect_eq(sim_day(), day, "the date moved while the flags were switched")
    leave_city()
  end)

  case("regress.sat_04_ordinances_treasury_impact.partial_enact_then_repeal", function()
    if not port_has("set_ordinance") then return skip("port only: the switches are the test kernel's") end
    if not town() then return end
    local ids = all_ids()
    look("m0")
    local base = month("m1")
    if not base then return end
    -- Three first, then the rest of the available ones.
    local a, b = { ids[1], ids[2], ids[3] }, {}
    local i = 5
    while ids[i] do
      table.insert(b, ids[i])
      i = i + 1
    end
    step_ordinances(a, true, "enact_a")
    local j = 1
    while ids[j] do
      local _, on = flags(ids[j])
      expect_eq(on, j <= 3, NAMES[j] .. " after enacting the first three")
      j = j + 1
    end
    local with_a = month("m2")
    if not with_a then return end
    expect(snapnum(with_a, "month_expense") > snapnum(base, "month_expense"),
      "three ordinances did not raise the monthly expense")
    step_ordinances(b, true, "enact_b")
    j = 1
    while ids[j] do
      local _, on = flags(ids[j])
      expect_eq(on, j ~= 4, NAMES[j] .. " after enacting the rest (the locked one stays off)")
      j = j + 1
    end
    local with_ab = month("m3")
    if not with_ab then return end
    step_ordinances(ids, false, "repeal")
    expect_flags(ids, false, "repealed")
    local off = month("m4")
    if not off then return end
    expect(snapnum(off, "month_expense") < snapnum(with_ab, "month_expense"),
      "repealing every ordinance did not lower the monthly expense")
    leave_city()
  end)
end)
