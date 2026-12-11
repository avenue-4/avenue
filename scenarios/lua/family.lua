-- scenarios/lua/family.lua: the driver shared by the generated families in scenarios/gen/.
-- Loaded with use("family") after the prelude. A family is a list of cases built at runtime by
-- loops over the command lists; run_family runs them with a reset between cases and the cheap
-- invariants of test-kernel-design.md section 4 around each one.
--
-- Arguments (key:value on the -LuaScript line):
--   list                 only write `case <name>` lines (the runner's enumeration), run nothing
--   only:<text>          run the cases whose name contains <text>
--   from:<i> limit:<n>   run cases i .. i+n-1 (1-based; for sharding)
--   reset:each|once      a fresh city before every case (default) or only before the first
--   base:new             the city a case starts from: an unfounded tile (LoadCity "" <size> empty)
--   base:<Region>/<City> or a founded city (LoadRegion <Region>, LoadCity <City> any)
--   region:<name>        the region of base:new (default: the one the game opened)
--   size:small|medium|large   the tile of base:new (default small)

--- Opens the base city of a case. Paused, so the date invariant holds. true on success.
function base_city(opts)
  local base = argval("base", opts.base or "new")
  local ok
  if base == "new" then
    ok = open_region(argval("region", opts.region))
    if ok then ok = new_city(argval("size", opts.size or "small")) ~= nil end
    -- A new tile is not established until it is named: the View3DWin tools refuse to start
    -- before that (cSC4View3DWin::InvokeZoningTool 0x100783d86 checks cISC4City::GetEstablished).
    if ok then
      call("SetCityName", "Testville")
      ok = expect_eq(call("SetCityEstablished", true), 0, "SetCityEstablished")
    end
  else
    local _, _, region, city = string.find(base, "^(.-)/(.*)$")
    if not region then region, city = nil, base end
    ok = open_region(region)
    if ok then ok = enter_city(city, "any") ~= nil end
  end
  if ok then call("SimSpeedPause") end
  return ok
end

-- Invariants (1) and (4) of the design, measured around each case.
local function inv_begin()
  local s = {}
  s.day = sim_day()
  s.not_ported = port("not_ported")
  return s
end

local function inv_end(s)
  -- A play plan whose city the game itself closed (play.lua run_plan, plan.closes) has no date
  -- left to compare: the original goes back to the region (gen/city.lua broke_overspend).
  local closed = PLAY ~= nil and PLAY.closed ~= nil and not in_city()
  if s.day ~= nil and not closed then
    local d = sim_day()
    -- (4) the date never goes back and does not move while SimSpeedPause holds.
    expect(d ~= nil and d >= s.day, "date went back: " .. tostring(s.day) .. " -> " .. tostring(d))
    if d ~= nil and d ~= s.day then value("paused_date_moved", d - s.day) end
  end
  if s.not_ported ~= nil then
    local n = port("not_ported")
    expect(n == s.not_ported, "new not_ported entries: " .. tostring(s.not_ported) .. " -> " .. tostring(n))
  end
end

--- Runs `cases` ({ name = ..., run = function(c) ... end, ... }) as family `family`. opts: base,
--- region, size, reset, open(c) (the family's own way into its city), compare_original.
function run_family(family, cases, opts)
  opts = opts or {}
  local n = table.getn(cases)
  emit("family " .. family .. " " .. n)
  if argval("list") then
    local i = 1
    while i <= n do
      emit("case " .. family .. "." .. cases[i].name)
      i = i + 1
    end
    return
  end
  local first = argnum("from", 1)
  local last = first + argnum("limit", n) - 1
  if last > n then last = n end
  local reset = argval("reset", opts.reset or "each")
  local fresh = false
  local i = first
  while i <= last do
    local c = cases[i]
    case(family .. "." .. c.name, function()
      if reset == "each" or not fresh then
        -- opts.open(c): the family's own way into its city (scenarios/lua/play.lua); else base_city.
        local opened
        if opts.open then opened = opts.open(c) else opened = base_city(opts) end
        if not opened then
          fresh = false
          return
        end
        fresh = true
      end
      local s = inv_begin()
      c.run(c)
      inv_end(s)
      -- opts.compare_original: every value of the case against the original's recording
      -- (prelude compare_original; nothing when the case has none).
      if opts.compare_original then compare_original() end
    end)
    i = i + 1
  end
  if in_city() and reset == "each" then leave_city() end
end

--- The inclusive bounding box of a list of {x1, z1, x2, z2} segments, grown by `pad` cells.
function bbox(segs, pad)
  pad = pad or 0
  local x1, z1, x2, z2 = 1e9, 1e9, -1e9, -1e9
  local i = 1
  while segs[i] do
    local s = segs[i]
    x1 = math.min(x1, s[1], s[3])
    z1 = math.min(z1, s[2], s[4])
    x2 = math.max(x2, s[1], s[3])
    z2 = math.max(z2, s[2], s[4])
    i = i + 1
  end
  return x1 - pad, z1 - pad, x2 + pad, z2 + pad
end
