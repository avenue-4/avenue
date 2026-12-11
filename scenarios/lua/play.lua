-- scenarios/lua/play.lua: gameplay steps for the staged city scenarios (scenarios/gen/city.lua,
-- scenarios/play/cities.lua). Loaded with use("play") after the prelude (and use("family")).
--
-- A city is played the way a person plays it: a plan is a table of stages, each with the game
-- month it starts at (and optionally a condition on the last monthly snapshot); every stage is a
-- list of steps (roads, zones, a power plant, pipes...). The runner pauses, runs the stages that
-- are due, unpauses, advances one game month, takes a snapshot (sc4test.dump read back and turned
-- into `value snap.mNN.<field>` lines) and goes on. Every step logs its status and cost as a
-- `value` and checks its effect (`expect`: a network occupant in the box, a building on the lot);
-- the end of the plan checks what a player expects (people moved in, buildings grew, power).
--
-- Both binaries run the same file: the original (crates/oracle/e2e, sc4e2e_scenario.c) and the
-- port have the same `sc4test` entries, so the snapshot and the finance steps work in both, and
-- tools/sc4play.py compares the two result files snapshot by snapshot.
--
-- Commands (public command documentation, facts only:
-- https://github.com/0xC0000054/sc4-game-command-documentation/blob/main/commands/Maxis/AppCommands.md):
--   PlaceNetwork <type> x1 z1 x2 z2 <drag>  (0x100707c7c): names Road Rail Highway Street Pipe
--     PowerLine Avenue Subway LightRail = 0..8, numbers 9 Monorail 10 OneWayRoad 11 DirtRoad
--     12 GroundHighway;
--   PlaceZone <zone> x1 z1 x2 z2 (0x10070711d): 1..3 R low/medium/high, 4..6 C, 7 agriculture,
--     8 light (dirty/manufacturing) industry, 9 high-tech industry, 14 landfill; result 0 = cost;
--   PlaceLot <IID> x z <facing 0 N 1 E 2 S 3 W> <plop effects> <unused bool> (0x100707ab1): the
--     cell (x, z) becomes the position (x << 4, z << 4) and the lot covers, per axis, x - s/2 ..
--     x + s/2 - 1 for an even size s and x - s/2 .. x + s/2 for an odd one, sizes swapped for
--     facings 1 and 3 (cSC4ViewInputControlPlaceLot::GetLotCenterAndCellCoverage 0x1003bd6d6).
-- Lot IIDs come from scenarios/lua/catalog.lua (tools/sc4lotcat.py, the game's own exemplars), by
-- exemplar name; nothing here hardcodes an IID.
--
-- Money: a solvent plan (the default) runs a budget guard before every costly step and at every
-- month end: when the funds are below the reserve it issues a bond (IssueBond), and if that is
-- not enough deposits the rest (DepositFunds); every guard action is a `value guard.*` line, so
-- a run never fails just because the city went broke. A plan with `debt = true` has no guard
-- (the bankruptcy scenarios).
--
-- Time: the original's virtual clock moves one sim step per frame (sc4e2e.c), the port's
-- deterministic mode too; months are waited for in frames (os.time is fixed in the original), at
-- most `month_frames:<n>` frames per game month (default 30000).

use("catalog")

PLAY = { snaps = {}, last = nil, month = 0, reserve = 20000 }

-- ----------------------------------------------------------------------------------------------
-- The catalog.

--- The first catalog lot whose exemplar name contains `pat` (plain, case-insensitive):
--- { name, id (number), w, d }, or nil.
function lot_named(pat)
  local p = string.lower(pat)
  local i = 1
  while SC4CATALOG[i] do
    local e = SC4CATALOG[i]
    if string.find(string.lower(e[1]), p, 1, true) then
      return { name = e[1], id = tonumber(e[2], 16), w = e[3], d = e[4] }
    end
    i = i + 1
  end
  return nil
end

-- The lots a plan uses, by role (exemplar names of SimCity_1.dat).
PLAY.LOTS = {
  coal = "Up4x4_CoalPowerPlant", gas = "Up4x4_NaturalGasPowerPlant", oil = "Up4x4_OilPowerPlant",
  wind = "Up2x1_WindPower", solar = "Up6x6_SolarPowerPlant",
  tower = "Uw1x1_Water Tower", pump = "Uw1x1_WaterPumpingStation",
  treatment = "Uw3x5_WaterPurificationPlant",
  kiosk = "CV1x1_PoliceKiosk", police = "CV3X2_4carLocalPrecinct",
  fire = "CV1x2_2engineStationHouse", clinic = "CV1x2_UrgentCareClinic",
  school = "CV3x3_K-8SmallSchool", hospital = "CV3x4_LargeMedicalCenter",
  library = "CV2x2_SmallLibrary", recycling = "U3x2_Recycling Center",
  wte = "Up4x4_Waste to Energy",
  park_small = "PZ1x1_ParkFlowerGarden1", park = "PZ2x2_ParkGreens2", plaza = "PZ2x2_Plaza2",
  playground = "PZ1x1_Playground",
  rail_station = "Utils2x2_PassengerRailStation", freight_station = "Utils3x2_FreightRailStation",
  bus_station = "Utils12x4_BusStation", subway_station = "Utils1x1_SubwayStation",
}

-- ----------------------------------------------------------------------------------------------
-- Logging and the budget guard.

local function label(s)
  return "s." .. (PLAY.stage or "-") .. "." .. s
end

--- Funds through sc4test (both binaries); nil without it.
function play_funds()
  return port("funds")
end

--- The guard: funds below `need` (default the reserve) get a bond, then a deposit.
function guard(need)
  if PLAY.debt then return end
  need = need or PLAY.reserve
  local f = play_funds()
  if f == nil or f >= need then return end
  local ok, borrowed = port("bond", need - f)
  value(label("guard.bond"), tostring(ok) .. " " .. tostring(borrowed))
  f = play_funds() or need
  if f < need then
    port("deposit", need - f)
    value(label("guard.deposit"), need - f)
  end
end

-- ----------------------------------------------------------------------------------------------
-- Steps. Each returns true when it did what it should; failures are `fail` lines (expect).

local NET_KINDS = { Road = 1, Rail = 1, Highway = 1, Street = 1, Pipe = 1, PowerLine = 1, Avenue = 1,
  Subway = 1, LightRail = 1 }
local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }
local UNDERGROUND = { Pipe = true, Subway = true }

--- PlaceNetwork of a straight segment; checks a network occupant in its box (surface kinds).
--- `want` (default 0) is the status the original answers: a plan that runs into something the
--- original refuses passes 2 and the segment is not checked further.
function step_net(kind, x1, z1, x2, z2, tag, want)
  guard()
  local t = NET_NUMBERS[kind] or kind
  local st = call("PlaceNetwork", t, x1, z1, x2, z2, false)
  tag = tag or kind
  value(label(tag), tostring(st) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  if not expect_eq(st, want or 0, "PlaceNetwork " .. kind .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2) then return false end
  if st ~= 0 then return true end
  frames(2)
  if not UNDERGROUND[kind] then
    local kinds = { "Network" }
    if kind == "PowerLine" then kinds = { "Network", "PowerPole", "PowerLine" } end
    local n = count(kinds, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
    value(label(tag .. ".occupants"), n)
    return expect((n or 0) > 0, "no " .. kind .. " occupant after PlaceNetwork " .. x1 .. "," .. z1)
  end
  return true
end

--- PlaceZone; the cost is result 0.
function step_zone(zone, x1, z1, x2, z2, tag)
  guard()
  local st, cost = call("PlaceZone", zone, x1, z1, x2, z2)
  tag = tag or ("zone" .. zone)
  value(label(tag), tostring(st) .. " " .. tostring(cost))
  return expect_eq(st, 0, "PlaceZone " .. zone .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
end

--- PlaceLot of the catalog lot `role` (PLAY.LOTS key or exemplar name) with its top-left cell at
--- (x1, z1); checks a building inside its footprint. `want` (default 0): the status the original
--- answers (2: the site is taken, nothing more is checked).
function step_lot(role, x1, z1, facing, tag, want)
  guard()
  facing = facing or 0
  local lot = lot_named(PLAY.LOTS[role] or role)
  tag = tag or role
  if not expect(lot ~= nil, "no catalog lot for " .. role) then return false end
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local ax, az = x1 + math.floor(w / 2), z1 + math.floor(d / 2)
  local st = call("PlaceLot", lot.id, ax, az, facing, false, false)
  value(label(tag), tostring(st) .. " " .. lot.name .. " " .. x1 .. "," .. z1 .. " " .. w .. "x" .. d)
  if not expect_eq(st, want or 0, "PlaceLot " .. lot.name .. " at " .. x1 .. "," .. z1) then return false end
  if st ~= 0 then return true end
  frames(2)
  local n = count("Building", x1, z1, x1 + w - 1, z1 + d - 1)
  value(label(tag .. ".buildings"), n)
  return expect((n or 0) >= 1, "no building on the " .. lot.name .. " lot at " .. x1 .. "," .. z1)
end

--- Demolish of a box (urban renewal on a founded city).
function step_demolish(x1, z1, x2, z2, tag)
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  value(label(tag or "demolish"), tostring(st) .. " " .. tostring(cost))
  frames(2)
  return st == 0
end

--- Tax rates: `rates` maps a tax index (cISC4BudgetSimulator::SetTaxRate, 0..11: R$ R$$ R$$$,
--- Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT) to a rate in percent; `all = r` sets every one.
function step_taxes(rates, tag)
  local i = 0
  while i <= 11 do
    local r = rates[i] or rates.all
    if r then port("set_tax", i, r) end
    i = i + 1
  end
  local got = port("tax", 0)
  value(label(tag or "taxes"), tostring(got))
  return true
end

--- Ordinances by id (cISC4OrdinanceSimulator::SetOrdinanceOn); unavailable ones are recorded.
function step_ordinances(ids, on, tag)
  local i = 1
  while ids[i] do
    local id = ids[i]
    local av = port("ordinance", id)
    local ok = port("set_ordinance", id, on)
    value(label((tag or "ordinance") .. "." .. string.format("%08x", id)), tostring(av) .. " " .. tostring(ok))
    i = i + 1
  end
  return true
end

--- Department funding (cISC4DepartmentBudget::SetFundingPercentage), `fraction` 0..1.
function step_funding(depts, fraction, tag)
  local i = 1
  while depts[i] do
    local ok = port("set_funding", depts[i], fraction)
    value(label((tag or "funding") .. "." .. string.format("%08x", depts[i])), tostring(ok))
    i = i + 1
  end
  return true
end

-- ----------------------------------------------------------------------------------------------
-- The snapshot: one sc4test.dump block read back. The fields are the player's view of the city.

-- RCI demand ids of the demand simulator (the dump's `demand <id>` records): R$ R$$ R$$$,
-- Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT (the game's demand ids, 0x1010.. as in
-- crates/oracle/e2e/expected/london-kensington-12m.txt).
local DEMANDS = {
  { "00001010", "dR1" }, { "00001020", "dR2" }, { "00001030", "dR3" },
  { "00003110", "dCs1" }, { "00003120", "dCs2" }, { "00003130", "dCs3" },
  { "00003320", "dCo2" }, { "00003330", "dCo3" },
  { "00004100", "dIR" }, { "00004200", "dID" }, { "00004300", "dIM" }, { "00004400", "dIHT" },
}

local function zone_class(z)
  if z >= 1 and z <= 3 then return "R" end
  if z >= 4 and z <= 6 then return "C" end
  if z >= 7 and z <= 9 then return "I" end
  return "X"
end

local function kv(line, key)
  local _, _, v = string.find(line, key .. "=([^ ]+)")
  return v
end

--- The histories whose last value is a snapshot field `hist_<id>` (the dump has every history):
--- the mayor rating's (0a5cbf37) and three others.
HISTORY_FIELDS = { ["0a5cbf37"] = true, ["6a51178b"] = true, ["ca5ba3fb"] = true, ["4a5ba3d0"] = true }

--- Snapshot fields that recordings of the original made before the dump had their records lack:
--- compare_original and tools/e2e_compare.py do not count them as port-only when the recording
--- has none of them (once re-recorded, they are compared like every other field).
RECENT_SNAPSHOT_FIELDS = { mayor = true, mayor_max = true, mayor_min = true, advices = true,
  advice_list = true, rewards = true, reward_list = true, histories = true,
  hist_0a5cbf37 = true, hist_6a51178b = true, hist_ca5ba3fb = true, hist_4a5ba3d0 = true }

--- Order-independent hash of dump lines: sort the lines (byte order), then for every byte b of
--- every line followed by a "\n" (10): h = (h * 131 + b) % 2147483647, starting from h = 0.
--- Written as 8 lowercase hex digits ("%08x"); h * 131 + 255 < 2^39, exact in a double.
function lines_hash(lines)
  table.sort(lines)
  local h = 0
  local i = 1
  while lines[i] do
    local line = lines[i]
    local j = 1
    local n = string.len(line)
    while j <= n do
      h = math.mod(h * 131 + string.byte(line, j), 2147483647)
      j = j + 1
    end
    h = math.mod(h * 131 + 10, 2147483647)
    i = i + 1
  end
  return string.format("%08x", h)
end

--- Parses a dump block: { field = value } (numbers as strings, as written).
function parse_dump_file(path)
  local f = io.open(path, "r")
  if not f then return nil end
  local s = { lots = 0 }
  local dem = {}
  local i = 1
  while DEMANDS[i] do
    dem[DEMANDS[i][1]] = DEMANDS[i][2]
    i = i + 1
  end
  local states = {}
  local advices, rewards = {}, {}
  local lot_lines, dept_lines = {}, {}
  for line in f:lines() do
    local _, _, w = string.find(line, "^(%a+)")
    if w == "mayor" then
      s.mayor = kv(line, "rating"); s.mayor_max = kv(line, "max"); s.mayor_min = kv(line, "min")
    elseif w == "advice" then
      local _, _, adv, guid = string.find(line, "^advice (%x+) (%x+)")
      if adv then table.insert(advices, adv .. ":" .. guid .. ":" .. (kv(line, "priority") or "?")) end
    elseif w == "reward" then
      local _, _, guid = string.find(line, "^reward (%x+)")
      local st = kv(line, "state")
      if guid and st and st ~= "0" then table.insert(rewards, guid .. ":" .. st) end
    elseif w == "history" then
      local _, _, id = string.find(line, "^history (%x+)")
      s.histories = (s.histories or 0) + 1
      if id and HISTORY_FIELDS[id] then s["hist_" .. id] = kv(line, "value") or "none" end
    elseif w == "date" then
      local _, _, d = string.find(line, "^date ([^ ]+)")
      s.date = d
    elseif w == "funds" then
      local _, _, n = string.find(line, "^funds (.+)$")
      s.funds = n
    elseif w == "budget" then
      local _, _, k, n = string.find(line, "^budget (%S+) (%S+)")
      if k == "month_income" or k == "month_expense" or k == "tax_income" or k == "est_income" or k == "est_expenses" then
        s[k] = n
      end
    elseif w == "demand" then
      local _, _, id = string.find(line, "^demand (%x+)")
      if dem[id] then s[dem[id]] = kv(line, "active") end
    elseif w == "population" then
      local _, _, n = string.find(line, "^population (%S+)")
      s.pop = n
    elseif w == "sim" then
      local _, _, what = string.find(line, "^sim (%a+)")
      if what == "power" then
        s.power_prod = kv(line, "production"); s.power_cons = kv(line, "consumption")
        s.power_plants = kv(line, "plants"); s.powered = kv(line, "powered"); s.unpowered = kv(line, "unpowered")
      elseif what == "plumbing" then
        s.water_cap = kv(line, "capacity"); s.water_used = kv(line, "consumed"); s.pipes = kv(line, "pipes")
        s.watered = kv(line, "watered"); s.unwatered = kv(line, "unwatered")
      elseif what == "crime" then
        s.crime = kv(line, "average"); s.crimes = kv(line, "monthly")
      elseif what == "landvalue" then
        s.landvalue = kv(line, "average")
      elseif what == "residential" then
        s.eq = kv(line, "eq"); s.hq = kv(line, "hq"); s.le = kv(line, "le")
      end
    elseif w == "lot" then
      local z = tonumber(kv(line, "zone") or "0") or 0
      local st = kv(line, "state") or "?"
      local key = "lots_" .. zone_class(z) .. "_s" .. st
      states[key] = (states[key] or 0) + 1
      s.lots = s.lots + 1
      if kv(line, "power") == "1" then s.lots_powered = (s.lots_powered or 0) + 1 end
      table.insert(lot_lines, line)
    elseif w == "dept" then
      table.insert(dept_lines, line)
    elseif w == "grid" then
      local _, _, name, h = string.find(line, "^grid (%S+) %S+ %S+ (%S+)")
      if name then s["grid_" .. name] = h end
    elseif w == "occupants" then
      local _, _, n = string.find(line, "^occupants total (%S+)")
      if n then
        s.occupants = n
      else
        local _, _, typ, cnt = string.find(line, "^occupants (%x+) (%S+)")
        if typ then s["occ_" .. typ] = cnt end
      end
    elseif w == "network" then
      local _, _, t, n = string.find(line, "^network (%d+) (%d+)")
      if t then s["net" .. t] = n end
    end
  end
  f:close()
  for k, v in pairs(states) do s[k] = v end
  s.lots_hash = lines_hash(lot_lines)
  s.dept_hash = lines_hash(dept_lines)
  if s.mayor then
    -- Fixed-width lowercase hex ids: string order is the ids' unsigned order.
    table.sort(advices)
    table.sort(rewards)
    s.advices = table.getn(advices)
    s.advice_list = table.concat(advices, ",")
    s.rewards = table.getn(rewards)
    s.reward_list = table.concat(rewards, ",")
  end
  return s
end

-- The order the fields are written in (unknown fields after, sorted).
local FIELD_ORDER = { "date", "pop", "funds", "month_income", "month_expense", "tax_income",
  "est_income", "est_expenses", "dR1", "dR2", "dR3", "dCs1", "dCs2", "dCs3", "dCo2", "dCo3",
  "dIR", "dID", "dIM", "dIHT", "power_prod", "power_cons", "power_plants", "powered", "unpowered",
  "water_cap", "water_used", "pipes", "watered", "unwatered", "crime", "crimes", "landvalue",
  "eq", "hq", "le", "lots", "lots_powered", "occupants", "mayor", "mayor_max", "mayor_min",
  "advices", "advice_list", "rewards", "reward_list", "histories", "hist_0a5cbf37", "hist_6a51178b",
  "hist_ca5ba3fb", "hist_4a5ba3d0" }

--- Dumps, reads the block back, writes it as `value snap.<tag>.<field>` lines, keeps it in
--- PLAY.last. nil when there is no dump.
function snapshot(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value("snap." .. tag, "no dump")
    -- The original has no sc4test table and dumps from its own runner; on the port a missing dump is a failure.
    if sc4test ~= nil then fail_at(2, "snapshot " .. tag .. ": the port gave no dump (" .. tostring(path) .. ")") end
    return nil
  end
  local s = parse_dump_file(path)
  if not s then
    value("snap." .. tag, "dump unreadable")
    if sc4test ~= nil then fail_at(2, "snapshot " .. tag .. ": the dump " .. tostring(path) .. " cannot be read") end
    return nil
  end
  local seen = {}
  local i = 1
  while FIELD_ORDER[i] do
    local k = FIELD_ORDER[i]
    if s[k] ~= nil then value("snap." .. tag .. "." .. k, s[k]) end
    seen[k] = true
    i = i + 1
  end
  local rest = {}
  for k, _ in pairs(s) do
    if not seen[k] then table.insert(rest, k) end
  end
  table.sort(rest)
  i = 1
  while rest[i] do
    value("snap." .. tag .. "." .. rest[i], s[rest[i]])
    i = i + 1
  end
  PLAY.last = s
  table.insert(PLAY.snaps, s)
  return s
end

--- A snapshot field as a number (0 when the snapshot has no such field). A missing snapshot is never read as zeros: on
--- the port the case fails, naming the field (snapshot() already failed when the dump was missing; this stops a check
--- like `snapnum(s, "pop") >= 0` from passing on nothing). The original has no snapshot of its own to ask for, and
--- reads 0 there.
function snapnum(s, k)
  if not s then
    if sc4test ~= nil and sc4test.binary ~= "original" then
      fail_at(2, "snapnum(" .. tostring(k) .. "): there is no snapshot to read it from")
    end
    return 0
  end
  return tonumber(s[k] or "0") or 0
end

--- Lots of a zone class ("R", "C", "I") in any state, from a snapshot.
function lots_of(s, class)
  local n = 0
  if not s then return 0 end
  for k, v in pairs(s) do
    if string.find(k, "^lots_" .. class .. "_s") then n = n + v end
  end
  return n
end

-- ----------------------------------------------------------------------------------------------
-- City opening and time.

--- Answers the edge-mismatch dialog 0x6a4d0a59 the popups-on settle frames can open on a new tile
--- ("no"), as terrain.lua does; left open it blocks every click and the city never finishes opening.
local function dismiss_edge_mismatch()
  local n = 0
  while n < 4 and port_has("ui_find") and sc4test.ui_find("0x6a4d0a59") do
    if not sc4test.click("0x6a4d0a71") then sc4test.click("0x6a4d0a6b") end
    frames(10)
    n = n + 1
  end
end

--- Opens a fresh unfounded tile (`region`, `size`), names and establishes it, and lets the load
--- settle with popups on: the power simulator starts on the terrain's edges-reconciled message,
--- which ReconcileEdgesWithNeighboringCities (0x10073f916) only sends with popups enabled
--- (scenarios/diff/power_line_lot.lua, U7). A city runs from its first frame and SimSpeedPause
--- toggles, so the settle runs paused between two toggles and the city is running at the end
--- (econ_16, edge_14 and the original's recordings of the diff scenarios rely on it).
function play_new_city(region, size)
  if not open_region(region) then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = new_city(size)
  SC4L.settle_frames = settle
  if not got then return false end
  -- Paused for the settle...
  call("SimSpeedPause")
  call("SetCityName", "Playville")
  if not expect_eq(call("SetCityEstablished", true), 0, "SetCityEstablished") then return false end
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  dismiss_edge_mismatch()
  call("SetPopupModalDialogsEnabled", false)
  -- ...and running again after it.
  call("SimSpeedPause")
  local w, h = city_size()
  value("city.size", w .. "x" .. h)
  return true
end

--- Opens a founded city of a region (a scratch copy: both runners give each run its own user
--- directory) with the same settle as play_new_city: paused during it, running at the end.
function play_open_city(region, city)
  if not open_region(region) then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(city, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  dismiss_edge_mismatch()
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  local w, h = city_size()
  value("city.size", w .. "x" .. h)
  return true
end

local SPEEDS = { slow = "SimSpeedSlow", medium = "SimSpeedMedium", fast = "SimSpeedFast" }

--- Unpaused until the calendar month changes and its day `snap_day:<n>` (default 10) is reached
--- (frames, at most month_frames), then paused. true when the month changed. The snapshot is
--- taken some days into the month, not on its first day: the two binaries move a different
--- number of days per frame (.tasks/port-play/P2), and the month-start budget charge would land
--- on either side of a first-day snapshot.
function advance_month()
  local y0, m0 = sim_date()
  if y0 == nil then return false end
  local start = y0 * 12 + m0
  local sday = argnum("snap_day", 10)
  call(SPEEDS[PLAY.speed or "fast"] or "SimSpeedFast")
  local cap = argnum("month_frames", 30000)
  local n = 0
  local moved = false
  -- Diagnostics (diag_dump_every:<k>): a sc4test.dump every k polls of the first month, so the
  -- two binaries' states can be diffed frame by frame (both sides make the same calls).
  DIAG_MONTHS = (DIAG_MONTHS or 0) + 1
  local every = DIAG_MONTHS == 1 and argnum("diag_dump_every", 0) or 0
  while n < cap do
    frames(2)
    n = n + 2
    if every > 0 and math.mod(n / 2, every) == 0 then port("dump") end
    local y, m, d = sim_date()
    if y ~= nil and y * 12 + m > start then
      moved = true
      if y * 12 + m > start + 1 or (d or 99) >= sday then break end
    end
  end
  call("SimSpeedPause")
  return moved
end

-- ----------------------------------------------------------------------------------------------
-- The plan runner.

--- A stage is due at month `at` (and when `when(last snapshot, month)` holds, if given); a stage
--- with `every = k` repeats every k months from `at` (e.g. the tax guard).
local function due(st, month)
  if month < (st.at or 0) then return false end
  if st.done and not st.every then return false end
  if st.every and st.last and month - st.last < st.every then return false end
  if st.when and not st.when(PLAY.last, month) then
    if st.deadline and month >= st.deadline then return true end
    return false
  end
  return true
end

--- Runs `plan` ({ months = N, stages = { { name, at, when, deadline, every, run = fn }, ... },
--- debt = bool, speed = "fast" }). Snapshot m00 after the founding stages, then one per month.
function run_plan(plan)
  PLAY.debt = plan.debt
  PLAY.speed = argval("speed", plan.speed or "fast")
  PLAY.reserve = plan.reserve or PLAY.reserve
  PLAY.snaps, PLAY.last, PLAY.closed = {}, nil, nil
  local months = argnum("months", plan.months or 36)
  local month = 0
  while month <= months do
    PLAY.month = month
    local i = 1
    while plan.stages[i] do
      local st = plan.stages[i]
      if due(st, month) then
        PLAY.stage = st.name
        note("stage " .. st.name .. " month " .. month)
        st.run(PLAY.last, month)
        st.done, st.last = true, month
        PLAY.stage = nil
      end
      i = i + 1
    end
    if month == 0 then snapshot(string.format("m%02d", 0)) end
    if month == months then break end
    if not advance_month() then
      -- plan.closes: the original ends this city itself (the mayor is thrown out in debt) and
      -- goes back to the region, so the date stops because the city is gone.
      if plan.closes and not in_city() then
        value("closed_month", month)
        PLAY.closed = month
      else
        fail_at(1, "the date did not move in month " .. month)
      end
      break
    end
    month = month + 1
    local s = snapshot(string.format("m%02d", month))
    if s and not plan.debt then guard() end
  end
  if plan.closes then expect(PLAY.closed ~= nil, "the city was not closed in debt") end
  if plan.expect then plan.expect(PLAY.last) end
end

-- ----------------------------------------------------------------------------------------------
-- Covering sets of variants: a greedy pairwise cover of `axes` ({ { name, { v1, v2, ... } },
-- ... }); every pair of values of two axes appears in at least one variant. The first variant is
-- the first value of every axis (the canonical playthrough). Deterministic (no RNG).

function pairwise(axes)
  local na = table.getn(axes)
  local need = {}
  local function key(a, i, b, j) return a .. ":" .. i .. "|" .. b .. ":" .. j end
  local left = 0
  local a = 1
  while a <= na do
    local b = a + 1
    while b <= na do
      local i = 1
      while i <= table.getn(axes[a][2]) do
        local j = 1
        while j <= table.getn(axes[b][2]) do
          need[key(a, i, b, j)] = true
          left = left + 1
          j = j + 1
        end
        i = i + 1
      end
      b = b + 1
    end
    a = a + 1
  end
  local function gain(pick)
    local g = 0
    local x = 1
    while x <= na do
      local y = x + 1
      while y <= na do
        if pick[x] and pick[y] and need[key(x, pick[x], y, pick[y])] then g = g + 1 end
        y = y + 1
      end
      x = x + 1
    end
    return g
  end
  local function take(pick)
    local x = 1
    while x <= na do
      local y = x + 1
      while y <= na do
        local k = key(x, pick[x], y, pick[y])
        if need[k] then
          need[k] = nil
          left = left - 1
        end
        y = y + 1
      end
      x = x + 1
    end
  end
  local out = {}
  local first = {}
  a = 1
  while a <= na do first[a] = 1; a = a + 1 end
  take(first)
  table.insert(out, first)
  while left > 0 do
    -- Seed with the first uncovered pair (in axis/value order), then fill each other axis with
    -- the value that covers the most new pairs.
    local pick = {}
    local found = false
    a = 1
    while a <= na and not found do
      local b = a + 1
      while b <= na and not found do
        local i = 1
        while i <= table.getn(axes[a][2]) and not found do
          local j = 1
          while j <= table.getn(axes[b][2]) and not found do
            if need[key(a, i, b, j)] then
              pick[a], pick[b] = i, j
              found = true
            end
            j = j + 1
          end
          i = i + 1
        end
        b = b + 1
      end
      a = a + 1
    end
    local x = 1
    while x <= na do
      if not pick[x] then
        local best, bv = -1, 1
        local v = 1
        while v <= table.getn(axes[x][2]) do
          pick[x] = v
          local g = gain(pick)
          if g > best then best, bv = g, v end
          v = v + 1
        end
        pick[x] = bv
      end
      x = x + 1
    end
    take(pick)
    table.insert(out, pick)
  end
  -- As { axis name = value } tables.
  local res = {}
  local k = 1
  while out[k] do
    local v = {}
    local x = 1
    while x <= na do
      v[axes[x][1]] = axes[x][2][out[k][x]]
      x = x + 1
    end
    table.insert(res, v)
    k = k + 1
  end
  return res
end
