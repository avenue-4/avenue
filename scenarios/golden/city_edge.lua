-- scenarios/golden/city_edge.lua: the edge of London/Kensington close up, in the original and in
-- the port (tools/sc4golden.py): the terrain's side cliffs (cSTETerrainView3D::DrawSideCliffs
-- 0x10074a0fa) where the ground meets the wall, and the background beyond the city. Paused. The
-- camera goes to a cell near each of the two visible edges (SetViewTarget, what the minimap click
-- does) at the saved zoom and two closer ones. Shots: edge<side>_z<k>.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local SETTLE = 30

local function shot(name)
  frames(SETTLE)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

main(function()
  case("golden.city_edge", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    local w, h = city_size()
    local targets = { { "a", 1, math.floor(h / 2) }, { "b", math.floor(w / 2), h - 2 } }
    for _, t in ipairs(targets) do
      call("SetViewTarget", "cell", t[2], t[3])
      frames(5)
      shot("edge" .. t[1] .. "_z0")
      call("ZoomIn")
      shot("edge" .. t[1] .. "_z1")
      call("ZoomIn")
      shot("edge" .. t[1] .. "_z2")
      call("ZoomOut")
      call("ZoomOut")
      frames(5)
    end
    leave_city()
  end)
end)
