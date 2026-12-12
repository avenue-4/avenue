//! `av_bench`: runs the hot-path micro-benchmarks, writes their JSON report and compares it with a
//! baseline. `--wasm-mods` runs the WASM mod runtime benchmarks instead (and with `--check-budget`
//! fails when the synthetic frame is not under its budget). See `--help`.

use std::io::Write as _;
use std::process::ExitCode;

use av_bench::cli::{self, Options};
use av_bench::harness::measure;
use av_bench::report::{self, Report};
use av_bench::workloads;
use av_bench::workloads::wasm_mods::{self, WasmModsOptions};

fn main() -> ExitCode {
    let parsed = wasm_mods::split_args(std::env::args().skip(1))
        .and_then(|(wasm, rest)| cli::parse(rest).map(|options| (options, wasm)));
    let (options, wasm) = match parsed {
        Ok(o) => o,
        Err(e) => {
            eprintln!("av-bench: {e}");
            return ExitCode::from(2);
        }
    };
    let result = run(&options, &wasm);
    if wasm.enabled {
        wasm_mods::teardown();
    }
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("av-bench: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(options: &Options, wasm: &WasmModsOptions) -> Result<ExitCode, String> {
    if options.help {
        print!("{}\n{}", cli::USAGE, wasm_mods::USAGE);
        return Ok(ExitCode::SUCCESS);
    }
    let suite = if wasm.enabled { wasm_mods::specs() } else { workloads::all() };
    let specs: Vec<_> = suite.into_iter().filter(|s| options.selects(s.name)).collect();
    if options.list {
        for spec in &specs {
            println!("{}", spec.name);
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(path) = &wasm.probe {
        wasm_mods::write_probe(path)?;
        eprintln!("av-bench: wrote {}", path.display());
    }

    // Human-readable output goes to stdout unless stdout carries the JSON report.
    let mut tables: Box<dyn std::io::Write> =
        if options.json_to_stdout() { Box::new(std::io::stderr()) } else { Box::new(std::io::stdout()) };

    let current = if let Some(path) = &options.current {
        read_report(path)?
    } else {
        if specs.is_empty() {
            return Err("no benchmark matches the filters (see --list)".into());
        }
        if cfg!(debug_assertions) {
            eprintln!("av-bench: warning: debug build; run with --release for comparable numbers");
        }
        let mut results = Vec::with_capacity(specs.len());
        for (i, spec) in specs.iter().enumerate() {
            eprintln!("[{}/{}] {}", i + 1, specs.len(), spec.name);
            results.push(measure(spec, &options.config));
        }
        Report::new(options.config, results)
    };
    write!(tables, "{}", current.render_table()).map_err(|e| e.to_string())?;

    if let Some(path) = &options.json {
        let text = current.to_json().to_pretty() + "\n";
        if options.json_to_stdout() {
            print!("{text}");
        } else {
            std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            eprintln!("av-bench: wrote {}", path.display());
        }
    }

    if wasm.enabled && !budget_holds(&current, wasm, &mut tables)? {
        return Ok(ExitCode::from(1));
    }

    let Some(baseline_path) = &options.compare else { return Ok(ExitCode::SUCCESS) };
    let baseline = read_report(baseline_path)?;
    for (what, base, cur) in [
        ("profile", &baseline.profile, &current.profile),
        ("os", &baseline.os, &current.os),
        ("arch", &baseline.arch, &current.arch),
    ] {
        if base != cur {
            eprintln!("av-bench: warning: the baseline {what} is {base}, this run's is {cur}");
        }
    }
    let rows = report::compare(&baseline, &current, options.noise_pct);
    writeln!(tables).map_err(|e| e.to_string())?;
    write!(tables, "{}", report::render_compare(&rows)).map_err(|e| e.to_string())?;

    let Some(limit) = options.fail_above_pct else { return Ok(ExitCode::SUCCESS) };
    let failed = report::failures(&rows, limit);
    if failed.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    for row in failed {
        eprintln!(
            "av-bench: FAIL {} ({:?}{})",
            row.name,
            row.verdict,
            if row.checksum_changed { ", checksum changed" } else { "" }
        );
    }
    Ok(ExitCode::from(1))
}

/// Prints the synthetic frame's p50 against the budget; false only when `--check-budget` was given and the frame is
/// missing from the report or not under the budget.
fn budget_holds(current: &Report, wasm: &WasmModsOptions, tables: &mut dyn std::io::Write) -> Result<bool, String> {
    let verdict = wasm_mods::frame_p50_us(current)
        .ok_or_else(|| format!("{} was not measured (see --filter)", wasm_mods::FRAME))
        .and_then(|p50_us| wasm_mods::check_budget(p50_us, wasm.budget_us).map(|()| p50_us));
    match &verdict {
        Ok(p50_us) => writeln!(
            tables,
            "\nwasm_mods budget: PASS frame p50 {p50_us:.3} us < {:.3} us ({:.3} ms/frame)",
            wasm.budget_us,
            wasm.budget_us / 1000.0
        ),
        Err(why) => writeln!(tables, "\nwasm_mods budget: FAIL {why}"),
    }
    .map_err(|e| e.to_string())?;
    if let (true, Err(why)) = (wasm.check_budget, &verdict) {
        eprintln!("av-bench: FAIL {why}");
        return Ok(false);
    }
    Ok(true)
}

fn read_report(path: &std::path::Path) -> Result<Report, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Report::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use av_bench::harness::{Config, Measurement, Stats};

    use super::*;

    fn report_with_frame(p50_ns: Option<f64>) -> Report {
        let frame = p50_ns.map(|p50| Measurement {
            name: wasm_mods::FRAME.to_owned(),
            ops_per_iter: 1,
            iters_per_sample: 1,
            samples: 1,
            stats: Stats { p50, ..Stats::default() },
            checksum: 0,
            deterministic: true,
        });
        Report::new(Config::QUICK, frame.into_iter().collect())
    }

    fn holds(p50_ns: Option<f64>, check_budget: bool) -> (bool, String) {
        let wasm = WasmModsOptions { enabled: true, check_budget, budget_us: 50.0, probe: None };
        let mut out = Vec::new();
        let ok = budget_holds(&report_with_frame(p50_ns), &wasm, &mut out).expect("the table is written");
        (ok, String::from_utf8(out).expect("utf-8"))
    }

    /// Behaviour: under the budget the line says PASS; over it, it says FAIL and only `--check-budget` turns that
    /// into a failed run; a frame missing from the report fails `--check-budget` too.
    /// Why: the CI gate is the exit status, a plain `--wasm-mods` run only reports.
    #[test]
    fn the_budget_fails_the_run_only_with_check_budget() {
        let (ok, text) = holds(Some(12_000.0), true);
        assert!(ok && text.contains("PASS frame p50 12.000 us < 50.000 us (0.050 ms/frame)"), "{text}");
        let (ok, text) = holds(Some(50_000.0), true);
        assert!(!ok && text.contains("FAIL"), "{text}");
        let (ok, text) = holds(Some(80_000.0), false);
        assert!(ok && text.contains("FAIL"), "{text}");
        let (ok, text) = holds(None, true);
        assert!(!ok && text.contains("was not measured"), "{text}");
        assert!(holds(None, false).0);
    }
}
