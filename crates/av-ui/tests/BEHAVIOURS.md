# av-ui: behaviours of the original

What each SC4UI class does in the game, read from the original (`tools/sc4ref.py src/dis`), and the
test that pins it. Files: `S` behaviour_simulator.rs, `C` contract_simulator_service.rs, `B`
behaviour_budget.rs; `scenario` is a Lua case of scenarios/ui run on both binaries
(`tools/sc4 suite`). "Not testable yet" says what the facade (av-testkit) or the port lacks. The
frozen fixture tests (oracle_*.rs, the `oracle_tests` modules in src/) cover several rows
bit-exactly; they are named where they are the only cover.

## Simulator (cSC4Simulator, SC4Simulator.cpp)

| Behaviour | Test |
|---|---|
| Init adds the simulator to the framework's system services (GetSystemService 0x46956659 answers it) until Shutdown removes it | C `init_makes_the_simulator_a_system_service_until_shutdown` (B0307) |
| A late HiddenResume after the city closed only counts (nothing posted with +0x120 null) | C `a_hidden_resume_after_the_city_closed_posts_nothing` (B0307) |
| Init hidden-pauses (+0x4c = 1, not posted), listens for 0x26d31ec1 and 0x8bac4b43, SetSimSpeed(0) from speed 3; the city's post-init message unsubscribes and HiddenResume posts 0x4a7fb7e2 (0) | S `init_holds_a_hidden_pause_until_the_city_post_init` |
| Pause/Resume and HiddenPause/HiddenResume count; the message (0xaa7fb7e0 / 0x4a7fb7e2) is posted with 1 on the first and 0 on the last | S `pause_and_resume_post_on_the_first_and_the_last` |
| EmergencyPause pauses and forbids Resume and SetSimSpeed until EmergencyResume; 0x4a7fb807 (1, 0) | S `emergency_pause_blocks_resume_and_speed_changes` |
| SetSimSpeed posts 0x4a7fb7e9 (data1 = speed) only on a change; DoSetSimSpeed takes 0..2 only | S `set_sim_speed_posts_only_on_a_change_in_range` |
| AddAgent enables an agent by flags & (established ? 2 : 1); SetCityEstablished re-evaluates; RemoveAgent(target) leaves every interval | S `agents_follow_the_city_established_mask` |
| Shutdown: date 2000-01-01, speed 3, no agents, no notifications; once only | S `shutdown_resets_the_date_the_speed_and_the_agents` |
| SimulateTimePassage / SimulateAgents / BeginNewInterval / SimulateIdleTime / OnTick: the day, week, month, year messages 0x66956814.. and the per-tick budget of the agents | frozen test `simulator::oracle_tests` (wall-clock timers: not testable through the facade, which has no clock for cRZTimer) |
| Write/Read (version 4; version 3 skips a timer) | frozen test `simulator::oracle_tests`; not testable yet: no memory cIGZOStream in the facade |
| GetSimulationDate command: the fields "year", "month", "day of month", "day of week", "day of year", "number" | scenario (every Lua case reads the date through it: prelude `sim_day`) |
| Cheats "FPS" and "SimDate" (the latter only with debug functionality) | not testable yet: the facade has no cheat code manager |
| GetAnimationTimeDilation by pause / speed / driving mode, from the tunables exemplar 0x6534284a/0xe7e2c2db/0xe9590e52 | not testable yet: needs a vehicle manager fake and the exemplar's dilation property |
| The main panel's speed buttons run the clock after a pause | scenario `ui.speed_buttons` (B0282) |
| In a tutorial city the pause and speed buttons are disabled (the task's button list leaves them out) and a click on them does nothing, in both binaries | scenario `ui.speed_buttons_tutorial` (B0282) |

## Budget windows (cSC4BudgetUIWinProc, cSC4SubBudgetWindow)

| Behaviour | Test |
|---|---|
| A budget row opens the modal department window 0x0423278f (DoSubBudgetWindow -> CreateSubBudgetWindow, DoModalWin) | scenario `ui.budget_department_window` (B0326) |
| The department window builds itself on its cGZWinGen's Init message 0xa2bf8ad0: HiddenPause, the content 0x0423278e, the page (ordinances without any: SetEmptyWindow's frame 0x0423278d) | B `the_department_window_builds_itself_on_its_init_message` (B0058, B0059) |
| on_init of a department group: the income and expense rows, the sliders by funding, the totals | frozen test `sub_budget_window::tests_on_init` |
| initOrdinanceBudget / updateOrdinanceBudget: the ordinance rows, toggles and totals | frozen test `sub_budget_window::tests_init_ordinance_budget`, `tests_update_ordinance_budget` |
| initNeighborBudget / updateNeighborBudget: the deals and their combos | frozen test `sub_budget_window::tests_init_neighbor_budget`, `tests_update_neighbor_budget`, `tests_combo` |
| initIndividualBudget: one building's funding | frozen test `sub_budget_window::tests_individual_budget` |
| The slider of a department sets its funding percentage (value * 0.01); of a building, SetOccupantFundingLevel | not testable yet through the facade: needs a budget simulator with departments (no fake in av-testkit) |
| Esc, or Enter/'s' with bit 4, closes the window (end_dialog 0x42b7c353) | not testable yet: the modal loop of DoModalWin runs only in the game |
| The balance sheet: CalculateValues of funds, income, expenses by type, ordinances, neighbors and groups | frozen test `budget_ui_win_proc` unit tests |
| Taxes window: GetTaxRate * 10 rounded to the spinners, PrintPercentageString | frozen test `budget_ui_win_proc` unit tests |
