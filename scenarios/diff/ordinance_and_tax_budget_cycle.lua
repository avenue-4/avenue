-- scenarios/diff/ordinance_and_tax_budget_cycle.lua: several ordinances and the R/C/I tax rates changed over a year.
--   enact_revoke_cycle: a grown town enacts three ordinances (month 2), raises every tax (month 4), revokes one
--     ordinance and cuts the commercial and industrial taxes (month 6); each month records funds, month income and
--     expense, the RCI demand ids and the population, so the treasury and demand response are compared;
--   tax_ladder_demand: residential tax stepped 5 -> 9 -> 14 percent a month apart with the ordinances left alone;
--     the demand of the three residential wealth classes is read after each step;
--   reload_mid_cycle: ordinances on and taxes raised, the city saved and reloaded (port: dump comparison), then
--     two more months must keep the same ordinance state and a treasury that moves.
-- Run: tools/sc4diff.py scenarios/diff/ordinance_and_tax_budget_cycle.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NAMES = { "Ordinance - Clean Air", "Ordinance - Neighborhood Watch", "Ordinance - Junior Sports" }

-- Hex id of an ordinance by its catalog name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

local function ids_of(names)
  local ids, i = {}, 1
  while names[i] do
    local id = oid(names[i])
    if id then table.insert(ids, id) end
    i = i + 1
  end
  return ids
end

local function states(tag)
  local ids, i = ids_of(NAMES), 1
  while ids[i] do
    local av, on = port("ordinance", ids[i])
    value(tag .. ".ord" .. i, tostring(av) .. " " .. tostring(on))
    i = i + 1
  end
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(s.pop ~= nil and tonumber(s.pop) ~= nil and tonumber(s.pop) >= 0, tag .. ": the snapshot has no population row, or a negative one")
  end
  states(tag)
  return s
end

local function run_months(first, last, hook)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    if hook then hook(k) end
    k = k + 1
  end
  return true
end

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 36, "zone.R")
  step_zone(4, 7, 16, 10, 26, "zone.C")
  step_zone(8, 7, 30, 10, 44, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("ordinance_and_tax_budget_cycle.enact_revoke_cycle", function()
    if not town() then return end
    look("m0")
    local f0 = play_funds()
    local ok = run_months(1, 6, function(k)
      if k == 2 then
        step_ordinances(ids_of(NAMES), true, "enact")
        value("funds.enact_delta", (f0 ~= nil and play_funds() ~= nil) and (play_funds() - f0) or "nil")
        look("enacted")
      elseif k == 4 then
        step_taxes({ all = 10 }, "tax_up")
        look("tax_up")
      elseif k == 5 then
        local ids = ids_of(NAMES)
        step_ordinances({ ids[2] }, false, "revoke")
        step_taxes({ [3] = 6, [4] = 6, [5] = 6, [6] = 6, [7] = 6, [8] = 7, [9] = 7, [10] = 7, [11] = 7 }, "tax_ci_cut")
        look("revoked")
      end
    end)
    if ok then
      local s = PLAY.last
      value("final.pop", snapnum(s, "pop"))
      value("final.tax0", tostring(port("tax", 0)))
      value("final.tax4", tostring(port("tax", 4)))
    end
    leave_city()
  end)

  case("ordinance_and_tax_budget_cycle.tax_ladder_demand", function()
    if not town() then return end
    step_taxes({ [0] = 5, [1] = 5, [2] = 5 }, "r5")
    if not run_months(1, 2) then return end
    step_taxes({ [0] = 9, [1] = 9, [2] = 9 }, "r9")
    if not run_months(3, 4) then return end
    step_taxes({ [0] = 14, [1] = 14, [2] = 14 }, "r14")
    run_months(5, 6)
    if sc4test then expect_eq(port("tax", 0), 14, "the residential tax rate was not kept") end
    leave_city()
  end)

  case("ordinance_and_tax_budget_cycle.reload_mid_cycle", function()
    if not town() then return end
    step_ordinances(ids_of(NAMES), true, "enact")
    step_taxes({ all = 11 }, "tax_up")
    if not run_months(1, 2) then return end
    local pre = look("pre")
    expect_save_reload_same()
    local post = look("post")
    expect_eq(snapnum(post, "pop"), snapnum(pre, "pop"), "the population changed over the save check")
    run_months(3, 4)
    leave_city()
  end)
end)
