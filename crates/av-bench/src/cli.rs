//! Command-line options.

use std::path::PathBuf;
use std::time::Duration;

use crate::harness::Config;

pub const USAGE: &str = "\
av-bench: release-mode micro-benchmarks of the engine's hot paths.

USAGE:
    cargo run --release -p av-bench -- [OPTIONS]

OPTIONS:
    --json <PATH>          Write the JSON report to PATH (`-` prints it to stdout; tables then go to stderr)
    --compare <PATH>       Compare the results with the baseline report at PATH
    --current <PATH>       Compare this saved report instead of running the benchmarks (needs --compare)
    --filter <TEXT>        Run only the benchmarks whose name contains TEXT (repeatable: any match)
    --quick                Few, short samples: a smoke run, not a baseline
    --samples <N>          Timed samples per benchmark (default 60)
    --warmup <N>           Untimed warmup iterations (default 10)
    --min-sample-ms <MS>   Minimum duration of one sample (default 5)
    --noise <PCT>          Changes within PCT percent count as unchanged in the verdict (default 5)
    --fail-above <PCT>     Exit with status 1 when a benchmark is more than PCT percent slower than the
                           baseline, is missing, or changed its checksum
    --list                 List the benchmark names and exit
    -h, --help             Show this help
";

/// What the command line asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub json: Option<PathBuf>,
    pub compare: Option<PathBuf>,
    pub current: Option<PathBuf>,
    pub filters: Vec<String>,
    pub config: Config,
    pub noise_pct: f64,
    pub fail_above_pct: Option<f64>,
    pub list: bool,
    pub help: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            json: None,
            compare: None,
            current: None,
            filters: Vec::new(),
            config: Config::STANDARD,
            noise_pct: 5.0,
            fail_above_pct: None,
            list: false,
            help: false,
        }
    }
}

impl Options {
    /// Whether the JSON report goes to stdout, which moves the human-readable tables to stderr.
    pub fn json_to_stdout(&self) -> bool {
        self.json.as_deref().is_some_and(|p| p.as_os_str() == "-")
    }

    /// Whether the benchmark `name` is selected by the filters (no filter selects everything).
    pub fn selects(&self, name: &str) -> bool {
        self.filters.is_empty() || self.filters.iter().any(|f| name.contains(f.as_str()))
    }
}

/// Parses the arguments after the program name. `--quick` sets the quick defaults first, so the
/// explicit sample options override it whatever their order.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let args: Vec<String> = args.into_iter().collect();
    let mut o = Options::default();
    if args.iter().any(|a| a == "--quick") {
        o.config = Config::QUICK;
    }
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--json" => o.json = Some(value("--json")?.into()),
            "--compare" => o.compare = Some(value("--compare")?.into()),
            "--current" => o.current = Some(value("--current")?.into()),
            "--filter" => o.filters.push(value("--filter")?),
            "--quick" => {}
            "--samples" => o.config.samples = number(&value("--samples")?, "--samples")?,
            "--warmup" => o.config.warmup_iters = number(&value("--warmup")?, "--warmup")?,
            "--min-sample-ms" => {
                o.config.min_sample_time =
                    Duration::from_millis(number(&value("--min-sample-ms")?, "--min-sample-ms")?);
            }
            "--noise" => o.noise_pct = percent(&value("--noise")?, "--noise")?,
            "--fail-above" => o.fail_above_pct = Some(percent(&value("--fail-above")?, "--fail-above")?),
            "--list" => o.list = true,
            "-h" | "--help" => o.help = true,
            other => return Err(format!("unknown argument {other:?} (see --help)")),
        }
    }
    if o.current.is_some() && o.compare.is_none() {
        return Err("--current needs --compare".into());
    }
    if o.config.samples == 0 {
        return Err("--samples must be at least 1".into());
    }
    Ok(o)
}

fn number<T: std::str::FromStr>(text: &str, name: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("{name}: {text:?} is not a whole number"))
}

fn percent(text: &str, name: &str) -> Result<f64, String> {
    match text.trim_end_matches('%').parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => Ok(v),
        _ => Err(format!("{name}: {text:?} is not a non-negative percentage")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Behaviour: no arguments run every benchmark with the standard settings and write no file.
    /// Why: a plain run must be a valid baseline measurement.
    #[test]
    fn defaults_are_a_full_standard_run() {
        let o = parse(args(&[])).unwrap();
        assert_eq!(o, Options::default());
        assert!(o.selects("anything"));
        assert!(!o.json_to_stdout());
    }

    /// Behaviour: the documented baseline and comparison command lines parse to their paths.
    /// Why: the wave workflow runs exactly these commands.
    #[test]
    fn baseline_and_compare_command_lines() {
        let o = parse(args(&["--json", "/tmp/base.json"])).unwrap();
        assert_eq!(o.json, Some(PathBuf::from("/tmp/base.json")));
        let o = parse(args(&["--compare", "a.json", "--json", "-", "--fail-above", "3%"])).unwrap();
        assert_eq!(o.compare, Some(PathBuf::from("a.json")));
        assert!(o.json_to_stdout());
        assert_eq!(o.fail_above_pct, Some(3.0));
        let o = parse(args(&["--compare", "a.json", "--current", "b.json"])).unwrap();
        assert_eq!(o.current, Some(PathBuf::from("b.json")));
    }

    /// Behaviour: `--quick` lowers the defaults, and explicit sample options win in any order.
    /// Why: a quick smoke run may still pin one setting.
    #[test]
    fn quick_then_explicit_settings() {
        let o = parse(args(&["--samples", "3", "--quick", "--min-sample-ms", "2"])).unwrap();
        assert_eq!(o.config.samples, 3);
        assert_eq!(o.config.warmup_iters, Config::QUICK.warmup_iters);
        assert_eq!(o.config.min_sample_time, Duration::from_millis(2));
    }

    /// Behaviour: filters select by substring and several filters select their union.
    /// Why: one workload or a few variants can be rerun without the rest.
    #[test]
    fn filters_select_by_substring() {
        let o = parse(args(&["--filter", "traffic", "--filter", "64x64"])).unwrap();
        assert!(o.selects("traffic_snapshot_route/street_grid_64"));
        assert!(o.selects("sim_grid_lookup_and_avg/cell_lookup_64x64"));
        assert!(!o.selects("dbpf_index_and_read/index_parse_4k"));
    }

    /// Behaviour: unknown flags, missing values, bad numbers and `--current` alone are errors.
    /// Why: a typo must not silently run the wrong measurement.
    #[test]
    fn bad_command_lines_are_rejected() {
        for bad in [
            &["--frobnicate"][..],
            &["--json"],
            &["--samples", "many"],
            &["--samples", "0"],
            &["--noise", "-1"],
            &["--current", "b.json"],
        ] {
            assert!(parse(args(bad)).is_err(), "accepted {bad:?}");
        }
    }
}
