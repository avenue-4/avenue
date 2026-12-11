-- scenarios/diff/ord_a.lua: ordinances 1..10 of the catalog list (scenarios/lua/catalog.lua SC4ORDINANCES,
-- the game's own ordinance exemplars), one case each on a new small town, toggled on for two months and off.
--   Each case: availability and on state before; the ordinance switched on (the status and the
--   funds right after, which show the enactment money); two months with funds, month income and
--   expense each month; switched off (state and funds right after); the snapshots in between.
--   Compared: avail/on states, funds and month money.
-- Run: tools/sc4diff.py scenarios/diff/ord_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "ord_a.car_smogging", "ord_a.carpool_incentive", "ord_a.clean_air", "ord_a.cpr_training", "ord_a.free_clinics", "ord_a.gambling", "ord_a.junior_sports", "ord_a.landfill_gas_recovery", "ord_a.neighborhood_watch", "ord_a.nuclear_free_zone" })

local FIRST, LAST = 1, 10

-- Lower-case name usable in a case id.
local function slug(name)
  local s = string.lower(name)
  s = string.gsub(s, "^ordinance %- ", "")
  s = string.gsub(s, "[^%a%d]+", "_")
  return s
end

local function state(tag, id)
  local av, on = port("ordinance", id)
  value(tag, tostring(av) .. " " .. tostring(on))
end

local function money(tag)
  local s = snapshot(tag)
  value("funds." .. tag, play_funds())
  if s then
    value("expense." .. tag, s.month_expense)
    value("income." .. tag, s.month_income)
  end
end

local function ordinance_case(idx)
  local entry = SC4ORDINANCES[idx]
  if not expect(entry ~= nil, "SC4ORDINANCES has no entry " .. idx .. " (the catalog list is shorter than this file expects)") then return end
  local id = tonumber(entry[2], 16)
  case("ord_a." .. slug(entry[1]), function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    value("ordinance.name", entry[1])
    value("ordinance.id", entry[2])
    state("state.before", id)
    money("m0")
    local f0 = play_funds()
    step_ordinances({ id }, true, "on")
    state("state.on", id)
    local f1 = play_funds()
    value("funds.enact_delta", (f0 ~= nil and f1 ~= nil) and (f1 - f0) or "nil")
    snapshot("on")
    local k = 1
    while k <= 2 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        break
      end
      money("m" .. k)
      state("state.m" .. k, id)
      k = k + 1
    end
    local f2 = play_funds()
    step_ordinances({ id }, false, "off")
    state("state.off", id)
    local f3 = play_funds()
    value("funds.disenact_delta", (f2 ~= nil and f3 ~= nil) and (f3 - f2) or "nil")
    snapshot("off")
    leave_city()
  end)
end

main(function()
  local i = FIRST
  while i <= LAST do
    ordinance_case(i)
    i = i + 1
  end
end)
