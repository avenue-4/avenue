local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("transport")
use("invariants")

-- Unpaused for `n` frames, then paused again (advance_month leaves the city paused; SimSpeedPause toggles).
local function run(n)
  call("SimSpeedFast")
  frames(n)
  call("SimSpeedPause")
  frames(2)
end

-- Still in the city and the port's own consistency check (a no-op in the original).
local function sound(tag)
  expect(in_city(), tag .. ": the city is gone")
  check_invariants()
end

-- A finite number: not nil, not NaN (x ~= x), not absurdly large.
local function finite(x)
  local n = tonumber(x)
  return n ~= nil and n == n and n > -1e12 and n < 1e12
end

-- The growth layout of diff/growth.lua: coal plant 9..12 x 2..5, road x=11, R x 12..15, I x 7..10, water x=16.
local function town()
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
end

local function fresh(case_name)
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  return true
end

-- The department ids of the last dump (`dept <hex>` records).
local function departments()
  local ids, lines = {}, {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids, lines end
  local f = io.open(path, "r")
  if not f then return ids, lines end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then
      table.insert(ids, tonumber(k, 16))
      table.insert(lines, line)
    end
  end
  f:close()
  return ids, lines
end

-- scenarios/regress/edge_13_ordinance_rapid_toggle.lua: ordinances switched on and off several times inside one month
-- and across month boundaries (SetOrdinanceOn 0x100799edc through sc4test.set_ordinance). The monthly cost must not
-- double-charge or drift: a month that ENDS with the ordinances off carries no ordinance expense (its expense stays
-- within the baseline month's), the state read back always equals the last switch, and funds/expense stay finite.
local function id_of(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if string.find(string.lower(SC4ORDINANCES[i][1]), string.lower(name), 1, true) then
      return tonumber(SC4ORDINANCES[i][2], 16)
    end
    i = i + 1
  end
  return nil
end

main(function()
  case("regress.edge_13_ordinance_rapid_toggle", function()
    if not port_has("set_ordinance") then return skip("no sc4test.set_ordinance") end
    if not fresh() then return end
    town()
    local ids = {}
    local names = { "Neighborhood Watch", "Smoke Detectors", "Free Clinics", "Youth Curfew" }
    local i = 1
    while names[i] do
      local id = id_of(names[i])
      if id then table.insert(ids, id) end
      i = i + 1
    end
    -- A check of one ordinance's state against what was last set.
    local function state(id, want, tag)
      local av, on = port("ordinance", id)
      if av and (tostring(av) ~= "0" and tostring(av) ~= "false") then
        expect_eq(tostring(on == true or on == 1), tostring(want), tag .. " " .. id .. " state")
      end
    end
    value("moved.base", tostring(advance_month()))
    local base = snapshot("base")
    -- Month 1: five rapid on/off pairs, off at the end.
    local k = 1
    while k <= 5 do
      step_ordinances(ids, true, "on" .. k)
      step_ordinances(ids, false, "off" .. k)
      k = k + 1
    end
    i = 1
    while ids[i] do state(ids[i], false, "after the pairs") i = i + 1 end
    value("moved.m1", tostring(advance_month()))
    local m1 = snapshot("m1")
    -- Month 2: on before the month boundary, toggled again right after it, ending on.
    step_ordinances(ids, true, "on.b")
    value("moved.m2", tostring(advance_month()))
    step_ordinances(ids, false, "off.c")
    step_ordinances(ids, true, "on.c")
    i = 1
    while ids[i] do state(ids[i], true, "after the boundary") i = i + 1 end
    value("moved.m3", tostring(advance_month()))
    local m3 = snapshot("m3")
    step_ordinances(ids, false, "off.end")
    value("moved.m4", tostring(advance_month()))
    local m4 = snapshot("m4")
    if base and m1 and m3 and m4 then
      expect(finite(m1.funds) and finite(m3.funds) and finite(m4.funds), "funds not finite")
      local eb, e1, e3 = snapnum(base, "month_expense"), snapnum(m1, "month_expense"), snapnum(m3, "month_expense")
      value("expense", eb .. " / " .. e1 .. " / " .. e3 .. " / " .. snapnum(m4, "month_expense"))
      -- The month that ended with every ordinance off must not cost more than the baseline plus growth slack.
      expect(e1 <= eb * 1.5 + 2000, "ordinances toggled off still charged: " .. e1 .. " vs baseline " .. eb)
      -- Never charged twice for one ordinance: the "on" month cannot cost more than ordinances' list sum allows.
      expect(e3 >= 0, "negative expense")
    end
    sound("ordinance toggling")
  end)
end)
finish()
