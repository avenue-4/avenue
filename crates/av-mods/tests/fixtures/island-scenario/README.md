# island-scenario

A ruleset package (`[ruleset]` in `mod.toml`, API 1.3) built on the public SDK only. It pins `economy.demand@1` to
`flat-demand` (a required dependency), so the game refuses to run it unless `flat-demand` owns the slot.

The guest code holds the scenario:

- On `CityOpened`, a city with no scenario record that the region does not list as founded is founded with
  `WorldEditCommand::FoundCity` from the same values as `[ruleset] initial` (`Isle`, 50,000, 2000-01-01; the date is the
  Julian day number the game keeps). The city record `island-scenario/months` (`u32`) marks it founded.
- The calendar: the scenario lasts 120 months; each `Month` adds one to the record.
- The goal `pop10k`: the residential population over 10,000, shown as a progress bar.
- The panel `island_goals` shows the calendar (`Month <n> of 120`) and the goal.

Test: `cargo test -j 4`. Build: `cargo build -j 4 --release --target wasm32-unknown-unknown --target-dir target`.
