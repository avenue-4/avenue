-- scenarios/regress/ave_08_health_clinic_life.lua: Clinic and hospital on a residential block: the health budget is active.
-- Behaviour: clinics and hospitals belong to the health department (0xaa538cb3); the city stays consistent for 3 months.
-- Arguments: the prelude's, region:<name> (Timbuktu), months:<n> where the scenario has a month count, stay.
-- Port-only probes (sc4test: funds, dump, invariants) are used through the prelude's port(), so the file also
-- runs unchanged in the original, where the checks that need them are skipped.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("invariants")


local COAL = tonumber("02000002", 16)
local DEPT = {
  police = tonumber("a2963983", 16), fire = tonumber("28f55a9f", 16),
  health = tonumber("aa538cb3", 16), education = tonumber("4a538cc6", 16),
}

-- The shared town: coal plant 9..12 x 2..5 (diff/growth.lua), one road x = 11 (z 6..40), residential 12..15 x 6..22,
-- commercial 12..15 x 23..40 (touching the residential block, which conducts power), industrial 7..10 x 6..40.
-- opts.plant = false leaves the plant out; opts.zones = false leaves the zones out.
local function town(opts)
  opts = opts or {}
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  PLAY.speed = argval("speed", "fast")
  if opts.plant ~= false then
    local st = call("PlaceLot", COAL, 8, 4, 0, false, false)
    value("plant.status", tostring(st))
    expect_eq(st, 0, "PlaceLot coal plant")
    frames(5)
  end
  step_net("Road", 11, 6, 11, 40, "road")
  if opts.zones ~= false then
    step_zone(1, 12, 6, 15, 22, "zoneR")
    step_zone(4, 12, 23, 15, 40, "zoneC")
    step_zone(8, 7, 6, 10, 40, "zoneI")
  end
  frames(5)
  return true
end

--- One game month, a snapshot (nil without the port's dump), the date checked to have moved.
local function month(tag)
  local moved = advance_month()
  value("moved." .. tag, tostring(moved))
  expect(moved, "the date did not move in " .. tag)
  return snapshot(tag)
end

--- `n` months tagged m01, m02 ...; returns the last snapshot.
local function run_months(n)
  local s = nil
  local k = 1
  while k <= n do
    s = month(string.format("m%02d", k))
    k = k + 1
  end
  return s
end

--- true/false: the dump has a `dept <id>` record (a department budget exists); nil without a dump.
local function has_dept(id)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return nil end
  local f = io.open(path, "r")
  if not f then return nil end
  local want = "dept " .. string.format("%08x", id)
  local found = false
  for line in f:lines() do
    if string.find(line, want, 1, true) == 1 then found = true end
  end
  f:close()
  return found
end

--- Department funding through the port probe; a false answer (no such department) is a failure.
local function fund(id, fraction)
  local ok = port("set_funding", id, fraction)
  value("funding." .. string.format("%08x", id), tostring(ok))
  expect(ok ~= false, "no department budget " .. string.format("%08x", id))
  return ok
end

local function truthy(v) return v == 1 or v == true end

--- The end of every case: the city's own consistency, then back to the region.
local function wrap_up()
  check_invariants()
  if not argval("stay") then leave_city() end
end

main(function()
  case("regress.ave_08_health_clinic_life", function()
    if not town() then return end
    step_lot("clinic", 17, 10, 0, "clinic")
    step_lot("hospital", 17, 20, 0, "hospital")
    fund(DEPT.health, 1.0)
    local s = run_months(argnum("months", 3))
    local d = has_dept(DEPT.health)
    value("dept.health", tostring(d))
    expect(d ~= false, "no health department budget in the dump")
    if s then
      value("hq", snapnum(s, "hq"))
      value("le", snapnum(s, "le"))
      expect(snapnum(s, "month_expense") > 0, "no monthly expense with a clinic and a hospital")
    end
    wrap_up()
  end)
end)
