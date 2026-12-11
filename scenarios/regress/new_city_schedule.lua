-- scenarios/regress/new_city_schedule.lua: B0012. After `LoadCity "" small empty` and the 30
-- settle frames, a new city has run 29 simulator ticks, not 30.
--
-- Behaviour: the script loads the city from cGZLuaScriptServer::OnTick (0x100647486), inside
-- cGZFramework::OnTick (0x10002b7ce). That OnTick ticks a copy of the tick list taken before
-- the first service runs, and cSC4Simulator::Init (0x1001ef894) puts the simulator on the list
-- during the load, so its first OnTick (0x1001f0b22) is in the next frame: 30 script frames see
-- 29 ticks. Measured in the original under crates/oracle/e2e (sc4diff tools family, first item,
-- and a Timbuktu run): the step after the settle frames reads `sim=29 day=2451575`, the load
-- step `sim=0 day=2451547`.
-- Port-only checks (the e2e schedule's, deterministic mode of the test kernel): the step count and
-- the clock reads per step (B0273).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("regress.new_city_schedule", function()
    if not open_region() then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    if not new_city("small") then return end
    SC4L.settle_frames = settle
    local d0 = sim_day()
    value("day_load", d0)
    -- B0273: the virtual clock advances kReadNs per read inside a step, so a step moves time by
    -- how many reads it makes. Reads per frame (port only: sc4test.clock_reads).
    local reads = {}
    reads[0] = port("clock_reads")
    for i = 1, 30 do
      frames(1)
      reads[i] = port("clock_reads")
    end
    local d = sim_day()
    value("day", d)
    if sc4test then
      expect_eq(d0, 2451547, "day right after LoadCity")
      expect_eq(d, 2451575, "day after LoadCity \"\" + 30 frames (original: sim=29)")
      -- The original under the dylib (SC4E2E_TRACE=1, sc4e2e.c trace_step `T <step> reads=`):
      -- 42 reads in the first step after the takeover, then 68 in each. The first resume sees
      -- no step yet (see above), so the deltas start at resume 2.
      expect_eq(reads[1], reads[0], "clock reads in the load frame after LoadCity")
      expect_eq(reads[2] - reads[1], 42, "clock reads in the first sim step")
      for i = 3, 30 do
        if not expect_eq(reads[i] - reads[i - 1], 68, "clock reads in sim step " .. (i - 2)) then break end
      end
    end
    leave_city()
  end)
end)
