-- scenarios/fixtures/big_city.lua: builds and saves the BIG TEST CITY ("E2E Big City") that the e2e tests load
-- as a fixture. It is a GENERATOR, not a test: run it ON THE ORIGINAL (tools/sc4 original / crates/oracle/e2e/
-- run.py --script, see scenarios/fixtures/README.md); scenarios/port_skips.txt keeps the port's suite from running it.
--
-- Everything is deterministic (no RNG here, no real input; the dylib reseeds the game's RNGs) and uses only what both
-- binaries have: the sc4app commands (PlaceNetwork, PlaceZone, PlaceLot, SetCityName, SaveCity, ...) and the sc4test
-- entries of the dylib (deposit, bond, set_tax, set_ordinance, dump, click/map_drag for the God-mode terrain brushes).
--
-- The map (cells; the tile is a 128x128 medium or a 256x256 large one, the plan needs 128x128 and uses the same cells
-- on both). A grid of 13 x 13 lines at 8 + 8k (x and z, 8..104) cuts 12 x 12 blocks of 7 x 7 cells, block (i, j) at
-- x 9+8i .. 15+8i, z 9+8j .. 15+8j. A power line runs down the middle cell of every block column (x = 12 + 8i), so
-- zones are painted in two halves per block row (left x+0..2, right x+4..6) and civic lots are at most 3 cells wide.
--
--   west margin   x 0..7     rail x = 4 (z 0..104), pumps and towers at x = 7 beside the pipe on x = 8
--   city grid     x 8..104   roads, avenues x = 56 / z = 56, streets, a one-way pair (block 1,4), subway under the avenues
--   utilities     x 106..124 plants N of the service road z = 24, waste/recycling/treatment S of z = 40, campus N of z = 40,
--                            landfill zone S of the avenue z = 56, a hill (terrain:on) at z 86..100; reached by roads z = 24, 40, 56
--   highway       x = 125    z 0..104, to the north edge; the avenue z = 56 ends beside it (the on-ramp spot)
--   south edge    z 106..127 NOT flattened: the lake (x 14..50) and the canal (z 112..114, x 50..127) are dug there, the
--                            road x = 80 goes on south across the canal (a bridge) to the south edge
--   neighbours    roads reach the edge at x = 0 (z 56), z = 0 (x = 56), z = 127 (x = 80); rail and highway reach z = 0
--
-- Arguments (besides the prelude's): region:<name> (Timbuktu), size:large|medium (large, falls back to medium),
-- name:<city name> ("E2E Big City"), terrain:on (God-mode terrain; off by default: it breaks the road grid, see README), flatten:<brush> (quick_level; TERR.ITEM
-- names: plains, plateau, quick_level, soften, erosion), years:<n> (10; 0 = build and save only), minpop:<n> (0: up
-- to 2 more years are played while the population is below it), check:<months> (12), export:<path> (copy of the saved
-- .sc4), verify:on (reload the saved city at the end and compare counts), continue:<file.sc4> (play on a city
-- an earlier process saved, no build), reload:<months> (0 = never; else save, leave and reopen the city every so many months), level:on (retry a refused road piece after
-- levelling it with the mayor's level brush; off by default, it ran the host out of memory), minsize:<cells> (128; only lowered for the mock host), month_frames:<n> (frame cap per game month, 30000).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")
use("terrain")
use("play")

-- One table for the helpers: Lua 5.0 closures hold at most 32 upvalues.
B = {
  name = argval("name", "E2E Big City"),
  region = argval("region", "Timbuktu"),
  n_net = 0, n_net_fail = 0, n_level = 0, levelling = false, n_lot = 0, n_lot_fail = 0, n_zone = 0, n_zone_fail = 0, n_drag = 0, n_drag_fail = 0,
  w = 0, h = 0, abort = false, cont = argval("continue"),
}

local KIND = { Road = 0, Rail = 1, Highway = 2, Street = 3, Pipe = 4, PowerLine = 5, Avenue = 6, Subway = 7,
  LightRail = 8, Monorail = 9, OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }
local NETNAME = { [0] = "road", "rail", "highway", "street", "pipe", "powerline", "avenue", "subway", "lightrail",
  "monorail", "oneway", "dirt", "groundhighway" }

--- Grid line k (0..12) as a cell coordinate.
function B.L(k) return 8 + 8 * k end

-- ----------------------------------------------------------------------------------------------
-- Money. The new city starts with the difficulty's funds; this keeps >= `min` the whole run so no placement or monthly
-- bill is ever refused or runs the city into debt (the original ends a city in debt).

function B.keep_funds(min)
  local f = port("funds")
  if f == nil then return end
  if f < (min or 30000000) then
    port("deposit", 100000000 - f)
    B.deposits = (B.deposits or 0) + 1
  end
end

-- ----------------------------------------------------------------------------------------------
-- Placement helpers. A refused placement (status 2) is an answer of the game: it is counted and written as a
-- `value netfail.*` / `lotfail.*` / `zonefail.*` line, the build goes on.

function B.net(kind, x1, z1, x2, z2, tag, piece)
  B.keep_funds()
  local st = call("PlaceNetwork", KIND[kind], x1, z1, x2, z2, false)
  B.n_net = B.n_net + 1
  if st == 0 then return 0 end
  -- Refused (a slope, water or a bad cell somewhere on the line: the game takes the whole line or nothing). Try again
  -- in pieces of `piece` cells chained end to end (straight lines only); a refused piece is levelled with the mayor's
  -- level tool along it and tried once more. The pieces that still fail are `netfail` lines.
  local dx, dz = 0, 0
  if x2 > x1 then dx = 1 elseif x2 < x1 then dx = -1 end
  if z2 > z1 then dz = 1 elseif z2 < z1 then dz = -1 end
  local len = math.max(math.abs(x2 - x1), math.abs(z2 - z1))
  piece = piece or 8
  local bad, at = 0, 0
  while at < len do
    local to = math.min(at + piece, len)
    local ax, az, bx, bz = x1 + dx * at, z1 + dz * at, x1 + dx * to, z1 + dz * to
    B.keep_funds()
    local s2 = call("PlaceNetwork", KIND[kind], ax, az, bx, bz, false)
    if s2 ~= 0 and B.levelling then
      B.level(ax, az, bx, bz)
      s2 = call("PlaceNetwork", KIND[kind], ax, az, bx, bz, false)
      B.n_level = B.n_level + 1
    end
    if s2 ~= 0 then
      bad = bad + 1
      value("netfail." .. (tag or kind) .. "." .. ax .. "," .. az .. "-" .. bx .. "," .. bz, tostring(s2))
    end
    at = to
  end
  B.n_net_fail = B.n_net_fail + bad
  return bad
end

--- The first of several placements that is accepted (alternative cells or directions); false when none is.
function B.net_any(kind, tries, tag)
  local i = 1
  while tries[i] do
    local t = tries[i]
    B.keep_funds()
    if call("PlaceNetwork", KIND[kind], t[1], t[2], t[3], t[4], false) == 0 then
      B.n_net = B.n_net + 1
      return true
    end
    i = i + 1
  end
  B.n_net_fail = B.n_net_fail + 1
  value("netfail." .. tag, "no alternative accepted")
  return false
end

--- The mayor's level brush dragged along a straight piece of a founded city (it costs money; funds are kept up).
function B.level(x1, z1, x2, z2)
  if not (port_has("map_drag") and port_has("click")) then return false end
  B.keep_funds()
  local ok = ui_tool_button("level", UIR.TERRAIN_TOOL)
  if not ok then return false end
  B.drag(x1, z1, x2, z2)
  TERR.drop()
  return true
end

--- PlaceLot of a catalog lot (PLAY.LOTS role or exemplar-name fragment) with its top-left cell at (x1, z1) (the
--- anchor rule of play.lua step_lot). With `flex` it also tries the other facings and one-cell shifts (stations
--- and bus stops depend on the rail or road under them). true when a try answered status 0.
function B.plop(role, x1, z1, tag, facing, flex)
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not lot then
    B.n_lot_fail = B.n_lot_fail + 1
    value("lotfail." .. tag, "no catalog lot " .. role)
    return false
  end
  local facings = { facing or 0 }
  local shifts = { { 0, 0 } }
  if flex then
    facings = { facing or 0, 1, 2, 3, 0 }
    shifts = { { 0, 0 }, { 1, 0 }, { -1, 0 }, { 0, 1 }, { 0, -1 }, { 1, 1 }, { -1, -1 } }
  end
  local fi = 1
  while facings[fi] do
    local f = facings[fi]
    local w, d = lot.w, lot.d
    if f == 1 or f == 3 then w, d = d, w end
    if w < 1 then w = 1 end
    if d < 1 then d = 1 end
    local si = 1
    while shifts[si] do
      local x, z = x1 + shifts[si][1], z1 + shifts[si][2]
      B.keep_funds()
      local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), f, false, false)
      if st == 0 then
        frames(1)
        B.n_lot = B.n_lot + 1
        value("lot." .. tag, lot.name .. " " .. x .. "," .. z .. " f" .. f .. " buildings=" .. tostring(count("Building", x, z, x + w - 1, z + d - 1)))
        return true
      end
      si = si + 1
    end
    fi = fi + 1
  end
  B.n_lot_fail = B.n_lot_fail + 1
  value("lotfail." .. tag, lot.name .. " " .. x1 .. "," .. z1)
  return false
end

function B.zone(code, x1, z1, x2, z2, tag)
  B.keep_funds()
  local st = call("PlaceZone", code, x1, z1, x2, z2)
  B.n_zone = B.n_zone + 1
  if st ~= 0 then
    B.n_zone_fail = B.n_zone_fail + 1
    value("zonefail." .. tag .. "." .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2, tostring(st))
  end
  return st
end

--- Ordinance id by exemplar-name fragment (catalog.lua SC4ORDINANCES).
function B.ordinance_id(frag)
  local i = 1
  while SC4ORDINANCES[i] do
    if string.find(string.lower(SC4ORDINANCES[i][1]), string.lower(frag), 1, true) then
      return tonumber(SC4ORDINANCES[i][2], 16)
    end
    i = i + 1
  end
  return nil
end

-- ----------------------------------------------------------------------------------------------
-- The zoning map: one letter per block, rows j = 0..11 (north to south), columns i = 0..11 (west to east).
--   a industry (8, the "dirty/manufacturing" zone)  h high-tech industry (9)  f farms (agriculture, 7)
--   r/m/H residential low/medium/high (1/2/3)       c/d/D commercial low/medium/high (4/5/6)
--   .  a block kept for civic lots or the one-way demo (B.CIVIC)
B.MAP = {
  "aaahhhrrmmHH",
  "aaahhhrrmmHH",
  "rrrcccrrm.HH",
  "rrrccc.rmmHH",
  "r.mcddddmmHH",
  "mmmdDDDDdcc.",
  "mmmdDDDDdccc",
  "mrrdDDDdcccr",
  "rrrdd.dc.crr",
  "ffffrrrrrrrr",
  "ffffrrrrrrrr",
  "ffffrrrrrrrr",
}
B.CODE = { a = 8, h = 9, f = 7, r = 1, m = 2, H = 3, c = 4, d = 5, D = 6 }

--- Zones one block in two halves (the power line runs down its middle column); the block row z = 19 also holds the
--- feeder power line, so row j = 1 is painted in two z ranges as well.
function B.zone_block(code, i, j)
  local bx, bz = 9 + 8 * i, 9 + 8 * j
  local xs = { { bx, bx + 2 }, { bx + 4, bx + 6 } }
  local zs = { { bz, bz + 6 } }
  if j == 1 then zs = { { bz, bz + 1 }, { bz + 3, bz + 6 } } end
  local a = 1
  while xs[a] do
    local b = 1
    while zs[b] do
      B.zone(code, xs[a][1], zs[b][1], xs[a][2], zs[b][2], "block")
      b = b + 1
    end
    a = a + 1
  end
end

-- ----------------------------------------------------------------------------------------------
-- Terrain (God mode of the unfounded tile: free, and the player's own tools). Best effort: every brush is picked
-- through the menu ids of UIR/TERR and dragged with sc4test.map_drag; a step that cannot run is a `value` line.

function B.drag(x1, z1, x2, z2)
  B.n_drag = B.n_drag + 1
  -- The view is centred on the segment (SetViewTarget, what the minimap click does); segments are short enough to be on
  -- screen after the zoom-out below. The original has no sc4test.map_point, so nothing pre-checks the cells.
  call("SetViewTarget", "cell", math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2))
  frames(3)
  local ok = sc4test.map_drag(x1, z1, x2, z2, "left", 8)
  ui_settle(3)
  if not ok then B.n_drag_fail = B.n_drag_fail + 1 end
  return ok
end

--- A brush dragged along a path of straight legs ({x, z} corners), each leg cut into drags of at most `seg` cells. The
--- picked brush is used for the whole path (one pick: a second pick of the same menu can fail).
function B.chain(brush, pts, seg)
  if not TERR.ITEM[brush] or not TERR.pick(brush) then
    value("terrain.nopick." .. brush, 1)
    return false
  end
  local i = 1
  while pts[i + 1] do
    local cx, cz = pts[i][1], pts[i][2]
    local tx, tz = pts[i + 1][1], pts[i + 1][2]
    while cx ~= tx or cz ~= tz do
      local nx, nz = cx, cz
      if tx > cx then nx = math.min(cx + seg, tx) elseif tx < cx then nx = math.max(cx - seg, tx) end
      if tz > cz then nz = math.min(cz + seg, tz) elseif tz < cz then nz = math.max(cz - seg, tz) end
      B.drag(cx, cz, nx, nz)
      cx, cz = nx, nz
    end
    i = i + 1
  end
  TERR.drop()
  return true
end

--- Separate drags with one picked brush (brushes that stamp by themselves, like valley and hill).
function B.multi(brush, legs)
  if not TERR.ITEM[brush] or not TERR.pick(brush) then
    value("terrain.nopick." .. brush, 1)
    return false
  end
  local i = 1
  while legs[i] do
    B.drag(legs[i][1], legs[i][2], legs[i][3], legs[i][4])
    i = i + 1
  end
  TERR.drop()
  return true
end

--- The path that levels the box x1..x2, z1..z2 at ONE height. The level brush takes the height under the cursor when
--- the button goes down, so every drag must start on ground already levelled by the one before it: the path starts at
--- the middle of the box and every leg begins where the last one ended (a snake with a connecting leg at each end).
--- Separate drags would each level to the local height and leave cliffs the road tools refuse.
function B.level_path(x1, z1, x2, z2, dz)
  local mx, mz = math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2)
  local pts = { { mx, mz }, { x1, mz }, { x1, z1 }, { x2, z1 } }
  local z, atx = z1, x2
  while z + dz <= z2 do
    z = z + dz
    table.insert(pts, { atx, z })
    if atx == x2 then atx = x1 else atx = x2 end
    table.insert(pts, { atx, z })
  end
  if z < z2 then
    table.insert(pts, { atx, z2 })
    if atx == x2 then atx = x1 else atx = x2 end
    table.insert(pts, { atx, z2 })
  end
  return pts
end

--- Pause at once, then a few frames with popups ON, then off: the power simulator waits for the edges-reconciled message
--- (0x6ac284f3) that ReconcileEdgesWithNeighboringCities (0x10073f916) posts shortly after a city opens, and the game
--- posts it only with popup dialogs enabled (play.lua play_new_city, diff/power_line_lot.lua). A city that runs its
--- first frames with popups off never gets power, water or demand (the first full run: 0 for 4.5 years).
function B.after_open()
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
  call("SimSpeedPause")
  frames(5)
end

-- ----------------------------------------------------------------------------------------------
-- Waiting for the simulation. `years` of game time at the fastest speed, a check every `check` months (power, water,
-- funds, one snapshot), no real input. The original's virtual clock moves one sim step per frame.

function B.summary(tag)
  -- One dump parsed in place: no `value` line per field (the result file and the host's memory stay small).
  local s = nil
  local ok, path = port("dump")
  if ok and type(path) == "string" then s = parse_dump_file(path) end
  local y, m, d = sim_date()
  local line = "SUMMARY " .. tag .. " date=" .. tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d)
    .. " pop=" .. tostring(s and s.pop) .. " funds=" .. tostring(s and s.funds)
    .. " lotsR=" .. lots_of(s, "R") .. " lotsC=" .. lots_of(s, "C") .. " lotsI=" .. lots_of(s, "I")
    .. " power=" .. tostring(s and s.power_prod) .. "/" .. tostring(s and s.power_cons) .. " unpowered=" .. tostring(s and s.unpowered)
    .. " water=" .. tostring(s and s.water_cap) .. "/" .. tostring(s and s.water_used) .. " unwatered=" .. tostring(s and s.unwatered)
    .. " buildings=" .. tostring(count("Building")) .. " networkcells=" .. tostring(count("Network"))
    .. " power_occupants=" .. tostring(count({ "PowerPole", "PowerLine" }))
  local t = 0
  while t <= 12 do
    if s and s["net" .. t] then line = line .. " " .. NETNAME[t] .. "=" .. s["net" .. t] end
    t = t + 1
  end
  note(line)
  if print then print(line) end
  return s
end

--- Saves the city, leaves it and opens it again by name: the game frees the old city and its history queues (the first full
--- run was killed by the 4 GB memory guard after 4.5 years); the sim goes on from the saved state.
function B.reload()
  call("SimSpeedPause")
  frames(5)
  local st = call("SaveCity")
  frames(60)
  if st ~= 0 then
    fail_at(2, "SaveCity before the reload: status " .. tostring(st))
    return false
  end
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(B.name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  B.after_open()
  B.reloads = (B.reloads or 0) + 1
  return true
end

function B.run(years)
  local y0, m0 = sim_date()
  if y0 == nil then
    fail_at(2, "no simulation date: cannot run years")
    return false
  end
  local start = y0 * 12 + m0
  local target = start + years * 12
  local every = argnum("check", 12)
  local reload_every = argnum("reload", 0)
  local next_check = start + every
  local next_reload = start + reload_every
  local cap = argnum("month_frames", 30000) * (years + 3) * 12
  local n, extra = 0, 0
  call("SimSpeedFast")
  while n < cap do
    -- One poll per 10 frames (about 2 game days): every command call allocates in the host.
    frames(10)
    n = n + 10
    if not in_city() then
      fail_at(1, "the city was closed while running (debt?)")
      return false
    end
    local y, m = sim_date()
    if y ~= nil then
      local mo = y * 12 + m
      if mo >= target then
        call("SimSpeedPause")
        local s = B.summary("end_probe")
        if snapnum(s, "pop") >= argnum("minpop", 0) or extra >= 2 then break end
        extra = extra + 1
        target = target + 12
        note("population " .. tostring(s and s.pop) .. " below minpop: one more year")
        call("SimSpeedFast")
      elseif mo >= next_check or (reload_every > 0 and mo >= next_reload) then
        call("SimSpeedPause")
        if mo >= next_check then
          next_check = mo + every
          local tag = string.format("y%02dm%02d", math.floor((mo - start) / 12), math.mod(mo - start, 12))
          local s = B.summary(tag)
          B.keep_funds()
          if mo - start >= 3 then
            -- What a player expects after a season: plants producing, pipes watering, zones powered.
            expect(snapnum(s, "power_prod") > 0, tag .. ": no power production")
            expect(snapnum(s, "water_cap") > 0, tag .. ": no water capacity")
            expect(snapnum(s, "lots_powered") > 0, tag .. ": no powered lot")
          end
        end
        if reload_every > 0 and mo >= next_reload then
          next_reload = mo + reload_every
          if not B.reload() then return false end
        end
        call("SimSpeedFast")
      end
    end
  end
  call("SimSpeedPause")
  frames(5)
  if n >= cap then fail_at(1, "frame cap reached before the target date") end
  return true
end

-- ----------------------------------------------------------------------------------------------
-- The cases, in build order. They share the one open city (no leave_city between them).

main(function()
  local w0 = os.time()

  -- 00 continue:<file.sc4>: instead of building, open a city an earlier process saved and play it on (see the README's
  -- chain recipe: each process plays a year or so, so the host's memory starts fresh every time).
  case("fixture.big_city.00_continue", function()
    if not B.cont then return skip("no continue: argument") end
    local f = io.open(B.cont, "rb")
    if not f then
      fail_at(1, "cannot read continue:" .. tostring(B.cont))
      B.abort = true
      return
    end
    local data = f:read("*a")
    f:close()
    local docs = os.getenv and os.getenv("SC4E2E_DOCS") or nil
    if not docs then
      fail_at(1, "SC4E2E_DOCS is not set: cannot put the city into the region folder")
      B.abort = true
      return
    end
    local dir = docs .. "/SimCity 4/Regions/" .. B.region .. "/"
    -- The saved city has the position of the unfounded tile the build run took ("City - New City (N).sc4" of the fresh
    -- region copy, which the game removed on its first save). With that tile's file still there the region lists the
    -- tile, not ours (LoadCity by name: status 2). The run's Documents is a throwaway copy, so every unfounded tile
    -- file goes (names "New City" and "New City (N)"); the tutorial and shipped cities stay.
    local removed = 0
    local n = 0
    while n <= 120 do
      local f2 = dir .. "City - New City"
      if n > 0 then f2 = f2 .. " (" .. n .. ")" end
      if os.remove and os.remove(f2 .. ".sc4") then removed = removed + 1 end
      n = n + 1
    end
    value("continue.removed_tiles", removed)
    local dst = dir .. "City - " .. B.name .. ".sc4"
    local o = io.open(dst, "wb")
    if not o then
      fail_at(1, "cannot write " .. dst)
      B.abort = true
      return
    end
    o:write(data)
    o:close()
    value("continue.copied", string.len(data) .. " bytes -> " .. dst)
    -- The region screen lists the folder when it is built: another region and back rebuilds it.
    if not open_region("London") then B.abort = true return end
    if not open_region(B.region) then B.abort = true return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city(B.name, "any")
    if not got then
      -- Opened by position instead, as 01 does: the first medium city of the region that is not a tutorial.
      local st = call("LoadCity", "", "medium", "any")
      value("continue.by_position", tostring(st))
      if st == 0 and wait_until(in_city, SC4L.load_timeout) then got = true end
    end
    SC4L.settle_frames = settle
    if not got then
      B.abort = true
      return
    end
    local _, cname = call("GetCityName")
    value("continue.city_name", tostring(cname))
    if cname ~= B.name then
      fail_at(1, "opened '" .. tostring(cname) .. "' instead of '" .. B.name .. "'")
      B.abort = true
      return
    end
    B.after_open()
    B.w, B.h = city_size()
    value("city.size", B.w .. "x" .. B.h)
    B.summary("continued")
  end)

  -- 01 The tile and the terrain: the largest tile available, flattened where the city goes.
  case("fixture.big_city.01_tile_terrain", function()
    if B.cont then return skip("continue mode") end
    if not open_region(B.region) then B.abort = true return end
    local want = argval("size", "large")
    local sizes = { want }
    if want == "large" then table.insert(sizes, "medium") end
    local got = nil
    local i = 1
    while sizes[i] and not got do
      if wait_cmd("LoadCity", SC4L.load_timeout) then
        local st = call("LoadCity", "", sizes[i], "empty")
        value("tile." .. sizes[i], tostring(st))
        if st == 0 and wait_until(in_city, SC4L.load_timeout) then got = sizes[i] end
      end
      i = i + 1
    end
    if not got then
      fail_at(1, "no empty " .. want .. " tile in region " .. B.region)
      B.abort = true
      return
    end
    -- Paused at once, popups on for a few frames (B.after_open): the first run let 28 game days pass before this and
    -- the power, water and demand simulators never started.
    B.after_open()
    B.w, B.h = city_size()
    value("city.tile", got)
    value("city.size", B.w .. "x" .. B.h)
    if B.w < argnum("minsize", 128) or B.h < argnum("minsize", 128) then
      fail_at(1, "the plan needs 128x128 cells, the tile is " .. B.w .. "x" .. B.h)
      B.abort = true
      return
    end

    if argval("terrain", "off") == "on" and port_has("click") and port_has("map_drag") then
      call("ZoomOut")
      call("ZoomOut")
      frames(5)
      ui_do("click:0x49e95d2b") -- the God tab's terraform button (an unfounded tile shows the God tab)
      frames(5)
      local flat = argval("flatten", "quick_level")
      -- Level the build area x 0..127, z 4..104 (z 105..127, the river edge, is left as it is) at one height, in one
      -- chained path (see B.level_path), rows 6 cells apart (the brush is wider than that).
      if flat ~= "none" then B.chain(flat, B.level_path(0, 4, 127, 104, 6), 12) end
      -- A hill in the utilities strip, clear of the grid (x 110..124, z 86..100; the road x = 104 is 6 cells away).
      B.multi("hill", { { 110, 90, 122, 90 }, { 122, 90, 122, 96 }, { 122, 96, 110, 96 }, { 116, 86, 116, 100 } })
      -- The lake (x 14..50) and the canal (z 119, x 50..127) are dug south of the grid, z 114..124, with one pick of
      -- the valley brush; the grid ends at z = 104, so the brush's slopes do not reach it.
      B.multi("valley", { { 14, 116, 50, 116 }, { 14, 120, 50, 120 }, { 14, 124, 50, 124 }, { 50, 119, 62, 119 },
        { 62, 119, 74, 119 }, { 74, 119, 86, 119 }, { 86, 119, 98, 119 }, { 98, 119, 110, 119 }, { 110, 119, 122, 119 },
        { 122, 119, 127, 119 } })
      value("terrain.drags", B.n_drag .. " failed " .. B.n_drag_fail)
      TERR.snap("terrain")
    else
      note("terrain skipped (terrain:on not given, or no sc4test click/map_drag)")
    end

    -- Found the city (the edge reconciliation message needs popups on for a few frames).
    if port_has("ui_find") and port_has("click") then
      TERR.found(B.name)
    else
      call("SetCityName", B.name)
      call("SetPopupModalDialogsEnabled", true)
      expect_eq(call("SetCityEstablished", true), 0, "SetCityEstablished")
      frames(SC4L.settle_frames)
      call("SetPopupModalDialogsEnabled", false)
      call("SimSpeedPause")
    end
    local st, cname = call("GetCityName")
    value("city.name", tostring(cname))
    expect_eq(cname, B.name, "city name")
  end)

  -- 02 Funds: cash for the whole build, one loan (a bond), taxes per class.
  case("fixture.big_city.02_funds", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    value("funds.start", port("funds"))
    B.keep_funds(100000000)
    local ok, borrowed = port("bond", 100000)
    if not ok then ok, borrowed = port("bond", 50000) end
    if not ok then ok, borrowed = port("bond", 10000) end
    value("bond", tostring(ok) .. " borrowed=" .. tostring(borrowed))
    -- Tax indices 0..11 (cISC4BudgetSimulator::SetTaxRate): R$ R$$ R$$$, Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT.
    local rates = { [0] = 9, 9, 9.5, 10, 10, 10, 11, 11, 7, 9, 9, 10 }
    local i = 0
    while i <= 11 do
      port("set_tax", i, rates[i])
      value("tax." .. i, port("tax", i))
      i = i + 1
    end
    value("funds.after", port("funds"))
  end)

  -- 03 Transport network: grid, avenues, streets, one-way pair, highway, rail, subway, bridge, edge connections.
  case("fixture.big_city.03_transport", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    -- Rail along the west margin, edge to edge in z (a neighbour rail connection at z = 0).
    B.net("Rail", 4, 0, 4, 104, "rail")
    -- Highway along x = 125 to the north edge (neighbour highway connection). The natural medium Timbuktu tile refuses
    -- the highway south of z = 48 (runs of 2026-11-30), so it ends there; the same holds for the south-east corner of
    -- the grid: x = 96 stops at z = 72, x = 104 at z = 64, the streets east end at x = 88, z = 96 / 104 and z = 72
    -- (the strip road) end at x = 88 / 96.
    -- (the first run refused the whole line: B.net now retries in pieces of 16 and levels a refused piece; if the
    -- raised highway still cannot be had, a ground-level one takes its place).
    B.levelling = argval("level", "off") == "on" and port_has("click")
    if B.net("Highway", 125, 0, 125, 48, "highway", 16) > 2 then B.net("GroundHighway", 125, 0, 125, 48, "ghighway", 16) end
    -- The 13 vertical lines: roads, the avenue at x = 56 (to the north edge z = 0).
    local k = 0
    while k <= 12 do
      local x = B.L(k)
      local zend = 104
      if x == 96 then zend = 72 elseif x == 104 then zend = 64 end
      if k == 6 then B.net("Avenue", x, 0, x, 104, "avenue_v") else B.net("Road", x, 8, x, zend, "road_v") end
      k = k + 1
    end
    -- The 13 horizontal lines. z = 56: the avenue from the west edge to the highway (neighbour connection at x = 0 and
    -- the spot where an on-ramp would meet the highway at x = 125). z = 24 / 40 / 72: roads on into the utilities
    -- strip (x 8..122). z = 80 / 88: streets, in two pieces that stop at the vertical roads beside the avenue.
    k = 0
    while k <= 12 do
      local z = B.L(k)
      if k == 6 then
        B.net("Avenue", 0, z, 124, z, "avenue_h")
      elseif k == 2 or k == 4 then
        B.net("Road", 8, z, 122, z, "road_h_strip")
      elseif k == 8 then
        B.net("Road", 8, z, 96, z, "road_h72")
      elseif k == 9 or k == 10 then
        B.net("Street", 8, z, 48, z, "street_w")
        B.net("Street", 64, z, 88, z, "street_e")
      elseif k >= 11 then
        B.net("Road", 8, z, 88, z, "road_h_south")
      else
        B.net("Road", 8, z, 104, z, "road_h")
      end
      k = k + 1
    end
    -- A one-way pair inside the demo block (1, 4) (x 17..23, z 41..47): east on z = 43, west on z = 45.
    B.net("OneWayRoad", 17, 43, 23, 43, "oneway_east")
    -- (the west-bound one was refused once: other rows and the other direction are tried)
    B.net_any("OneWayRoad", { { 23, 45, 17, 45 }, { 23, 46, 17, 46 }, { 23, 47, 17, 47 }, { 23, 41, 17, 41 }, { 17, 45, 23, 45 }, { 17, 47, 23, 47 } }, "oneway_west")
    -- The road south of the grid across the canal (a bridge when the canal was dug) to the south edge.
    B.net("Road", 80, 104, 80, 127, "bridge_road")
    -- Subway under the avenues: x = 56 (z 24..88) and z = 56 (x 24..88).
    B.net("Subway", 56, 24, 56, 88, "subway_v")
    B.net("Subway", 24, 56, 88, 56, "subway_h")
    value("net.calls", B.n_net .. " refused " .. B.n_net_fail)
    expect((count("Network") or 0) > 1000, "too few network cells after the transport build")
    frames(5)
  end)

  -- 04 Transit buildings: rail stations, bus stops, subway stations (lots over the rail, roads and tunnels).
  case("fixture.big_city.04_transit", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    B.plop("rail_station", 3, 40, "rail_station", 0, true)
    B.plop("freight_station", 3, 70, "freight_station", 0, true)
    local zs = { 30, 42, 70, 82 }
    local i = 1
    while zs[i] do
      B.plop("bus_station", 56, zs[i], "bus_av" .. zs[i], 0, true)
      B.plop("bus_station", zs[i], 56, "bus_ah" .. zs[i], 0, true)
      i = i + 1
    end
    B.plop("subway_station", 57, 24, "subway_n", 0, true)
    B.plop("subway_station", 57, 88, "subway_s", 0, true)
    B.plop("subway_station", 24, 57, "subway_w", 0, true)
    B.plop("subway_station", 88, 57, "subway_e", 0, true)
    B.plop("subway_station", 57, 57, "subway_c", 0, true)
  end)

  -- 05 Utilities: power (coal + natural gas + wind), the feeder to the city and a line down every block column, water
  -- (pipes under every road, pumps and towers, a treatment plant), garbage (waste-to-energy, recycling, landfill).
  case("fixture.big_city.05_utilities", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    -- Plants north of the service road z = 24: coal, natural gas (the cleaner one), two wind turbines.
    B.plop("coal", 108, 20, "coal", 0, true)
    B.plop("gas", 114, 20, "gas", 0, true)
    B.plop("wind", 118, 23, "wind1", 0, true)
    B.plop("wind", 120, 23, "wind2", 0, true)
    -- The feeder z = 19 runs along the plants' north edge and west through the whole city (it crosses every column
    -- line, which joins them); x = 107 is the strip's own line beside the plants and the campus.
    B.net("PowerLine", 107, 19, 121, 19, "feeder_strip")
    B.net("PowerLine", 12, 19, 107, 19, "feeder_city")
    B.net("PowerLine", 107, 19, 107, 70, "strip_line")
    local i = 0
    while i <= 11 do
      local x = 12 + 8 * i
      B.net("PowerLine", x, 9, x, 103, "column")
      i = i + 1
    end
    -- Water: pipes under every road line (z = 24 and 40 on into the strip), pumps and towers beside the pipe on x = 8.
    local k = 0
    while k <= 12 do
      local c = B.L(k)
      B.net("Pipe", c, 8, c, 104, "pipe_v")
      local x2 = 104
      if k == 2 or k == 4 then x2 = 122 elseif k >= 11 then x2 = 88 end
      B.net("Pipe", 8, c, x2, c, "pipe_h")
      k = k + 1
    end
    local zs = { 20, 44, 68, 92 }
    i = 1
    while zs[i] do
      B.plop("pump", 7, zs[i], "pump" .. zs[i], 0, true)
      B.plop("tower", 7, zs[i] + 10, "tower" .. zs[i], 0, true)
      i = i + 1
    end
    B.plop("treatment", 118, 41, "treatment", 0, true)
    -- Garbage: waste-to-energy and recycling south of the service road z = 40, a landfill zone south of the avenue z = 56.
    B.plop("wte", 108, 41, "wte", 0, true)
    B.plop("recycling", 114, 41, "recycling", 0, true)
    -- (south of the avenue z = 56 in the strip: the old site at z 73..83 is refused by the natural terrain; two boxes)
    B.zone(14, 108, 57, 114, 62, "landfill")
    B.zone(14, 115, 57, 122, 62, "landfill")
    value("utilities.refused", "lots " .. B.n_lot_fail .. " nets " .. B.n_net_fail)
  end)

  -- 06 Services: police (kiosk, precincts), jail, fire, clinic and hospital, schools, libraries, college, parks and
  -- plazas, a museum (the only landmark-like lot in the lot catalog; reward lots are not in the catalog).
  case("fixture.big_city.06_services", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    -- Block (9, 2) x 81..87, z 25..31: public safety.
    B.plop("CV3x4_Jail", 81, 25, "jail", 0, true)
    B.plop("kiosk", 85, 25, "kiosk", 0, true)
    B.plop("CV3x4_DeluxePrecinct", 85, 26, "precinct_deluxe", 0, true)
    B.plop("CV3x2_4engineStationHouse", 81, 30, "fire_large", 0, true)
    B.plop("police", 85, 30, "precinct_local", 0, true)
    -- Block (6, 3) x 57..63, z 33..39: parks, plaza, museum.
    B.plop("PZ1x1_ParkFlowerGarden1", 57, 33, "park_flower", 0, true)
    B.plop("Pz1x1_ParkGreens1", 58, 33, "park_greens1", 0, true)
    B.plop("playground", 59, 33, "playground", 0, true)
    B.plop("plaza", 57, 35, "plaza2", 0, true)
    B.plop("park", 61, 33, "park2", 0, true)
    B.plop("CV2x3_ScienceHistoryArtMuseum", 61, 35, "museum", 0, true)
    -- Block (11, 5) x 97..103, z 49..55: health and fire.
    B.plop("CV3x4_LargeMedicalCenter", 97, 49, "hospital", 1, true)
    B.plop("clinic", 97, 54, "clinic", 0, true)
    B.plop("fire", 101, 49, "fire_small", 0, true)
    -- Block (5, 8) x 49..55, z 73..79: schools and libraries.
    B.plop("CV3x4_larger_elementary_school", 49, 73, "elementary", 0, true)
    B.plop("school", 49, 77, "school_k8", 0, true)
    B.plop("library", 53, 73, "library_small", 0, true)
    B.plop("CV3x4_MainCityLibrary", 53, 76, "library_main", 0, true)
    -- Block (8, 8) x 73..79, z 73..79: college (turned: 3 wide) and a larger precinct.
    B.plop("CV4x4_CityCollege", 73, 73, "college_city", 1, true)
    B.plop("CV3x4_36carLocalPrecinct", 77, 73, "precinct_big", 0, true)
    -- The campus in the utilities strip (the strip line x = 107 feeds it), north of the road z = 40.
    B.plop("CV4x6_large-high-school", 108, 34, "high_school_large", 0, true)
    B.plop("9-12LargeSchool", 112, 36, "high_school", 0, true)
    B.plop("CV4x4_CityCollege", 116, 37, "college", 0, true)
    value("services.refused", "lots " .. B.n_lot_fail)
  end)

  -- 07 Zones: R, C and I at low/medium/high (industry has medium and high-tech zones, plus farms) from the map.
  case("fixture.big_city.07_zones", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    local j = 0
    while B.MAP[j + 1] do
      local row = B.MAP[j + 1]
      local i = 0
      while i < 12 do
        local code = B.CODE[string.sub(row, i + 1, i + 1)]
        -- (no road reaches the blocks of the last column south of z = 64, see the transport case)
        if code and not (i == 11 and j >= 7) then B.zone_block(code, i, j) end
        i = i + 1
      end
      j = j + 1
    end
    value("zone.calls", B.n_zone .. " refused " .. B.n_zone_fail)
    expect(B.n_zone_fail < 20, "many PlaceZone calls were refused")
    frames(5)
  end)

  -- 08 Ordinances and the first snapshot before time passes.
  case("fixture.big_city.08_ordinances", function()
    if B.abort or B.cont then return skip(B.cont and "continue mode" or "no tile") end
    local names = { "Neighborhood Watch", "Smoke Detectors", "Pro-reading", "Free Clinics", "Junior Sports",
      "Water Conservation", "Power Conservation" }
    local i = 1
    while names[i] do
      local id = B.ordinance_id(names[i])
      if id then
        local av = port("ordinance", id)
        local ok = port("set_ordinance", id, true)
        local _, on = port("ordinance", id)
        value("ordinance." .. string.gsub(names[i], " ", "_"), "available=" .. tostring(av) .. " set=" .. tostring(ok) .. " on=" .. tostring(on))
      end
      i = i + 1
    end
    B.summary("built")
  end)

  -- 09 Simulate: fastest speed, ~10 years, periodic checks.
  case("fixture.big_city.09_simulate", function()
    if B.abort then return skip("no tile") end
    local years = argnum("years", 10)
    if years <= 0 then return skip("years:0") end
    B.keep_funds(100000000)
    local t0 = os.time()
    B.run(years)
    value("simulate.wall_seconds", os.difftime(os.time(), t0))
    local s = B.summary("final")
    expect(snapnum(s, "pop") > 0, "nobody lives in the big city after the run")
    expect((count("Building") or 0) > 200, "fewer than 200 buildings after the run")
  end)

  -- 10 Save under the fixed name, copy it out, reload it once to prove the file opens, and leave.
  case("fixture.big_city.10_save", function()
    if B.abort then return skip("no tile") end
    call("SimSpeedPause")
    frames(5)
    call("SetCityName", B.name)
    local st = call("SaveCity")
    value("save.status", tostring(st))
    expect_eq(st, 0, "SaveCity")
    frames(60)
    -- Where the file lands: the dylib's temporary Documents (SC4E2E_DOCS) / SimCity 4 / Regions / <region> /
    -- "City - <name>.sc4". It is removed with the run unless run.py --keep is used, so copy it when export:<path> is given.
    local docs = os.getenv and os.getenv("SC4E2E_DOCS") or nil
    local src = nil
    if docs then
      src = docs .. "/SimCity 4/Regions/" .. B.region .. "/City - " .. B.name .. ".sc4"
      local f = io.open(src, "rb")
      if f then
        local data = f:read("*a")
        f:close()
        value("save.file", src .. " " .. string.len(data) .. " bytes")
        local dst = argval("export")
        if dst then
          local o = io.open(dst, "wb")
          if o then
            o:write(data)
            o:close()
            value("save.exported", dst)
          else
            fail_at(1, "cannot write export:" .. dst)
          end
        end
      else
        fail_at(1, "no saved file at " .. src)
      end
    else
      note("SC4E2E_DOCS is not set: the saved file's path is unknown (look in the user directory's Regions/" .. B.region .. ")")
    end
    -- Reload the saved city by name and compare what the file holds with what was saved.
    local b0, n0 = count("Building"), count("Network")
    -- The reload proof costs memory (a run was killed by the 4 GB guard right after it): only with verify:on.
    if argval("verify", "off") == "on" and leave_city() then
      local settle = SC4L.settle_frames
      SC4L.settle_frames = 0
      local got = enter_city(B.name, "any")
      SC4L.settle_frames = settle
      if got then
        B.after_open()
        local b1, n1 = count("Building"), count("Network")
        value("reload.buildings", tostring(b0) .. " -> " .. tostring(b1))
        value("reload.network", tostring(n0) .. " -> " .. tostring(n1))
        expect_eq(b1, b0, "buildings after the reload")
        expect_eq(n1, n0, "network cells after the reload")
        B.summary("reloaded")
        leave_city()
      end
    end
    value("run.wall_seconds", os.difftime(os.time(), w0))
  end)
end)
