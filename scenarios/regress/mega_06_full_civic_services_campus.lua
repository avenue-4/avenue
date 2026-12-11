-- scenarios/regress/mega_06_full_civic_services_campus.lua: Every civic tier placed at once on a small residential base; budget lines and invariants; 3 months.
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

MG.run("mega_06_full_civic_services_campus", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "gas" }, zone = function(i, j) if i < 3 then return 3 end return nil end })
  local roles = { "school", "larger_elementary", "9-12LargeSchool", "large-high-school", "CityCollege", "University",
    "SmallLibrary", "MainCityLibrary", "ScienceHistoryArtMuseum", "UrgentCareClinic", "LargeMedicalCenter",
    "2engine", "CV3x2_4engine", "DeluxeFireStation", "kiosk", "CV3X2_4car", "36car", "DeluxePrecinct", "Jail" }
  local placed = MG.civic(roles, { z = 40 })
  value("civic.placed", placed)
  -- Not every one of the 19 roles has a lot in the catalog or fits the rows, so the floor is a third of them.
  MG.soft(placed >= 6, "civic_lots_placed")
  snapshot("pre")
  local e0 = snapnum(PLAY.last, "est_expenses")
  MG.months(3, "m")
  if MG.snap then
    MG.soft(snapnum(MG.snap, "est_expenses") >= e0, "expenses_not_lower")
    MG.soft(snapnum(MG.snap, "est_expenses") > 0, "expenses_positive")
  end
  MG.close()
 end)

finish()
