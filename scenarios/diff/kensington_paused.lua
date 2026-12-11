-- scenarios/diff/kensington_paused.lua: the first differential scenario (tools/sc4diff.py runs it
-- in the original and in the port and compares the step traces). The shipped founded city
-- London/Kensington, paused as soon as it is open, then read only: funds, the lot configuration
-- ids, GetCitySize, GetOccupantCount and one state dump. Nothing here goes near the known port
-- bugs of port_skips.txt (no PlaceNetwork, no zoning, no lots, no save). Arguments: those of the
-- prelude.
-- Checked: the case against the original's recording (original_gate), and the rules of a paused, read-only look at
-- the shipped city: it is Kensington, 128x128 cells, the simulation date does not move over the reads, and the city
-- has networks and buildings.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "diff.kensington_paused" })

main(function()
  case("diff.kensington_paused", function()
    if not open_region("London") then return end
    -- Pause before the settle frames: the city must not run between the load and the reads
    -- (enter_city's settle frames would be unpaused simulation).
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)

    value("app_state", app_state())
    local _, name = call("GetCityName")
    value("name", name)
    local day = sim_day()
    value("day", day)
    local w, h = city_size()
    value("size", tostring(w) .. "x" .. tostring(h))
    expect_eq(name, "Kensington", "the city that opened")
    expect_eq(w, 128, "city width")
    expect_eq(h, 128, "city height")
    local f = port("funds")
    if f ~= nil then value("funds", f) end
    local ids = port("lot_ids")
    if type(ids) == "table" then
      local n = table.getn(ids)
      value("lot_ids", n)
      if n > 0 then value("lot_ids.range", string.format("%08x-%08x", ids[1], ids[n])) end
    end
    -- The kernel/K10 probe's box (cells 4..9 of column 4): 0 6 there after a road; none here.
    local st, nnet = call("GetOccupantCount", "Network", "Rect:64 64 80 160 ")
    value("networks.probe_rect", tostring(st) .. " " .. tostring(nnet))
    local nets, buildings = count("Network"), count("Building")
    value("networks", nets)
    value("buildings", buildings)
    local day_after = sim_day()
    value("day_after", day_after)
    expect((nets or 0) > 0, "Kensington has no network occupants")
    expect((buildings or 0) > 0, "Kensington has no buildings")
    expect(day ~= nil, "no simulation date")
    expect_eq(day_after, day, "the date moved while the city was paused and only read")
    port("dump")
    leave_city()
  end)
end)
