//! av_qa: the QA tool's front ends.
//!
//! ```text
//! av_qa mcp                                       the MCP server on stdio (tool `execute`)
//! av_qa run <file.ts|-> [--session NAME] [--timeout SECONDS]   one script; its answer on stdout
//! av_qa api                                       the API's TypeScript declarations
//! av_qa sessions                                  the running sessions and live games
//! av_qa close NAME                                ends a session or live game
//! ```

use std::io::Read as _;
use std::sync::Arc;
use std::time::Duration;

use av_qa::engine::Engine;
use av_qa::script::Limits;

const USAGE: &str =
    "usage: av-qa mcp | run <file.ts|-> [--session NAME] [--timeout SECONDS] | api | sessions | close NAME";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("av-qa: {e}");
            2
        }
    };
    std::process::exit(code);
}

fn run(args: &[String]) -> Result<i32, String> {
    let engine = Arc::new(Engine::default());
    match args.first().map(String::as_str) {
        Some("mcp") => av_qa::mcp::serve_stdio(engine).map(|()| 0),
        Some("api") => {
            print!("{}", av_qa::api::API_DTS);
            Ok(0)
        }
        Some("sessions") => {
            println!("{}", serde_json::to_string_pretty(&engine.sessions()).unwrap_or_default());
            Ok(0)
        }
        Some("close") => {
            let name = args.get(1).ok_or(USAGE)?;
            let closed = engine.close(name)?;
            println!("{}", if closed { "closed" } else { "not running" });
            Ok(0)
        }
        Some("run") => {
            let mut file = None;
            let mut session = "default".to_string();
            let mut limits = Limits::default();
            let mut rest = args[1..].iter();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--session" => session = rest.next().ok_or(USAGE)?.clone(),
                    "--timeout" => {
                        let s: f64 = rest.next().ok_or(USAGE)?.parse().map_err(|_| "--timeout takes seconds")?;
                        limits.timeout = Duration::from_secs_f64(s.clamp(1.0, 24.0 * 3600.0));
                    }
                    _ if file.is_none() => file = Some(a.clone()),
                    _ => return Err(USAGE.into()),
                }
            }
            let file = file.ok_or(USAGE)?;
            let code = if file == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s).map_err(|e| format!("stdin: {e}"))?;
                s
            } else {
                std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?
            };
            let outcome = engine.execute(&code, &session, &limits);
            println!("{}", outcome.render(limits.max_output));
            Ok(i32::from(!outcome.ok))
        }
        _ => Err(USAGE.into()),
    }
}
