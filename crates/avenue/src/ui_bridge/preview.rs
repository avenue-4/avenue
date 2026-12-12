//! `avenue ui preview`: the HTML HUD drawn without the game, for theme authors (`avenue-ui-preview`).

use avenue_ui_preview::cli;

/// Runs `avenue ui ...` when the command line (the program's name first) asks for it and returns the exit code;
/// `None` leaves the command line to the game.
///
/// The Mods tab lists the preview's sample mods; `--mod <dir>` loads that mod's theme.
#[must_use]
pub fn main_from_args(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some("ui") {
        return None;
    }
    Some(match args.get(2).map(String::as_str) {
        Some("preview") => cli::run_subcommand(&args[3..], None),
        Some("--help" | "-h") => {
            crate::write_line(&mut std::io::stdout(), format_args!("{}", cli::USAGE));
            0
        }
        _ => {
            crate::log_line!("{}", cli::USAGE);
            2
        }
    })
}

#[cfg(test)]
mod tests {
    use super::main_from_args;

    fn run(line: &[&str]) -> Option<i32> {
        main_from_args(&line.iter().map(|&a| a.to_owned()).collect::<Vec<_>>())
    }

    /// Everything but `ui` as the first argument belongs to the game.
    #[test]
    fn other_command_lines_stay_with_the_game() {
        assert_eq!(run(&[]), None);
        assert_eq!(run(&["avenue"]), None);
        assert_eq!(run(&["avenue", "--vanilla"]), None);
        assert_eq!(run(&["avenue", "-w", "ui"]), None, "`ui` counts only as the first argument");
        assert_eq!(run(&["ui", "preview"]), None, "the program's name is not a command");
    }

    /// `ui` alone, or with a command that does not exist, is a usage mistake.
    #[test]
    fn ui_without_a_known_command_is_a_usage_mistake() {
        assert_eq!(run(&["avenue", "ui"]), Some(2));
        assert_eq!(run(&["avenue", "ui", "bogus"]), Some(2));
        assert_eq!(run(&["avenue", "ui", "bogus", "--help"]), Some(2));
    }

    #[test]
    fn ui_help_exits_zero() {
        assert_eq!(run(&["avenue", "ui", "--help"]), Some(0));
        assert_eq!(run(&["avenue", "ui", "-h"]), Some(0));
    }

    /// What follows `preview` is the preview's own command line: its help exits 0, its mistakes 2.
    #[test]
    fn preview_reads_the_arguments_after_it() {
        assert_eq!(run(&["avenue", "ui", "preview", "--help"]), Some(0));
        assert_eq!(run(&["avenue", "ui", "preview", "--no-such-flag"]), Some(2));
    }
}
