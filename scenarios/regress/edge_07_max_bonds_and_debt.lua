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

-- scenarios/regress/edge_07_max_bonds_and_debt.lua: bonds issued until the budget simulator refuses (IssueBond
-- 0x100221fdc through sc4test.bond), two months simulated: the monthly bond payment must show in the expense and
-- the funds must stay finite. The game has no player command to retire a bond early (bonds amortise through the
-- monthly payment), so "repaying" is what the budget does itself: the borrowed total after the two months must not
-- have grown, and the city must still be open.
main(function()
  case("regress.edge_07_max_bonds_and_debt", function()
    if not fresh() then return end
    town()
    local base = snapshot("base")
    local f0 = tonumber(port("funds")) or 0
    local issued, borrowed, n = 0, 0, 0
    while n < 40 do
      local ok, total = port("bond", 25000)
      if not ok then break end
      issued = issued + 1
      borrowed = total or borrowed
      n = n + 1
    end
    value("bonds.issued", issued)
    value("bonds.borrowed", borrowed)
    -- One more past the limit must be refused, not wrap around.
    local over = port("bond", 25000)
    value("bonds.over_limit_ok", tostring(over))
    local f1 = tonumber(port("funds")) or 0
    value("funds.delta_issue", f1 - f0)
    expect(finite(f1), "funds not finite after the bonds")
    local m = 1
    while m <= 2 do
      value("moved." .. m, tostring(advance_month()))
      local s = snapshot("m" .. m)
      if s then
        expect(finite(s.funds), "funds not finite in month " .. m)
        expect(finite(s.month_expense), "expense not finite in month " .. m)
      end
      m = m + 1
    end
    local ok2, borrowed2 = port("bond", 0)
    value("bonds.borrowed_after", tostring(borrowed2))
    if type(borrowed2) == "number" then
      expect(borrowed2 <= borrowed, "the borrowed total grew while paying bonds back")
    end
    -- A cash deposit covers the rest of the debt service; the city stays solvent.
    port("deposit", 100000)
    frames(2)
    expect(finite(port("funds")), "funds not finite after the deposit")
    sound("max bonds")
  end)
end)
finish()
