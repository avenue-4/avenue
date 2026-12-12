//! `avenue --mod-run <id> [args…]`: runs one mod's command line with no window and no city, then exits with the
//! mod's answer.
//!
//! The mods boot as the game boots them (the folders of the environment, `AVENUE_MODS` and `AVENUE_MODS_SETTINGS`),
//! the named mod gets `CliCommand` with the arguments, and the background jobs it started are driven until none is
//! left (or [`JOB_WAIT`] passed), each finished job reaching its mod as `JobDone`. Region jobs are packed and
//! published on the way ([`crate::region_job`], regions folder `AVENUE_REGIONS`).
//!
//! The exit code is the number the mod answered when it was called, final once its jobs are done: when the mod
//! answered 0 but a region job it started failed, the code is [`EXIT_JOB_FAILED`]; when its jobs had not finished
//! after the wait, [`EXIT_JOBS_UNFINISHED`]. What each job did is also in the mod's log lines, printed after the run.

use std::io::Write;
use std::time::{Duration, Instant};

use av_mods::site::{self, CliRefusal, RegionJobHost, RegionJobReport};
use avenue_mod_api::region_job::RegionJobOutput;

/// The flag that runs a mod's command line.
pub const FLAG: &str = "--mod-run";

/// No running mod has the id.
pub const EXIT_NOT_RUNNING: i32 = 64;
/// The mod runs but has no command line (does not listen to `CliCommand`).
pub const EXIT_NOT_SUBSCRIBED: i32 = 65;
/// The mod answered nothing for these arguments.
pub const EXIT_DECLINED: i32 = 66;
/// The mod's call failed.
pub const EXIT_FAULTED: i32 = 70;
/// The mod answered 0, but a region job it started failed: nothing was published.
pub const EXIT_JOB_FAILED: i32 = 73;
/// The mod answered 0, but its jobs had not finished after [`JOB_WAIT`].
pub const EXIT_JOBS_UNFINISHED: i32 = 75;
/// The command line itself is wrong (no mod id).
pub const EXIT_USAGE: i32 = 2;

/// The longest the run waits for the mod's jobs after its answer.
pub const JOB_WAIT: Duration = Duration::from_secs(10 * 60);

/// How long the run waits between two looks at jobs that have not answered yet.
const JOB_POLL: Duration = Duration::from_millis(20);

const USAGE: &str = "usage: avenue --mod-run <mod id> [arguments for the mod...]";

/// What a command line asks: `None` when it is not a `--mod-run` line (the flag counts only as the first argument),
/// else the mod id and the arguments for the mod, or why the line is wrong.
#[must_use]
pub fn split(args: &[String]) -> Option<Result<(String, Vec<String>), String>> {
    if args.get(1).map(String::as_str) != Some(FLAG) {
        return None;
    }
    Some(match args.get(2) {
        Some(id) if !id.is_empty() && !id.starts_with('-') => Ok((id.clone(), args[3..].to_vec())),
        _ => Err(USAGE.to_owned()),
    })
}

/// The process's exit code for the mod's answer: the mod's own number, or the code of why there is none.
#[must_use]
pub fn exit_code(answer: Result<i32, CliRefusal>) -> i32 {
    match answer {
        Ok(code) => code,
        Err(CliRefusal::NotRunning) => EXIT_NOT_RUNNING,
        Err(CliRefusal::NotSubscribed) => EXIT_NOT_SUBSCRIBED,
        Err(CliRefusal::Declined) => EXIT_DECLINED,
        Err(CliRefusal::Faulted) => EXIT_FAULTED,
    }
}

/// Why the mod gave no exit code, for the error stream.
#[must_use]
pub fn refusal_reason(id: &str, refusal: CliRefusal) -> String {
    match refusal {
        CliRefusal::NotRunning => format!("no running mod has the id {id:?} (not installed, off, or switched off)"),
        CliRefusal::NotSubscribed => format!("the mod {id:?} has no command line"),
        CliRefusal::Declined => format!("the mod {id:?} answered nothing for these arguments"),
        CliRefusal::Faulted => format!("the mod {id:?} failed while it ran the command (see its log lines)"),
    }
}

/// Runs a `--mod-run` line and gives its exit code; `None` when the line is not one (the game runs). Boots the mods
/// with no window, runs the command ([`run_installed`]) and takes the mods down again.
#[must_use]
pub fn main_from_args(args: &[String]) -> Option<i32> {
    let (id, mod_args) = match split(args)? {
        Ok(line) => line,
        Err(usage) => {
            crate::write_line(&mut std::io::stderr(), format_args!("{usage}"));
            return Some(EXIT_USAGE);
        }
    };
    let _ = crate::mod_boot::boot_with(Vec::new(), av_mods::ModPaths::from_env());
    let code = run_installed(&id, mod_args, JOB_WAIT, &mut std::io::stdout(), &mut std::io::stderr());
    site::uninstall();
    crate::mod_boot::release_engine_hooks();
    Some(code)
}

/// Sends `CliCommand` with `args` to the mod `id` of the installed session, drives the jobs it started until none is
/// left or `wait` passed (region jobs over the game's region folders), prints the mod's log lines to `out` and why it
/// gave no code (or why its jobs did not end well) to `err`, and gives the exit code ([`run_installed_with`]).
pub fn run_installed(id: &str, args: Vec<String>, wait: Duration, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run_installed_with(id, args, wait, &mut crate::region_job::RegionFolders::of_game(), out, err)
}

/// [`run_installed`] with `host` doing the region jobs' file work. The code is the mod's answer ([`exit_code`]), unless
/// the mod answered 0 and one of its region jobs failed ([`EXIT_JOB_FAILED`]) or its jobs did not finish in time
/// ([`EXIT_JOBS_UNFINISHED`]).
pub fn run_installed_with(
    id: &str,
    args: Vec<String>,
    wait: Duration,
    host: &mut dyn RegionJobHost,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let first_line = site::with_mods(|mods| mods.log_lines(id).len()).unwrap_or(0);
    let answer = site::cli_command(id, args);
    let (finished, reports) = pump_jobs(wait, host);
    let lines = site::with_mods(|mods| mods.log_lines(id).into_iter().map(str::to_owned).collect::<Vec<_>>());
    for line in lines.unwrap_or_default().into_iter().skip(first_line) {
        let _ = writeln!(out, "{line}");
    }
    if let Err(refusal) = answer {
        let _ = writeln!(err, "avenue {FLAG}: {}", refusal_reason(id, refusal));
    }
    let mut failed = false;
    for report in reports.iter().filter(|report| report.owner == id) {
        if let RegionJobOutput::Failed { message } = &report.outcome {
            failed = true;
            let _ = writeln!(err, "avenue {FLAG}: the region job for {:?} failed: {message}", report.out);
        }
    }
    if !finished {
        let minutes = wait.as_secs() / 60;
        let _ = writeln!(err, "avenue {FLAG}: the mod's jobs had not finished after {minutes} minutes; they were left");
    }
    match exit_code(answer) {
        0 if failed => EXIT_JOB_FAILED,
        0 if !finished => EXIT_JOBS_UNFINISHED,
        code => code,
    }
}

/// Drives the background jobs until none is queued (`true`) or `wait` passed (`false`): each turn is the region jobs'
/// (packed, published and, with no city open, delivered) and then the simulator's tick, which delivers the other
/// due jobs; with no city open the tick reaches the mods only and no game step runs. The region jobs that ended.
fn pump_jobs(wait: Duration, host: &mut dyn RegionJobHost) -> (bool, Vec<RegionJobReport>) {
    let started = Instant::now();
    let mut reports = Vec::new();
    loop {
        if site::with_mods(|mods| mods.queued_jobs()).unwrap_or(0) == 0 {
            return (true, reports);
        }
        if started.elapsed() >= wait {
            return (false, reports);
        }
        reports.extend(crate::region_job::pump_with(host));
        site::tick(|| avenue_mod_api::TickEvent { date: avenue_mod_api::Date::default(), speed: 1 }, f32::INFINITY);
        if site::with_mods(|mods| mods.queued_jobs()).unwrap_or(0) != 0 {
            std::thread::sleep(JOB_POLL);
        }
    }
}

/// A native mod for the tests of the region screen and the command line: it offers a region button when the region
/// opens, asks a question when the button is pressed, starts a job from its command line, and logs every call.
#[cfg(test)]
pub(crate) mod test_mod {
    use std::path::Path;

    use av_mods::site::{self, Session};
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
    use avenue_mod_api::region_job::{RegionFile, RegionJobInput, RegionJobOutput};
    use avenue_mod_api::wire::{from_bytes, to_bytes};
    use avenue_mod_api::{
        API, CliCommandEvent, Command, ConfirmAnsweredEvent, Hook, Hooks, JobDoneEvent, JobHost, JobKind, NativeMod,
        RegionButtonEvent, RegionCommand, Registrar, SimHost, UiCommand,
    };

    const KIND: JobKind = JobKind(7);

    /// Listens to the region screen, the button, the question, the command line and its jobs.
    #[derive(Default)]
    pub(crate) struct RegionMod;

    impl Hooks for RegionMod {
        fn register(&self, r: &mut dyn Registrar) {
            for hook in [
                Hook::RegionOpened,
                Hook::RegionClosed,
                Hook::RegionButtonPressed,
                Hook::ConfirmAnswered,
                Hook::CliCommand,
                Hook::JobDone,
            ] {
                r.subscribe(hook);
            }
            r.job_kind(KIND);
        }

        fn region_opened(&self, host: &mut dyn SimHost) {
            host.log("region opened");
            let button = UiCommand::RegisterRegionButton { id: "go".into(), label: "Go".into(), enabled: true };
            host.command(Command::Ui(button));
        }

        fn region_closed(&self, host: &mut dyn SimHost) {
            host.log("region closed");
        }

        fn region_button_pressed(&self, host: &mut dyn SimHost, e: &mut RegionButtonEvent) {
            host.log(&format!("pressed {}", e.id));
            host.command(Command::Ui(UiCommand::ShowConfirm { id: "sure".into(), text: "Sure?".into() }));
        }

        fn confirm_answered(&self, host: &mut dyn SimHost, e: &mut ConfirmAnsweredEvent) {
            host.log(&format!("answered {} {}", e.id, e.yes));
        }

        fn cli_command(&self, host: &mut dyn SimHost, e: &CliCommandEvent) -> Option<i32> {
            host.log(&format!("cli {}", e.args.join(" ")));
            match e.args.first().map(String::as_str) {
                Some("job") => {
                    let job = host.spawn_job(KIND, e.args.get(1).map_or(&[][..], |a| a.as_bytes()), 0);
                    (job.0 != 0).then_some(3)
                }
                Some("panic") => panic!("the command panicked"),
                _ => None,
            }
        }

        fn job(&self, _kind: JobKind, host: &mut dyn JobHost) {
            let output: Vec<u8> = host.input().iter().rev().copied().collect();
            host.output(&output);
        }

        fn job_done(&self, host: &mut dyn SimHost, e: &mut JobDoneEvent) {
            host.log(&format!("job done {}", String::from_utf8_lossy(&e.output)));
        }
    }

    /// Hears nothing at all.
    #[derive(Default)]
    pub(crate) struct Deaf;

    impl Hooks for Deaf {
        fn register(&self, _r: &mut dyn Registrar) {}
    }

    fn entry<H: Hooks + Default + 'static>() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
    }

    fn linked<H: Hooks + Default + 'static>(id: &str) -> Linked {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\ncapabilities = \
             [\"ui\"]\n[native]\nbuild = \"test\"\n"
        );
        Linked { locales: &[], manifest: Box::leak(text.into_boxed_str()), entry: entry::<H> }
    }

    /// Installs the native mods (each on and trusted) on this thread's site, over the game's world with no city:
    /// `RegionMod` as `a` and `b`, `Deaf` as `deaf`. Hold [`crate::mod_boot::decide_turn`] while it is installed.
    pub(crate) fn install(dir: &Path) {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        for id in ["a", "b", "deaf"] {
            choices.set_enabled(ModId::new(id).expect("a valid id"), true);
            choices.set_trusted(format!("{id}@1.0.0"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![linked::<RegionMod>("a"), linked::<RegionMod>("b"), linked::<Deaf>("deaf")],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        for id in ["a", "b", "deaf"] {
            assert!(mods.is_running(id), "{id}: {:?}", mods.problems());
        }
        site::install(Session { mods, world: Box::new(crate::mod_world::CityWorld) });
    }

    /// `region <source> <out> <payload>` spawns a region job; the job hands the snapshot's files back with the
    /// payload added (`fail` gives up instead), and `JobDone` logs how it ended.
    #[derive(Default)]
    pub(crate) struct RegionMaker;

    impl Hooks for RegionMaker {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CliCommand);
            r.subscribe(Hook::JobDone);
            r.job_kind(KIND);
        }

        fn cli_command(&self, host: &mut dyn SimHost, e: &CliCommandEvent) -> Option<i32> {
            let arg = |n: usize| e.args.get(n).cloned().unwrap_or_default();
            let payload = arg(3).into_bytes();
            host.command(Command::Region(RegionCommand::SpawnRegionJob {
                kind: KIND,
                source: arg(1),
                out: arg(2),
                payload,
            }));
            Some(0)
        }

        fn job(&self, _kind: JobKind, host: &mut dyn JobHost) {
            let Ok(input) = from_bytes::<RegionJobInput>(host.input()) else { return };
            let output = if input.payload == b"fail" {
                RegionJobOutput::Failed { message: "the maker gave up".to_owned() }
            } else {
                let mut files = input.snapshot.files;
                files.push(RegionFile { path: "made/payload.txt".to_owned(), bytes: input.payload });
                RegionJobOutput::Published { report: format!("{} files", files.len()), files }
            };
            host.output(&to_bytes(&output));
        }

        fn job_done(&self, host: &mut dyn SimHost, e: &mut JobDoneEvent) {
            match from_bytes::<RegionJobOutput>(&e.output) {
                Ok(RegionJobOutput::Published { report, .. }) => host.log(&format!("job done: published {report}")),
                Ok(RegionJobOutput::Failed { message }) => host.log(&format!("job done: failed {message}")),
                Err(error) => host.log(&format!("job done: damaged {error}")),
            }
        }
    }

    /// Installs [`RegionMaker`] as `maker` (with `world-write`), in live play as region jobs need, over the game's
    /// world with no city: the region screen. Hold [`crate::mod_boot::decide_turn`] while it is installed.
    pub(crate) fn install_region_maker(dir: &Path) {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("maker").expect("a valid id"), true);
        choices.set_trusted("maker@1.0.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let manifest = "id = \"maker\"\nname = \"maker\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
                        capabilities = [\"world-write\"]\n[native]\nbuild = \"test\"\n";
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest, entry: entry::<RegionMaker> }],
            build: "test".to_owned(),
            timing: Timing::Play,
            spawn: run_inline(),
        });
        assert!(mods.is_running("maker"), "{:?}", mods.problems());
        site::install(Session { mods, world: Box::new(crate::mod_world::CityWorld) });
    }

    /// The log lines of mod `id` so far.
    pub(crate) fn lines(id: &str) -> Vec<String> {
        site::with_mods(|mods| mods.log_lines(id).into_iter().map(str::to_owned).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(words: &[&str]) -> Vec<String> {
        words.iter().map(|&w| w.to_owned()).collect()
    }

    /// Behaviour: the flag counts only as the first argument and takes the mod id and every argument after it; a line
    /// without an id is a usage mistake. Each refusal has its own exit code, and the mod's own number goes through.
    /// Why: scripts read the documented codes 64/65/66/70; a refusal read as 0 would pass for a success.
    #[test]
    fn cli_exit_codes_follow_the_refusal() {
        assert_eq!(
            split(&line(&["avenue", "--mod-run", "giant_city", "convert", "r1"])),
            Some(Ok(("giant_city".to_owned(), line(&["convert", "r1"]))))
        );
        assert_eq!(split(&line(&["avenue", "--mod-run", "m"])), Some(Ok(("m".to_owned(), Vec::new()))));
        assert_eq!(split(&line(&["avenue", "-w", "--mod-run", "m"])), None, "only as the first argument");
        assert_eq!(split(&line(&["avenue"])), None);
        assert!(matches!(split(&line(&["avenue", "--mod-run"])), Some(Err(_))));
        assert!(matches!(split(&line(&["avenue", "--mod-run", "--help"])), Some(Err(_))));
        assert_eq!(main_from_args(&line(&["avenue", "--mod-run"])), Some(EXIT_USAGE));
        assert_eq!(main_from_args(&line(&["avenue", "-w"])), None);
        assert_eq!(exit_code(Ok(0)), 0);
        assert_eq!(exit_code(Ok(3)), 3);
        assert_eq!(exit_code(Err(CliRefusal::NotRunning)), 64);
        assert_eq!(exit_code(Err(CliRefusal::NotSubscribed)), 65);
        assert_eq!(exit_code(Err(CliRefusal::Declined)), 66);
        assert_eq!(exit_code(Err(CliRefusal::Faulted)), 70);
    }

    /// Behaviour: through the installed session, the named mod alone gets the arguments; its answer is the exit code,
    /// and the job it started has run and reached it as `JobDone` before the run returns, its line printed. A mod
    /// that is not there, one with no command line, one that answers nothing and one that panics each give their
    /// code with the reason on the error stream. Why: the exit code must not be read before the mod's work is
    /// delivered, and must reflect the refusal.
    #[test]
    fn a_mod_command_runs_its_job_to_the_end_before_the_exit_code() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().expect("a temp folder");
        test_mod::install(dir.path());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_installed("a", line(&["job", "abc"]), JOB_WAIT, &mut out, &mut err);
        let a = test_mod::lines("a");
        let b = test_mod::lines("b");
        let printed = String::from_utf8(out).unwrap();
        let mut refusals = Vec::new();
        for (id, args) in
            [("nobody", line(&[])), ("deaf", line(&[])), ("b", line(&["nothing"])), ("b", line(&["panic"]))]
        {
            let mut err = Vec::new();
            let code = run_installed(id, args, JOB_WAIT, &mut Vec::new(), &mut err);
            refusals.push((code, String::from_utf8(err).unwrap()));
        }
        site::uninstall();
        assert_eq!(code, 3);
        assert_eq!(a, ["cli job abc", "job done cba"], "the job ran and was delivered before the run returned");
        assert!(b.is_empty(), "only the named mod is called: {b:?}");
        assert_eq!(printed, "cli job abc\njob done cba\n");
        assert!(err.is_empty(), "{err:?}");
        let codes: Vec<i32> = refusals.iter().map(|(code, _)| *code).collect();
        assert_eq!(codes, [64, 65, 66, 70]);
        assert!(refusals[0].1.contains("no running mod has the id \"nobody\""), "{}", refusals[0].1);
        assert!(refusals[1].1.contains("has no command line"), "{}", refusals[1].1);
        assert!(refusals[2].1.contains("answered nothing"), "{}", refusals[2].1);
        assert!(refusals[3].1.contains("failed while it ran"), "{}", refusals[3].1);
    }

    /// Behaviour: a region job the mod started is packed, run and published before the run returns, its `JobDone`
    /// line printed, and the mod's 0 stands; when the job fails (a missing source, the guest's own failure) the exit
    /// code is [`EXIT_JOB_FAILED`] with the reason on the error stream and nothing is written. Why: a script must not
    /// read "converted" from a conversion that wrote nothing.
    #[test]
    fn a_region_job_ends_before_the_exit_code_and_its_failure_is_the_code() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().expect("a temp folder");
        let regions = dir.path().join("Regions");
        std::fs::create_dir_all(regions.join("Src")).expect("the region is made");
        std::fs::write(regions.join("Src").join("region.ini"), b"ini").expect("written");
        let mut host = crate::region_job::RegionFolders::new(Some(regions.clone()));
        // A fresh session per run: the region group's per-frame quota is counted on the wall clock in live play.
        let mut queued = Vec::new();
        let mut run = |home: &str, args: &[&str]| {
            test_mod::install_region_maker(&dir.path().join(home));
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_installed_with("maker", line(args), JOB_WAIT, &mut host, &mut out, &mut err);
            queued.push(site::with_mods(|mods| mods.queued_jobs()));
            site::uninstall();
            (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
        };
        let published = run("one", &["region", "Src", "Out", "hi"]);
        let missing = run("two", &["region", "Gone", "Lost", "hi"]);
        let given_up = run("three", &["region", "Src", "Never", "fail"]);
        assert_eq!(published.0, 0, "{published:?}");
        assert!(published.1.ends_with("job done: published 2 files\n"), "{published:?}");
        assert!(published.2.is_empty(), "{published:?}");
        assert_eq!(std::fs::read(regions.join("Out").join("made").join("payload.txt")).expect("published"), b"hi");
        assert_eq!(std::fs::read(regions.join("Out").join("region.ini")).expect("published"), b"ini");
        assert_eq!(missing.0, EXIT_JOB_FAILED, "{missing:?}");
        assert!(
            missing.2.contains("the region job for \"Lost\" failed: the region folder \"Gone\" does not exist"),
            "{missing:?}"
        );
        assert_eq!(given_up.0, EXIT_JOB_FAILED, "{given_up:?}");
        assert!(given_up.2.contains("failed: the maker gave up"), "{given_up:?}");
        assert!(!regions.join("Lost").exists() && !regions.join("Never").exists());
        assert_eq!(queued, [Some(0); 3]);
    }
}
