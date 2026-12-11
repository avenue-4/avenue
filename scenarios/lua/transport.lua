-- scenarios/lua/transport.lua: the shared steps of scenarios/diff/transport_*.lua (the TRANSPORT coverage
-- scenarios). Loaded with use("transport") after use("play"). Every number the scenarios record is read from
-- the game through commands both binaries have (GetOccupantCount, PlaceNetwork's status, the state dump).

TR = { ROAD_Z = 30 }

--- A fresh small tile of `region` (default Timbuktu) with a coal plant at the west edge and the main road
--- along z = 30, no budget guard (the guard's bonds would be a second thing to compare).
function tr_base(region, plant)
  if not play_new_city(region or argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  if plant ~= false then step_lot("coal", 2, 24, 0, "coal") end
  return true
end

--- Network, building and power occupants of a box, as value lines `<tag>.network|building|power`.
function tr_counts(tag, x1, z1, x2, z2)
  if x1 == nil then x1, z1, x2, z2 = 0, 0, 63, 63 end
  value(tag .. ".network", count("Network", x1, z1, x2, z2))
  value(tag .. ".building", count("Building", x1, z1, x2, z2))
  value(tag .. ".power", count({ "PowerPole", "PowerLine" }, x1, z1, x2, z2))
end

--- PlaceNetwork whose status is only recorded (a refusal is an answer of the original, not a failure of the
--- scenario); `frames(2)` after. Returns the status.
function tr_net(kind, x1, z1, x2, z2, tag, drag)
  local t = kind
  if type(kind) == "string" then t = ({ Road = 0, Rail = 1, Highway = 2, Street = 3, Pipe = 4, PowerLine = 5,
    Avenue = 6, Subway = 7, LightRail = 8, Monorail = 9, OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 })[kind] end
  local st = call("PlaceNetwork", t, x1, z1, x2, z2, drag or false)
  value(tag, tostring(st) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  frames(2)
  return st
end

--- PlaceLot of a catalog lot by exemplar-name fragment with its top-left cell at (x, z); only the status and the
--- buildings in the footprint are recorded.
function tr_lot(pat, x, z, facing, tag)
  local lot = lot_named(PLAY.LOTS[pat] or pat)
  if not lot then value(tag, "no catalog lot " .. pat) return nil end
  facing = facing or 0
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  value(tag, tostring(st) .. " " .. lot.name .. " " .. x .. "," .. z .. " " .. w .. "x" .. d)
  frames(2)
  value(tag .. ".buildings", count("Building", x, z, x + w - 1, z + d - 1))
  return st
end

--- `n` simulated months (months:<n> overrides), a snapshot and the network counts after each.
function tr_run(n, tag)
  n = argnum("months", n)
  snapshot(tag .. "0")
  local k = 1
  while k <= n do
    local t = tag .. k
    value("moved." .. t, tostring(advance_month()))
    snapshot(t)
    tr_counts(t)
    k = k + 1
  end
end
