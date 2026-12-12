# flat-demand

A guest replacing `economy.demand@1` with a linear tax curve. No ledger, no state.

Per block (all values milli fixed point, `i64` math, division truncates toward zero):

    tax_modifier_milli     = clamp(1000 - K * (tax_avg_milli - neutral_floor_milli) / 1000, LO, HI)
    economy_modifier_milli = nation_economy_milli

with K = 500, LO = 200, HI = 2000. Each tax point (1000 milli) above the neutral floor lowers the modifier by 0.5;
below it raises it by 0.5; the result stays within 0.2..2.0, inside the slot's +-10000 range. The economy value is
passed through unchanged (it is the nation's own modifier, so it is already in range). `mod.toml` holds the manifest
fragment (capability `replace-economy-demand`, `deterministic = "run"`, `replaces = "economy.demand@1"`).

Test: `cargo test -j 4`. Build: `cargo build -j 4 --release --target wasm32-unknown-unknown --target-dir target`.
