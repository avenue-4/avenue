//! The benchmarked workloads. Each module builds realistic state through the engine's public API
//! and returns [`BenchSpec`]s whose iterations exercise one hot path.

use crate::harness::BenchSpec;

pub mod dbpf;
pub mod frustum_cull;
pub mod occupants;
pub mod sim_grid;
pub mod traffic;
pub mod wasm_mods;

/// Every benchmark of the default, bit-exact suite, in report order. The `--wasm-mods` benchmarks
/// ([`wasm_mods::specs`]) are a separate run and never join it.
pub fn all() -> Vec<BenchSpec> {
    [sim_grid::specs(), traffic::specs(), occupants::specs(), dbpf::specs(), frustum_cull::specs()]
        .into_iter()
        .flatten()
        .collect()
}

/// A cheap deterministic pseudo-random sequence (64-bit LCG, high bits), so workloads spread their
/// data without depending on any engine random source or on the run.
pub(crate) struct Lcg(pub u64);

impl Lcg {
    pub(crate) fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        u32::try_from(self.0 >> 32).unwrap_or(u32::MAX)
    }

    /// A value in `0..n` (`n > 0`).
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.next_u32() % n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: benchmark names are unique and grouped under the five workload prefixes.
    /// Why: the comparison matches baseline and current results by name.
    #[test]
    fn names_are_unique_and_grouped() {
        let specs = all();
        let mut names: Vec<&str> = specs.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), specs.len());
        for prefix in [
            "sim_grid_lookup_and_avg/",
            "traffic_snapshot_route/",
            "occupant_spatial_ops/",
            "dbpf_index_and_read/",
            "retained_frustum_cull/",
        ] {
            assert!(specs.iter().any(|s| s.name.starts_with(prefix)), "no benchmark under {prefix}");
        }
        assert!(specs.iter().all(|s| s.ops_per_iter > 0));
    }

    /// Behaviour: the default suite is exactly the eleven bit-exact workloads of the baseline, in
    /// report order, and none of the `--wasm-mods` benchmarks.
    /// Why: `--compare` against the saved baseline must keep matching all eleven by name and checksum.
    #[test]
    fn the_default_suite_is_the_eleven_baseline_workloads() {
        let names: Vec<&str> = all().iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "sim_grid_lookup_and_avg/cell_lookup_64x64",
                "sim_grid_lookup_and_avg/rect_avg8_64x64",
                "sim_grid_lookup_and_avg/cell_lookup_256x256",
                "sim_grid_lookup_and_avg/rect_avg8_256x256",
                "traffic_snapshot_route/street_grid_64",
                "traffic_snapshot_route/street_grid_128",
                "occupant_spatial_ops/move_2k_of_20k",
                "occupant_spatial_ops/bbox_query_256m_of_20k",
                "dbpf_index_and_read/index_parse_4k",
                "dbpf_index_and_read/lookup_read_1k_of_4k",
                "retained_frustum_cull/draw_frustum_64x64_tiles",
            ]
        );
        assert!(names.iter().all(|n| !n.starts_with("wasm_mods/")));
    }

    /// Behaviour: every workload returns the same checksum when its iteration runs again.
    /// Why: iterations must leave their state as they found it, or later samples measure other work.
    #[test]
    fn every_iteration_is_repeatable() {
        for spec in all() {
            let mut run = (spec.build)();
            let first = run();
            assert_eq!(run(), first, "{} changed its checksum", spec.name);
        }
    }

    /// Behaviour: the generator is deterministic and `below` stays in range.
    /// Why: workload data must be identical on every run and machine.
    #[test]
    fn lcg_is_deterministic() {
        let (mut a, mut b) = (Lcg(7), Lcg(7));
        for _ in 0..100 {
            let v = a.below(10);
            assert_eq!(v, b.below(10));
            assert!(v < 10);
        }
    }
}
