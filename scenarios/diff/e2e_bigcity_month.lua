-- scenarios/diff/e2e_bigcity_month.lua (e2e plan T40; feeds D02/D03): stages the Big City fixture exactly like
-- fixtures/big_city.lua case 00_continue (the `continue:<fixture>` argument; also SC4E2E_DOCS, region:, name:), pauses,
-- runs ONE sim month at the fastest speed, and records the state dump before and after as value() lines: funds,
-- budget lines (month_income, month_expense, tax_income and every other `budget` row the dump writes, i.e. the tax
-- income per type where the dump has it), demand per kind (`demand <id> ... active=`), population.
-- Arguments: those of the prelude plus continue:<file.sc4> (default: the shipped fixture
-- scenarios/fixtures/E2E-Big-City-10y.sc4, a city of about 18000 people that is stable from year to year).
-- The case is skipped, with the reason, only when the staging cannot be done: the fixture file is missing, or neither
-- SC4E2E_DOCS nor the port's own regions folder (the save path of London/Kensington) can be found.
-- Checked: the fixture opens under its name, the city has people and funds before and after, the month is exactly one
-- calendar month later, the people count stays within a tenth over the month, and every dump has its funds and
-- population rows.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("play")
use("mega")

local NAME = argval("name", "E2E Big City")
local REGION = argval("region", "Timbuktu")
local CONT = argval("continue", SC4L.dir .. "/../fixtures/E2E-Big-City-10y.sc4")

--- Same as big_city.lua B.after_open: popups on for a few frames so power/water/demand start, then paused.
local function after_open()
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

--- One dump, its funds / budget / demand / population rows as value() lines under `tag`. Returns the funds and the
--- population as numbers (nil when the dump has no such row).
local function snapshot(tag)
  local ok, path = port("dump")
  if not (ok and type(path) == "string") then
    fail_at(2, tag .. ": no dump")
    return nil, nil
  end
  local f = io.open(path, "r")
  if not f then return nil, nil end
  local n = 0
  local funds, pop = nil, nil
  for line in f:lines() do
    local _, _, w = string.find(line, "^(%a+)")
    if w == "funds" or w == "population" or w == "budget" or w == "demand" then
      n = n + 1
      local _, _, rest = string.find(line, "^%a+ (.*)$")
      value(tag .. "." .. w .. "." .. n, (string.gsub(w .. " " .. (rest or ""), "%s+$", "")))
      local _, _, first = string.find(rest or "", "^(%S+)")
      if w == "funds" then funds = tonumber(first) end
      if w == "population" then pop = tonumber(first) end
    end
  end
  f:close()
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  expect(funds ~= nil, tag .. ": the dump has no funds row")
  expect(pop ~= nil, tag .. ": the dump has no population row")
  return funds, pop
end

main(function()
  case("diff.e2e_bigcity_month", function()
    local f = io.open(CONT, "rb")
    if not f then return skip("no fixture file " .. tostring(CONT)) end
    local data = f:read("*a")
    f:close()
    local root, why = MG.regions_dir()
    if not root then return skip("no regions folder: " .. tostring(why)) end
    local dir = root .. REGION .. "/"
    -- Every unfounded tile file goes (big_city.lua 00_continue explains why), then the fixture takes the folder.
    local n = 0
    while n <= 120 do
      local f2 = dir .. "City - New City"
      if n > 0 then f2 = f2 .. " (" .. n .. ")" end
      if os.remove then os.remove(f2 .. ".sc4") end
      n = n + 1
    end
    local o = io.open(dir .. "City - " .. NAME .. ".sc4", "wb")
    if not o then return fail_at(1, "cannot write the city file in " .. dir) end
    o:write(data)
    o:close()
    -- The region screen lists the folder when it is built: another region and back rebuilds it.
    if not open_region("London") then return end
    if not open_region(REGION) then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city(NAME, "any")
    if not got then
      local st = call("LoadCity", "", "medium", "any")
      if st == 0 and wait_until(in_city, SC4L.load_timeout) then got = true end
    end
    SC4L.settle_frames = settle
    if not got then return fail_at(1, "the fixture city did not open") end
    local _, cname = call("GetCityName")
    if cname ~= NAME then return fail_at(1, "opened '" .. tostring(cname) .. "' instead of '" .. NAME .. "'") end
    after_open()
    local funds0, pop0 = snapshot("before")
    if pop0 ~= nil then expect(pop0 > 5000, "the fixture city is not big: " .. tostring(pop0) .. " people") end
    if funds0 ~= nil then expect(funds0 > 1000000, "the fixture city is not rich: " .. tostring(funds0)) end

    -- One sim month at the fastest speed, polled every 10 frames (big_city.lua B.run).
    local y0, m0 = sim_date()
    if y0 == nil then return fail_at(2, "no simulation date") end
    local target = y0 * 12 + m0 + 1
    call("SimSpeedFast")
    local frames_run, cap = 0, 30000 * 4
    while frames_run < cap do
      frames(10)
      frames_run = frames_run + 10
      if not in_city() then return fail_at(1, "the city was closed while running") end
      local y, m = sim_date()
      if y ~= nil and y * 12 + m >= target then break end
    end
    call("SimSpeedPause")
    frames(5)
    if frames_run >= cap then fail_at(1, "frame cap reached before the month ended") end
    local funds1, pop1 = snapshot("after")
    local y1, m1 = sim_date()
    expect(y1 ~= nil and y1 * 12 + m1 == target, "one month at the fastest speed did not end in the next calendar month")
    if pop0 ~= nil and pop1 ~= nil then
      expect(pop1 > pop0 * 0.9 and pop1 < pop0 * 1.1, "the people count moved from " .. pop0 .. " to " .. pop1 .. " in one month")
    end
    if funds1 ~= nil then expect(funds1 > 1000000, "the fixture city's funds fell to " .. tostring(funds1)) end
    leave_city()
  end)
end)
