-- scenarios/diff/rosetta2_ferry_and_waterfront_plop.lua: lots that only stand on the shore (the passenger ferry, the
--   ferry terminal and the beach lifeguard tower) tried inland and along the map's border, beside inland park lots
--   that stand anywhere, so the lot placer's site rules, the money a refusal must not take and the upkeep of what
--   was placed are compared. A Timbuktu small tile may have no shore: a probe that finds none records every refusal
--   and notes "no coast site".
--   ferry_lots_probe: both ferry lots inland (28,28 and 28,40) in all four facings, then on eight border spots
--     facing out of the map; three months with whatever stood;
--   beach_and_inland_parks: the lifeguard tower inland and on the eight border spots, then a gazebo, a ranger
--     station and a skate park inland (these must stand); three months.
--   Every try records its PlaceLot answer and the funds before and after (paused); each month records the snapshot
--   (money, land value, lots), the funds and the month net.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_ferry_and_waterfront_plop.lua
-- sc4test: timeout 600
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Border spots { x, z, facing }: two per side of the 64-cell tile, the lot facing out of the map.
local BORDER = {
  { 8, 1, 0 }, { 40, 1, 0 }, { 56, 8, 1 }, { 56, 40, 1 },
  { 8, 56, 2 }, { 40, 56, 2 }, { 1, 8, 3 }, { 1, 40, 3 },
}

-- PlaceLot of the catalog lot named `pat` at { x, z, facing } (top-left cell after the facing swap); the answer, the
-- funds taken and the buildings are recorded. true when it was placed.
local function try_at(pat, x, z, f, tag)
  guard()
  local lot = lot_named(pat)
  if not expect(lot ~= nil, "no catalog lot for " .. pat) then return false end
  local w, d = lot.w, lot.d
  if f == 1 or f == 3 then w, d = d, w end
  local f0 = play_funds()
  local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), f, false, false)
  frames(2)
  local f1 = play_funds()
  value(tag, tostring(st) .. " " .. lot.name .. " " .. x .. "," .. z .. " f" .. f .. " " .. w .. "x" .. d)
  if f0 ~= nil and f1 ~= nil then
    value(tag .. ".funds_delta", f0 - f1)
    if st ~= 0 then expect(f0 == f1, tag .. ": a refused placement took " .. (f0 - f1)) end
  end
  if st == 0 then value(tag .. ".buildings", count("Building", x, z, x + w - 1, z + d - 1)) end
  return st == 0
end

-- `pat` on every border spot until one is accepted; the count of refusals and the spot taken are values.
local function probe(pat, tag)
  local i = 1
  while BORDER[i] do
    local b = BORDER[i]
    if try_at(pat, b[1], b[2], b[3], tag .. ".border" .. i) then
      value(tag .. ".site", b[1] .. "," .. b[2] .. " f" .. b[3])
      return true
    end
    i = i + 1
  end
  value(tag .. ".site", "none")
  note("no coast site for " .. pat)
  return false
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "month_expense") >= 0, tag .. ": negative month expense")
  end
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

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  return true
end

main(function()
  case("rosetta2_ferry_and_waterfront_plop.ferry_lots_probe", function()
    if not fresh() then return end
    local f = 0
    while f <= 3 do
      try_at("Utils1x2_passengerferry", 28, 28, f, "inland.passenger.f" .. f)
      try_at("Utils3x3_ferry_terminal", 28, 40, f, "inland.terminal.f" .. f)
      f = f + 1
    end
    probe("Utils1x2_passengerferry", "passenger")
    probe("Utils3x3_ferry_terminal", "terminal")
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)

  case("rosetta2_ferry_and_waterfront_plop.beach_and_inland_parks", function()
    if not fresh() then return end
    try_at("PZ2x1_LifeGardtower", 28, 28, 0, "inland.lifeguard")
    probe("PZ2x1_LifeGardtower", "lifeguard")
    local placed = 0
    if try_at("PZ1x1_gazebo", 20, 20, 0, "gazebo") then placed = placed + 1 end
    if try_at("PZ2x1_RangerStation", 22, 20, 0, "ranger") then placed = placed + 1 end
    if try_at("PZ2x1_Skate", 25, 20, 0, "skate") then placed = placed + 1 end
    value("inland.placed", placed)
    expect(placed > 0, "no inland park lot was placed")
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)
end)
