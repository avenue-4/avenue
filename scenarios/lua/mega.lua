-- scenarios/lua/mega.lua: the shared harness of the regress/mega_* scenarios (use("mega")).
--
-- Lua 5.0 only. Loads the play and invariants helpers itself. The placement helpers (MG.net, MG.zone, MG.lot,
-- MG.row) are tolerant: a refused PlaceNetwork/PlaceZone/PlaceLot (terrain, money) is counted in MG.stat, never a
-- failure by itself. What fails a scenario: the date not moving, NaN in a snapshot, a lost city, the city
-- invariants, and every MG.soft condition (see below).
use("play")
use("invariants")

MG = { pops = {}, last_day = nil, blocks = {}, w = 64, h = 64 }
MG.stat = { net_ok = 0, net_no = 0, zone_ok = 0, zone_no = 0, lot_ok = 0, lot_no = 0 }
local KIND = { Road = 0, Rail = 1, Highway = 2, Street = 3, Pipe = 4, PowerLine = 5, Avenue = 6, Subway = 7,
  LightRail = 8, Monorail = 9, OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }

function MG.merge(def, over)
  local t = {}
  for k, v in pairs(def) do t[k] = v end
  if over then
    for k, v in pairs(over) do t[k] = v end
  end
  return t
end

--- A check of the scenario's claim `name`: the outcome is written as `value soft.<name> yes|no` and a false
--- `cond` fails the case (it is an `expect`). Claims must hold by the game's rules for the scenario that makes them.
function MG.soft(cond, name)
  local ok = cond and true or false
  value("soft." .. name, ok and "yes" or "no")
  return expect(ok, "claim not met: " .. name)
end

--- Claims that tax rate indexes `first` (default 0) and `last` (default 11) read `want` percent, as set (port only:
--- the original has no tax probe). `tag` names the phase in the claim.
function MG.tax_is(want, tag, first, last)
  if not port_has("tax") then return end
  local ends = { first or 0, last or 11 }
  local k = 1
  while ends[k] do
    local got = port("tax", ends[k])
    MG.soft(got ~= nil and math.abs(got - want) < 0.05, "tax_" .. tag .. "_" .. ends[k] .. "_is_" .. want)
    k = k + 1
  end
end

function MG.bad(v)
  return v ~= v or string.find(string.lower(tostring(v)), "nan", 1, true) ~= nil
end

--- PlaceNetwork of a straight segment; refusals are counted only.
function MG.net(kind, x1, z1, x2, z2)
  guard()
  local st = call("PlaceNetwork", KIND[kind] or kind, x1, z1, x2, z2, false)
  if st == 0 then MG.stat.net_ok = MG.stat.net_ok + 1 else MG.stat.net_no = MG.stat.net_no + 1 end
  frames(1)
  return st == 0
end

--- PlaceZone clamped to the tile.
function MG.zone(code, x1, z1, x2, z2)
  guard()
  if x1 < 0 then x1 = 0 end
  if z1 < 0 then z1 = 0 end
  if x2 > MG.w - 1 then x2 = MG.w - 1 end
  if z2 > MG.h - 1 then z2 = MG.h - 1 end
  if x2 < x1 or z2 < z1 then return false end
  local st = call("PlaceZone", code, x1, z1, x2, z2)
  if st == 0 then MG.stat.zone_ok = MG.stat.zone_ok + 1 else MG.stat.zone_no = MG.stat.zone_no + 1 end
  frames(1)
  return st == 0
end

--- PlaceLot of a catalog lot (PLAY.LOTS role or exemplar name fragment), top-left cell (x, z).
function MG.lot(role, x, z, facing)
  guard()
  facing = facing or 0
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not lot then
    note("no catalog lot for " .. tostring(role))
    MG.stat.lot_no = MG.stat.lot_no + 1
    return false
  end
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  if x < 0 or z < 0 or x + w > MG.w or z + d > MG.h then
    MG.stat.lot_no = MG.stat.lot_no + 1
    return false
  end
  local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  if st == 0 then MG.stat.lot_ok = MG.stat.lot_ok + 1 else MG.stat.lot_no = MG.stat.lot_no + 1 end
  frames(1)
  return st == 0
end

--- Lots one after another from (x, z), wrapping to a new row at the tile edge; returns the count placed.
function MG.row(roles, x, z, x0)
  x0 = x0 or x
  local rowd = 0
  local placed = 0
  local i = 1
  while roles[i] do
    local lot = lot_named(PLAY.LOTS[roles[i]] or roles[i])
    if lot then
      if x + lot.w >= MG.w - 1 then
        x = x0
        z = z + rowd + 1
        rowd = 0
      end
      if MG.lot(roles[i], x, z, 0) then placed = placed + 1 end
      x = x + lot.w + 1
      if lot.d > rowd then rowd = lot.d end
    else
      note("no catalog lot for " .. tostring(roles[i]))
    end
    i = i + 1
  end
  return placed
end

--- A fresh founded small Timbuktu tile with the budget guard on.
function MG.city(region)
  if not play_new_city(region or argval("region", "Timbuktu"), argval("size", "small")) then return false end
  PLAY.debt = false
  PLAY.reserve = 150000
  MG.w, MG.h = city_size()
  MG.pops = {}
  MG.last_day = sim_day()
  return true
end

--- Roads, power (plants + feeder + columns), water (pipes, pumps, towers) and zoned blocks.
--- o.zone(i, j, block) -> zone code or nil. Fills MG.blocks.
function MG.grid(o)
  o = MG.merge({ x1 = 6, z1 = 10, x2 = 54, z2 = 46, pitch = 6, road = "Road", plants = { "coal", "coal" },
    pumps = 4, towers = 4 }, o)
  local P = o.pitch
  local x1, z1, x2, z2 = o.x1, o.z1, o.x2, o.z2
  local fz = z1 - 2
  MG.net("PowerLine", x1 - 1, fz, x2, fz)
  local px = x1
  local i = 1
  while o.plants[i] do
    local lot = lot_named(PLAY.LOTS[o.plants[i]] or o.plants[i])
    if lot then
      local pz = fz - lot.d
      if pz < 0 then pz = 0 end
      MG.lot(o.plants[i], px, pz, 0)
      px = px + lot.w + 1
    end
    i = i + 1
  end
  local x = x1
  while x <= x2 do
    MG.net(o.road, x, z1, x, z2)
    x = x + P
  end
  local z = z1
  while z <= z2 do
    MG.net(o.road, x1, z, x2, z)
    z = z + P
  end
  x = x1 + 1
  while x <= x2 do
    MG.net("PowerLine", x, fz, x, z2)
    x = x + P
  end
  -- Water: a main pipe at x1 - 1, pipes under every road, pumps and towers beside the main.
  MG.net("Pipe", x1 - 1, z1, x1 - 1, z2)
  x = x1
  while x <= x2 do
    MG.net("Pipe", x, z1, x, z2)
    x = x + P
  end
  z = z1
  while z <= z2 do
    MG.net("Pipe", x1 - 1, z, x2, z)
    z = z + P
  end
  local step = math.floor((z2 - z1) / math.max(o.pumps, 1))
  if step < 3 then step = 3 end
  local k = 0
  while k < o.pumps do
    MG.lot("pump", x1 - 2, z1 + 1 + k * step, 0)
    k = k + 1
  end
  k = 0
  while k < o.towers do
    MG.lot("tower", x1 - 2, z1 + 3 + k * step, 0)
    k = k + 1
  end
  if o.treatment then
    MG.net("Pipe", x2, z1 + 2, x2 + 3, z1 + 2)
    MG.lot("treatment", x2 + 3, z1, 0)
  end
  -- Zoned blocks between the roads (x + 2 .. x + P - 1 by z + 1 .. z + P - 1).
  MG.blocks = {}
  local bi = 0
  x = x1
  while x + P <= x2 do
    local bj = 0
    z = z1
    while z + P <= z2 do
      local b = { i = bi, j = bj, x = x + 2, z = z + 1, w = P - 2, d = P - 1 }
      table.insert(MG.blocks, b)
      local code = nil
      if o.zone then code = o.zone(bi, bj, b) end
      if code then MG.zone(code, b.x, b.z, b.x + b.w - 1, b.z + b.d - 1) end
      z = z + P
      bj = bj + 1
    end
    x = x + P
    bi = bi + 1
  end
  MG.ncols = bi
  MG.nrows = math.floor((z2 - z1) / P)
  value("grid.blocks", table.getn(MG.blocks))
  return table.getn(MG.blocks)
end

MG.CIVIC = { "school", "school", "clinic", "hospital", "fire", "fire", "police", "police", "library", "park",
  "park", "plaza", "recycling" }

--- One row of lots below the grid with its own road.
function MG.civic(roles, o)
  o = o or {}
  local z = (o.z or 48)
  MG.net("Road", 4, z, MG.w - 4, z)
  return MG.row(roles or MG.CIVIC, o.x or 5, z + 1, o.x or 5)
end

--- Mixed R/C/I zoning by block column: R west, C middle, I east.
function MG.mixed_zone(i, j)
  if i < 4 then
    if math.mod(j, 2) == 0 then return 2 end
    return 3
  elseif i < 6 then
    if math.mod(j, 2) == 0 then return 5 end
    return 6
  end
  if math.mod(j, 2) == 0 then return 8 end
  return 9
end

function MG.record(s)
  local d = sim_day()
  if d ~= nil then
    if MG.last_day ~= nil then expect(d >= MG.last_day, "the date went backwards " .. MG.last_day .. " -> " .. d) end
    MG.last_day = d
  end
  if s then
    local pop, funds = snapnum(s, "pop"), snapnum(s, "funds")
    expect(not MG.bad(s.pop) and not MG.bad(s.funds) and not MG.bad(s.power_prod) and not MG.bad(s.landvalue),
      "NaN in the snapshot")
    MG.pop, MG.funds = pop, funds
    table.insert(MG.pops, pop)
    MG.snap = s
    guard()
  end
end

--- `n` game months at the fastest speed with a snapshot after each; false when the date stopped.
function MG.months(n, tag)
  tag = tag or "m"
  local k = 1
  while k <= n do
    local moved = advance_month()
    expect(moved, "the date did not move in month " .. k .. " of " .. tag)
    if not moved then return false end
    if not in_city() then
      fail_at(1, "left the city during " .. tag)
      return false
    end
    MG.nm = (MG.nm or 0) + 1
    MG.record(snapshot(string.format("%s%02d", tag, k)))
    k = k + 1
  end
  return true
end

function MG.report()
  value("stat.net", MG.stat.net_ok .. "/" .. MG.stat.net_no)
  value("stat.zone", MG.stat.zone_ok .. "/" .. MG.stat.zone_no)
  value("stat.lot", MG.stat.lot_ok .. "/" .. MG.stat.lot_no)
  value("pop.final", tostring(MG.pop))
  value("funds.final", tostring(MG.funds))
end

-- A city just opened runs from its first frame and SimSpeedPause is a toggle: one call pauses it, and it stays
-- paused (a second call would resume it and move the date before the checks).
function MG.after_open()
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(SC4L.settle_frames)
  local n = 0
  while n < 4 and port_has("ui_find") and sc4test.ui_find("0x6a4d0a59") do
    if not sc4test.click("0x6a4d0a71") then sc4test.click("0x6a4d0a6b") end
    frames(10)
    n = n + 1
  end
  call("SetPopupModalDialogsEnabled", false)
  frames(5)
end

--- SaveCity, quit to the region, open the city again by name, paused. true when it is back. Called while paused
--- (MG.months ends paused): no SimSpeedPause here, as the toggle would resume the city before the save.
function MG.save_reload()
  frames(5)
  local st = call("SaveCity")
  frames(60)
  if not expect_eq(st, 0, "SaveCity status") then return false end
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city("Playville", "any")
  SC4L.settle_frames = settle
  if not expect(got ~= nil, "the saved city did not open again") then return false end
  MG.after_open()
  MG.w, MG.h = city_size()
  MG.last_day = sim_day()
  return true
end
local function read_file(path)
  local f = io.open(path, "rb")
  if not f then return nil end
  local data = f:read("*a")
  f:close()
  return data
end

local function write_file(path, data)
  local f = io.open(path, "wb")
  if not f then return false end
  f:write(data)
  f:close()
  return true
end

--- The folder that holds the region folders, with a trailing separator: below SC4E2E_DOCS when it is set,
--- else (port only) taken from the save file path of the shipped city London/Kensington in the worker's own
--- user folder. nil and the reason when neither is available.
function MG.regions_dir()
  local docs = nil
  if os.getenv then docs = os.getenv("SC4E2E_DOCS") end
  if docs then return docs .. "/SimCity 4/Regions/" end
  if not sc4test then return nil, "SC4E2E_DOCS is not set" end
  if not open_region("London") then return nil, "no London" end
  if not enter_city("Kensington", "any") then return nil, "cannot enter London/Kensington" end
  local path, why = sc4test.city_file()
  if not leave_city() then return nil, "cannot leave London/Kensington" end
  if not path then return nil, "no save path: " .. tostring(why) end
  local root, n = string.gsub(path, "[^/\\]+[/\\][^/\\]+$", "")
  if n == 0 then return nil, "unexpected save path " .. path end
  return root
end

--- Opens the shipped 10-year big city fixture (the fixtures/big_city.lua continue recipe). Returns true, or
--- false and the reason when the scenario cannot stage it (no regions folder, no fixture file).
function MG.load_big()
  local name = "E2E Big City"
  local fx = SC4L.dir .. "/../fixtures/E2E-Big-City-10y.sc4"
  local data = read_file(fx)
  if not data then return false, "no fixture " .. fx end
  local root, why = MG.regions_dir()
  if not root then return false, why end
  local rdir = root .. "Timbuktu/"
  if not open_region("Timbuktu") then return false, "no region" end
  -- The empty tiles the fixture replaces are kept, so that MG.unstage can put the region back.
  MG.removed = {}
  local n = 0
  while n <= 120 do
    local f2 = rdir .. "City - New City"
    if n > 0 then f2 = f2 .. " (" .. n .. ")" end
    f2 = f2 .. ".sc4"
    local old = read_file(f2)
    if old and os.remove then
      MG.removed[f2] = old
      os.remove(f2)
    end
    n = n + 1
  end
  MG.staged = rdir .. "City - " .. name .. ".sc4"
  if not write_file(MG.staged, data) then return false, "cannot write the city file" end
  if not open_region("London") then return false, "no London" end
  if not open_region("Timbuktu") then return false, "no Timbuktu" end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  if not got then
    local st = call("LoadCity", "", "medium", "any")
    if st == 0 and wait_until(in_city, SC4L.load_timeout) then got = true end
  end
  SC4L.settle_frames = settle
  if not got then return false, "the fixture city did not open" end
  MG.after_open()
  MG.w, MG.h = city_size()
  MG.last_day = sim_day()
  MG.pops = {}
  PLAY.debt = false
  PLAY.reserve = 150000
  return true
end

--- Close out: invariants, the numbers, back to the region.
function MG.close()
  check_invariants()
  MG.report()
  if in_city() and not argval("stay") then leave_city() end
end

--- Removes the staged fixture and restores the empty tiles, so later scenarios of the same worker find
--- Timbuktu as shipped. Does nothing while the city is still open (argument stay).
function MG.unstage()
  if not MG.staged or in_city() then return end
  open_region("London")
  if os.remove then os.remove(MG.staged) end
  for path, data in pairs(MG.removed) do
    expect(write_file(path, data), "cannot restore " .. path)
  end
  MG.staged = nil
  open_region("Timbuktu")
end

--- The automation switches main() sets, then the case; the file calls finish() itself.
function MG.run(name, fn)
  wait_until(function() return sc4app ~= nil end, 60)
  if argval("popups") ~= "on" and has_cmd("SetPopupModalDialogsEnabled") then
    sc4app.SetPopupModalDialogsEnabled(false)
  end
  case("regress." .. name, fn)
end
