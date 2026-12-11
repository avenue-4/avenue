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

-- scenarios/regress/edge_06_funding_slider_extremes.lua: every department's funding slider walked
-- 100% -> 0% -> 120% -> 50% -> 100% (cISC4DepartmentBudget::SetFundingPercentage 0x100245e26 through
-- sc4test.set_funding), one game month at each value. Funds, income and expense must stay finite numbers (no NaN, no
-- overflow), and after the walk back to 100% every department must spend exactly its ideal funding (no phantom slider
-- drift).
-- months:<n> game months per step (default 1).
main(function()
  case("regress.edge_06_funding_slider_extremes", function()
    if not fresh() then return end
    town()
    local ids, before = departments()
    value("departments", table.getn(ids))
    if table.getn(ids) == 0 then return skip("no dept records in the dump (original without dump or no budget)") end
    local steps = { 1.0, 0.0, 1.2, 0.5, 1.0 }
    local per = argnum("months", 1)
    local i = 1
    while steps[i] do
      step_funding(ids, steps[i], "fund" .. i)
      local m = 1
      while m <= per do
        value("moved." .. i .. "." .. m, tostring(advance_month()))
        local s = snapshot("f" .. i .. "m" .. m)
        if s then
          expect(finite(s.funds), "funds not finite at step " .. i .. ": " .. tostring(s.funds))
          expect(finite(s.month_income), "income not finite at step " .. i)
          expect(finite(s.month_expense), "expense not finite at step " .. i)
        end
        m = m + 1
      end
      i = i + 1
    end
    local ids2, after = departments()
    expect_eq(table.getn(ids2), table.getn(ids), "number of departments")
    -- `spending` adds up over the months and `ideal` follows the growing town, so only what the slider owns is
    -- compared: the same departments in the same order, and back at 100% each one's expenses equal its ideal.
    local k = 1
    while before[k] do
      expect_eq(ids2[k], ids[k], "department " .. k)
      local _, _, ideal, spent = string.find(after[k] or "", "ideal=(%S+) expenses=(%S+)")
      expect(ideal ~= nil and tonumber(spent) == tonumber(ideal), "dept record " .. k .. " drifted from 100%: " .. tostring(after[k]))
      k = k + 1
    end
    sound("funding walk")
  end)
end)
finish()
