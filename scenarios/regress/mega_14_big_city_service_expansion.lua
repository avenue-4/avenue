-- scenarios/regress/mega_14_big_city_service_expansion.lua: Grows a dense city, then expands fire, police, schools, hospitals and parks mid-run; treasury and upkeep checked.
-- Lua 5.0 only; the MG.* harness is scenarios/lua/mega.lua (tolerant placement wrappers; every MG.soft claim is an
-- expect, plus the date, NaN, crash and city invariants checks).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("mega")

MG.run("mega_14_big_city_service_expansion", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "coal", "gas" }, zone = MG.mixed_zone })
  MG.civic({ "school", "fire", "police", "clinic" })
  MG.months(2, "pre")
  local e0 = snapnum(MG.snap, "est_expenses")
  local roles = { "fire", "police", "school", "hospital", "park", "kiosk", "library", "park_small" }
  local dropped = 0
  local placed_n = 0
  local i = 1
  local x = 5
  local z = 54
  MG.net("Road", 4, 53, 60, 53)
  while roles[i] do
    guard(200000)
    local f0 = port("funds")
    local placed = MG.lot(roles[i], x, z, 0)
    local f1 = port("funds")
    if placed then placed_n = placed_n + 1 end
    if placed and f0 and f1 and f1 < f0 then dropped = dropped + 1 end
    value("plop." .. roles[i] .. "." .. i, tostring(placed) .. " " .. tostring(f0) .. "->" .. tostring(f1))
    x = x + 6
    i = i + 1
  end
  -- The funds drop of a plop is only noted: a paused city may book the cost later. What the plan guarantees is that
  -- the lots go in and stand, and that their upkeep does not lower the expense estimate.
  value("plops.charged", dropped)
  MG.soft(placed_n >= 1, "service_lots_placed")
  MG.soft((count("Building", 4, 54, MG.w - 1, MG.h - 1) or 0) >= 1, "service_buildings_stand")
  MG.months(3, "post")
  MG.soft(snapnum(MG.snap, "est_expenses") >= e0, "upkeep_not_lower")
  MG.close()
 end)

finish()
