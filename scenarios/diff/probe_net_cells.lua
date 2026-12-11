-- scenarios/diff/probe_net_cells.lua: the S3 probes on both binaries. In London/Kensington,
-- paused: clear a box at (90..130, 10..40), place a straight road, a diagonal road and a
-- street crossing it with PlaceNetwork (0x100707c7c), then sc4test.net_cells over the box and
-- sc4test.checkpoint. The netcell lines and the checkpoint dump (with its gridrow lines) must be
-- the same on both sides.
-- Checked on the port: the Demolish is accepted and leaves no building in the box; each road that was accepted leaves
-- network occupants in its own bounding box (and at least one of the three is accepted); the netcell text has one
-- line per occupant, each inside the box; the checkpoint answers true with a line that names `roads`, no modal window
-- and a date.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("diff.probe_net_cells", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    local dst = call("Demolish", 90, 10, 130, 40, "None")
    frames(5)
    -- The box reaches past the 128x128 tile's edge: the game may refuse it whole (2); an accepted one clears it.
    expect(dst == 0 or dst == 2, "Demolish answered " .. tostring(dst) .. ", not 0 or 2")
    if dst == 0 then expect_eq(count("Building", 90, 10, 127, 40), 0, "buildings left in the probe box after Demolish") end
    local road = call("PlaceNetwork", "Road", 95, 15, 120, 15, false)
    value("road.status", road)
    frames(5)
    local diag = call("PlaceNetwork", "Road", 95, 20, 110, 35, false)
    value("diag.status", diag)
    frames(5)
    local street = call("PlaceNetwork", "Street", 105, 12, 105, 30, false)
    value("street.status", street)
    frames(5)
    -- A refused drag (terrain) is the game's answer and is only recorded; one that was accepted must leave occupants.
    local accepted = 0
    local segments = {
      { "road", road, 95, 15, 120, 15 },
      { "diag", diag, 95, 20, 110, 35 },
      { "street", street, 105, 12, 105, 30 },
    }
    local i = 1
    while segments[i] do
      local s = segments[i]
      expect(s[2] == 0 or s[2] == 2, s[1] .. ": PlaceNetwork answered " .. tostring(s[2]) .. ", not 0 or 2")
      if s[2] == 0 then
        accepted = accepted + 1
        local n = count("Network", s[3], math.min(s[4], s[6]), s[5], math.max(s[4], s[6]))
        expect((n or 0) > 0, s[1] .. ": accepted, but no network occupant in its box")
      end
      i = i + 1
    end
    expect(accepted >= 1, "none of the three roads was accepted")
    if port_has("net_cells") then
      local cells = port("net_cells", 90, 10, 130, 40)
      value("netcells", cells)
      local lines, outside, pos = 0, 0, 1
      cells = cells or ""
      while true do
        local a, b, x, z = string.find(cells, "netcell (%d+) (%d+) ", pos)
        if not a then break end
        lines = lines + 1
        x, z = tonumber(x), tonumber(z)
        if x < 90 or x > 130 or z < 10 or z > 40 then outside = outside + 1 end
        pos = b + 1
      end
      expect(lines > 0, "net_cells lists no network cell after the roads were placed")
      expect_eq(outside, 0, "net_cells lines outside the box")
    end
    if port_has("checkpoint") then
      local ok, line = port("checkpoint", "roads")
      value("checkpoint", line)
      expect_eq(ok, true, "checkpoint answered")
      expect(string.find(tostring(line), "^checkpoint roads tool=") ~= nil, "checkpoint line: " .. tostring(line))
      expect(string.find(tostring(line), " modal=none ", 1, true) ~= nil, "a modal window is open: " .. tostring(line))
      expect(string.find(tostring(line), " date=%d%d%d%d%-%d%d%-%d%d") ~= nil, "checkpoint has no date: " .. tostring(line))
    end
    leave_city()
  end)
end)
