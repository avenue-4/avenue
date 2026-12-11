-- scenarios/regress/mega_18_skyline_tax_boom_bust.lua: Dense downtown at 6% tax, 18% bust for 2 months, 7% boom for 3; no NaN or crash.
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

MG.run("mega_18_skyline_tax_boom_bust", function()
  if not MG.city() then return end
  MG.grid({ plants = { "coal", "coal", "gas" }, zone = function(i, j) if i < 4 then return 6 end return 3 end })
  MG.civic()
  step_taxes({ all = 6 }, "low_taxes")
  MG.tax_is(6, "low")
  MG.months(3, "grow")
  local p_peak = MG.pop or 0
  step_taxes({ all = 18 }, "bust_taxes")
  MG.tax_is(18, "bust")
  MG.months(2, "bust")
  local p_bust = MG.pop or 0
  step_taxes({ all = 7 }, "boom_taxes")
  MG.tax_is(7, "boom")
  MG.months(3, "boom")
  value("pop.grown", p_peak)
  value("pop.bust", p_bust)
  value("pop.boom", MG.pop)
  -- Whether the people come back depends on demand the plan does not control; the claims are the rates held through
  -- the phases (checked above) and a real people count at the end.
  MG.soft(not MG.bad(MG.pop) and (MG.pop or 0) >= 0, "population_finite")
  MG.close()
 end)

finish()
