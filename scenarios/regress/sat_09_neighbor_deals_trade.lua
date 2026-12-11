-- scenarios/regress/sat_09_neighbor_deals_trade.lua: a neighbour deal is proposed, left unsigned, then signed, and the
-- monthly treasury follows it.
--   power_deal_proposed_and_signed: two neighbouring towns of the same region (A with a coal plant, a road and a
--     power line onto its east edge; B with the matching road and power line and their neighbour connections). Town A
--     is reopened: the connections are there, no deal exists, and the month's income is only taxes. The neighbour
--     window proposes the power sale and its first proposition is picked: one deal is signed, A earns from it every
--     month, and the month's income is taxes plus the deal.
-- Behaviour: no deal exists before the neighbour window proposes one. A signed power sale (an amount of a tenth of
--   the largest possible, truncated) yields a fixed monthly income for the seller and no expense, and that income
--   shows up in the month's income on top of the taxes.
-- Why: the pair, the towns and the order of the steps are those of diff/b0547_neighbor_deals.lua, whose neighbour state
--   the original game produced twice (evidence/original-neighbors/run1.neighbors.txt and run2.neighbors.txt: after
--   the reopen 1 connected city, 2 connections, 0 deals, income 0 and expense 0; one proposition; after the pick 1
--   deal, income 4, expense 0, amount 100) and whose snapshots it recorded (evidence/original-snapshots/
--   b0547.neighbor_deals.txt: month income equals tax income before the pick; afterwards 2 to 3 more than the tax
--   income in every month, with a deal worth 4).
-- Port only (the neighbour probes and the dump are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_09
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The probes append their lines to this file (next to the result file).
local OUT = argval("nbout", nil)
if not OUT then OUT = SC4L.result_path .. ".neighbors.txt" end

-- The neighbour state of the open city: connected cities, connections, deals, monthly deal income and expense.
local function nb_state(tag)
  local r = port("tie_neighbors", OUT, tag)
  value("nb." .. tag, tostring(r))
  if type(r) ~= "string" then
    fail_at(2, "tie_neighbors " .. tag .. " answered " .. tostring(r))
    return nil
  end
  local _, _, cty, con, deals, inc, exp =
    string.find(r, "connected=(%-?%d+) conns=(%-?%d+) deals=(%-?%d+) income=(%-?%d+) expense=(%-?%d+)")
  if not cty then
    fail_at(2, "tie_neighbors " .. tag .. " answered an unreadable line: " .. r)
    return nil
  end
  return { connected = tonumber(cty), conns = tonumber(con), deals = tonumber(deals), income = tonumber(inc),
    expense = tonumber(exp) }
end

-- tie_create_connection's answer without its first part (an undefined byte in the original): "has=1" or "has=0".
local function connection(t, x, z, side)
  local r = port("tie_create_connection", t, x, z, side)
  if r == nil then return nil end
  local s = string.gsub(r, "^create=%S+ ", "")
  return s
end

-- Founds the next unfounded tile of the region under `name` (the neighbour tiles come in a fixed order).
local function found_next(name)
  if not new_city("small") then return false end
  call("SimSpeedPause")
  call("SetCityName", name)
  if call("SetCityEstablished", true) ~= 0 then return false end
  call("SetPopupModalDialogsEnabled", true)
  frames(60)
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  return true
end

-- One month and its snapshot; the difference between the month's income and the tax income is what is not tax: the
-- neighbour deals' income.
local function month_gap(tag)
  if not advance_month() then
    fail_at(1, "the date did not move in " .. tag)
    return nil
  end
  local s = snapshot(tag)
  if not s then return nil end
  local gap = snapnum(s, "month_income") - snapnum(s, "tax_income")
  value(tag .. ".gap", gap)
  return gap
end

-- The answer string of tie_deals_accept: field `key` as a number.
local function field(r, key)
  if type(r) ~= "string" then return nil end
  local _, _, v = string.find(r, key .. "=(%-?%d+)")
  return tonumber(v)
end

main(function()
  case("regress.sat_09_neighbor_deals_trade.power_deal_proposed_and_signed", function()
    if not port_has("tie_neighbors") or not port_has("dump") then
      return skip("port only: the neighbour state and the dump are read through the test kernel")
    end
    if SC4L.result_path == nil then return skip("no result path for the probe file") end
    if os.remove then os.remove(OUT) end

    -- Town A: the exporting town.
    if not play_new_city("Timbuktu", "small") then return end
    call("SetCityName", "NeighA")
    port("deposit", 1000000)
    local a0 = nb_state("A.found")
    if a0 then
      expect_eq(a0.deals, 0, "deals of a town that has just been founded")
      expect_eq(a0.connected, 0, "connected cities of a town that has just been founded")
    end
    step_lot("coal", 52, 20, 0, "A.coal")
    step_net("Road", 30, 32, 63, 32, "A.road")
    step_net("PowerLine", 53, 24, 53, 36, "A.pline")
    step_net("PowerLine", 54, 36, 63, 36, "A.pline_edge")
    step_zone(1, 30, 33, 52, 38, "A.res")
    step_zone(8, 30, 26, 52, 31, "A.ind")
    advance_month()
    advance_month()
    expect_eq(call("SaveCity"), 0, "SaveCity of town A")
    frames(5)
    if not leave_city() then return end

    -- The filler tile, so that the next tile founded is town A's eastern neighbour.
    if not found_next("NeighFill") then return end
    expect_eq(call("SaveCity"), 0, "SaveCity of the filler tile")
    frames(5)
    if not leave_city() then return end

    -- Town B: the road and the power line reach its west border, and the connections are made as the network tool does
    -- once the player agrees to the neighbour dialog.
    if not found_next("NeighB") then return end
    port("deposit", 1000000)
    step_net("Road", 0, 32, 25, 32, "B.road")
    expect_eq(connection(2, -1, 32, 0), "has=1", "the road connection of town B")
    local b1 = nb_state("B.after_road")
    if b1 then
      expect_eq(b1.conns, 1, "connections of town B after the road")
      expect_eq(b1.connected, 1, "connected cities of town B after the road")
    end
    step_net("PowerLine", 0, 36, 10, 36, "B.pline")
    expect_eq(connection(4, -1, 36, 0), "has=1", "the power connection of town B")
    local b2 = nb_state("B.after_power")
    if b2 then
      expect_eq(b2.conns, 2, "connections of town B after the power line")
      expect_eq(b2.deals, 0, "deals of town B (it sells nothing)")
    end
    step_zone(1, 5, 33, 25, 40, "B.res")
    step_lot("tower", 26, 30, 0, "B.tower")
    advance_month()
    expect_eq(call("SaveCity"), 0, "SaveCity of town B")
    frames(5)
    if not leave_city() then return end

    -- Town A again: the edge reconciliation on load makes its half of the two connections.
    if not play_open_city("Timbuktu", "NeighA") then return end
    local re = nb_state("A.reopen")
    if re then
      expect_eq(re.connected, 1, "connected cities of town A after the reopen")
      expect_eq(re.conns, 2, "connections of town A after the reopen")
      expect_eq(re.deals, 0, "deals of town A before any proposition")
      expect_eq(re.income, 0, "deal income of town A before any proposition")
      expect_eq(re.expense, 0, "deal expense of town A before any proposition")
    end
    local s0 = snapshot("m00")
    expect_eq(snapnum(s0, "month_income"), snapnum(s0, "tax_income"), "the first month's income is only taxes")

    -- The neighbour window opens and its first proposition is picked, right after the reopen as in the original's run.
    -- (No "closed without a pick" step: ProposeDeals files its propositions in the deal list, and only the window's
    -- own close, which the probe does not model, takes an unpicked one away again.)
    local acc = port("tie_deals_accept", OUT, "A.accept", 1, 1)
    value("A.accept", tostring(acc))
    expect_eq(field(acc, "propositions"), 1, "propositions of the neighbour window: " .. tostring(acc))
    expect_eq(field(acc, "accepted"), 1, "the first proposition was not signed: " .. tostring(acc))
    expect_eq(field(acc, "inc"), 100, "the signed deal's increment")
    expect_eq(field(acc, "amount"), 100, "the signed deal's amount")
    local an = nb_state("A.after_accept")
    if an then
      expect_eq(an.deals, 1, "deals after the pick")
      expect_eq(an.income, 4, "monthly deal income after the pick")
      expect_eq(an.expense, 0, "monthly deal expense after the pick")
    end

    -- The month closes: the income beyond the taxes is the deal's.
    local k = 1
    while k <= 4 do
      local gap = month_gap("m" .. k)
      if gap then
        expect(gap >= 1 and gap <= 4, "income beyond taxes in month " .. k .. " with a deal worth 4: " .. gap)
      end
      local nm = nb_state("A.m" .. k)
      if nm then
        expect_eq(nm.deals, 1, "deals in month " .. k)
        expect_eq(nm.income, 4, "monthly deal income in month " .. k)
        expect_eq(nm.expense, 0, "monthly deal expense in month " .. k)
      end
      k = k + 1
    end
    leave_city()
  end)
end)
