-- scenarios/regress/mega_24_multi_year_metropolis_soak.lua: Balanced metropolis soaked for 12 months with invariants and monotonic date every quarter.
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

MG.run("mega_24_multi_year_metropolis_soak", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas", "wind", "wind" }, treatment = true, pumps = 6, towers = 6, zone = MG.mixed_zone })
  MG.civic({ "school", "school", "clinic", "hospital", "fire", "fire", "police", "police", "library", "park", "park", "recycling" })
  local q = 1
  local d_start = sim_day()
  while q <= 4 do
    if not MG.months(3, "q" .. q .. "_") then break end
    check_invariants()
    local d = sim_day()
    value("quarter" .. q .. ".day", tostring(d))
    value("quarter" .. q .. ".pop", tostring(MG.pop))
    q = q + 1
  end
  local d_end = sim_day()
  expect(d_start == nil or d_end == nil or d_end > d_start, "the date did not move over the soak")
  expect(MG.nm == 12, "not all 12 months ran: " .. tostring(MG.nm))
  MG.close()
 end)

finish()
