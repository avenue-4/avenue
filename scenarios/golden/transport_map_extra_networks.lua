-- scenarios/golden/transport_map_extra_networks.lua: the transport map (network layout view) of a new small
-- Timbuktu tile with a street, a road, a rail line and a highway, then a dirt road and a power line, under four
-- palette setups (port only: the capture is sc4test.transport_map, crates/av-test/src/transport_map.rs, a hash of
-- the map's vertex buffer, so there are no shots). Paused.
--   vanilla        no extra network, no provider: the map of the unchanged game (the golden of the vanilla map)
--   vanilla_seam   no extra network, a provider registered: the same map, and the provider is never asked
--   unstyled       the dirt road as an extra network, no provider: a network no provider styles is not drawn,
--                  so the map is the vanilla map
--   styled         the dirt road and the power line as extra networks, a fake provider in the real seam gives
--                  them two colours; swapped colours are another map; a network the provider leaves out is hidden,
--                  and a provider that styles neither leaves the vanilla map
-- The vanilla capture uses only what existed before the palette seam, so the same value comes out of the code
-- before it (see the done file of packet 1B evidence).
-- Arguments: those of the prelude, and
--   vanilla:<hash>  overrides the recorded golden of the vanilla map (16 hex digits)
-- Golden recorded 2026-12 on the current code (small Timbuktu tile, street/road/rail/highway + dirt road).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local DIRT, POWER = 11, 7   -- POWER: the second extra network, a subway
local DIRT_MASK, BOTH_MASK = 2048, 2048 + 128
local RED, GREEN = 4294901760, 4278255360        -- 0xffff0000, 0xff00ff00 (ARGB)
local RED_RGBA, GREEN_RGBA = "ff0000ff", "00ff00ff"

local function capture(tag, ...)
  local hash, vertices, colours, calls = sc4test.transport_map(unpack(arg))
  if not expect(hash ~= nil, tag .. ": " .. tostring(vertices)) then return nil end
  value(tag .. ".hash", hash)
  value(tag .. ".vertices", vertices)
  value(tag .. ".colours", colours)
  value(tag .. ".calls", calls)
  return { hash = hash, vertices = vertices, colours = colours, calls = calls }
end

local function has(c, rgba) return string.find(c.colours, rgba, 1, true) ~= nil end

main(function()
  case("golden.transport_map_extra_networks", function()
    if not sc4test or not sc4test.transport_map then return skip("port only: the map is read from the port's view") end
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    step_net("Street", 12, 12, 52, 12, "street")
    step_net("Road", 12, 17, 52, 17, "road")
    step_net("Rail", 12, 33, 52, 33, "rail")
    step_net("Highway", 12, 47, 52, 47, "highway")
    frames(10)

    -- The vanilla map of the core networks, before any extra network is in the city.
    local core = capture("core", "vanilla", 0)
    if not core then return end

    step_net("DirtRoad", 12, 22, 52, 22, "dirt")
    step_net("Subway", 12, 27, 52, 27, "power")
    frames(10)

    -- Vanilla: the extra networks in the city change nothing while the rule draws none, with or without a seam.
    local vanilla = capture("vanilla", "vanilla", 0)
    local seam = capture("vanilla_seam", "vanilla_seam", 0)
    if not (vanilla and seam) then return end
    expect(vanilla.hash == core.hash, "an undrawn extra network changed the vanilla map")
    expect(seam.hash == vanilla.hash, "a registered provider changed the vanilla map")
    expect_eq(seam.calls, 0, "the provider was asked with no extra network")
    local want = argval("vanilla", "f002474e0026ad59")
    if want then expect_eq(vanilla.hash, want, "the vanilla map is not the recorded golden") end

    -- Unstyled: the dirt road, no provider: it is not drawn.
    local unstyled = capture("unstyled", "unstyled", DIRT_MASK)
    if not unstyled then return end
    expect_eq(unstyled.hash, vanilla.hash, "an extra network no provider styles was drawn")
    expect_eq(unstyled.vertices, vanilla.vertices, "an unstyled extra network moved a vertex")
    expect_eq(unstyled.calls, 0, "no provider, yet a call")

    -- Styled: two extra networks in two colours through the seam.
    local styled = capture("styled", "styled", BOTH_MASK, DIRT, GREEN, POWER, RED)
    local swapped = capture("styled_swapped", "styled", BOTH_MASK, DIRT, RED, POWER, GREEN)
    local dirt_only = capture("styled_dirt_only", "styled", BOTH_MASK, DIRT, GREEN)
    local neither = capture("styled_neither", "styled", BOTH_MASK)
    if not (styled and swapped and dirt_only and neither) then return end
    expect_eq(styled.calls, 1, "one provider call per build")
    expect(has(styled, RED_RGBA) and has(styled, GREEN_RGBA), "both colours are drawn: " .. styled.colours)
    expect(styled.hash ~= vanilla.hash, "styled looks like an unstyled map")
    expect(swapped.hash ~= styled.hash, "swapping the two colours changed nothing")
    expect_eq(swapped.vertices, styled.vertices, "swapping colours moved a vertex")
    expect(has(dirt_only, GREEN_RGBA) and not has(dirt_only, RED_RGBA), "the unstyled network is drawn: " .. dirt_only.colours)
    expect(dirt_only.hash ~= styled.hash, "hiding the power line changed nothing")
    expect_eq(neither.calls, 1, "one provider call per build")
    expect_eq(neither.hash, vanilla.hash, "a provider that styles nothing drew an extra network")
    leave_city()
  end)
end)
