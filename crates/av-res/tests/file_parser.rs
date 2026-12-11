//! Checks the Rust port of the token, enum, float and path helpers and the file parser against a recorded reference. The reference harness prints what the original does, the port prints the same, and both outputs are compared with an expected-output file.
//! Error-handling branches never run under the reference harness, because unwinding is not set up there and every throw aborts. The parse-error paths are therefore checked separately by the `catch_paths_follow_the_disassembly` test.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Mutex;

use av_res::res_command_parser::*;
use framework::Object;

/// The port test changes the cwd (the driver does the same in its own process).
static CWD: Mutex<()> = Mutex::new(());

struct Fake {
    base: CommandParser,
    log: Rc<RefCell<String>>,
    ready: bool,
}

impl Fake {
    fn say(&self, s: &str) {
        let _ = writeln!(self.log.borrow_mut(), "  parser {s}");
    }
}

impl Object for Fake {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                self.say("AddRef");
                1
            }
            framework::refcount::Op::Release => {
                self.say("Release");
                1
            }
            framework::refcount::Op::Get => 1,
        }
    }
}

impl CommandParserInterface for Fake {
    fn base(&self) -> &CommandParser {
        &self.base
    }
    fn as_parser(&self) -> &dyn CommandParserInterface {
        self
    }
    fn init(&self) {
        self.say("Init");
    }
    fn shutdown(&self) {
        self.say("Shutdown");
    }
    fn parse_begin(&self) {
        self.say("ParseBegin");
    }
    fn parse_end_success(&self) {
        self.say("ParseEndSuccess");
    }
    fn parse_end(&self) {
        self.say("ParseEnd");
    }
    fn ready_to_parse(&self) -> bool {
        self.say("ReadyToParse");
        self.ready
    }
    fn parse_command(&self, line: &str) -> Result<(), ParseError> {
        self.say(&format!("ParseCommand [{line}]"));
        if line.starts_with("fail") {
            return Err(ParseError::with_code(7, format!("bad {line}")));
        }
        Ok(())
    }
}

fn fake(log: &Rc<RefCell<String>>, ready: bool) -> Rc<dyn CommandParserInterface> {
    Rc::new(Fake { base: CommandParser::new_base(), log: log.clone(), ready })
}

/// `write_files()` of the driver.
fn write_files() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("fp18c-port-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let w = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
    w(
        "main.txt",
        "version 1\n# comment line\ninclude sub/inc.txt\ncmd \"quoted arg\" [br acket]\n\na #< b\nc #> d e\nf #<x#> g\nh\nlast\n",
    );
    w("sub/inc.txt", "inner 1\ninclude deeper.txt\n");
    w("sub/deeper.txt", "deep\n");
    w("bad1.txt", "ok\nfail here\nnot reached\n");
    w("bad2.txt", "include a b\n");
    w("bad3.txt", "x\ninclude missing.txt\n");
    w("bad4.txt", "y\ninclude bad1.txt\n");
    w("bad5.txt", "include [a b\n");
    w("bad6.txt", "z\nsinclude bad2.txt\n");
    w("open.txt", "#< start\nq\nr #> s\n");
    w("bad7.txt", "a\nsinclude nothere.txt\nb\n");
    dir
}

fn in_files<T>(f: impl FnOnce() -> T) -> T {
    let _g = CWD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let old = std::env::current_dir().unwrap();
    let dir = write_files();
    std::env::set_current_dir(&dir).unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::env::set_current_dir(old).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    r.unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// The outer handler in `DoParseFile` closes the file and rethrows a parse error with the same code. Its message is the original message followed by the file name and line number. A failure to open the file is reported with code 2 before this handler is reached.
/// The handler around an include ignores a code 2 error for `sinclude`. Any other error is rethrown as a copy. A code 2 error for `include` becomes a parse error with code 3 and the same message.
/// The handler in `ParseFiles` treats a code 2 error as no failure when bit 0 of the spec is clear, and leaves the error string unchanged. Otherwise it stores the error's message, and bit 0 of the spec decides whether the parse counts as a failure.
/// `ParseEnd` always runs. `ParseEndSuccess` and the "Successfully parsed" message are only produced when there is no failure.
#[test]
fn catch_paths_follow_the_disassembly() {
    in_files(|| {
        let run = |files: &[(&str, u16)]| {
            let log = Rc::new(RefCell::new(String::new()));
            let fp = FileParser::new();
            fp.set_parser(Some(&fake(&log, true)));
            for (f, fl) in files {
                fp.add_input_file_path(f, *fl);
            }
            log.take();
            let r = fp.parse_files();
            (r, fp.error_string(), log.take())
        };
        let (r, e, l) = run(&[("bad1.txt", 1), ("main.txt", 1)]);
        assert!(!r);
        assert_eq!(e, "bad fail here at bad1.txt:2");
        assert!(
            l.contains("ParseCommand [version 1]")
                && !l.contains("ParseEndSuccess")
                && l.ends_with("parser ParseEnd\n")
        );
        let (r, e, _) = run(&[("bad1.txt", 0)]);
        assert!(r);
        assert_eq!(e, "Successfully parsed 0 lines");
        let (r, e, _) = run(&[("missing.txt", 1)]);
        assert!(!r);
        assert_eq!(e, "Couldn't open file 'missing.txt'\n");
        let (r, e, _) = run(&[("missing.txt", 0)]);
        assert!(r);
        assert_eq!(e, "Successfully parsed 0 lines");
        let one = |f: &str| {
            let fp = FileParser::new();
            fp.set_parser(Some(&fake(&Rc::new(RefCell::new(String::new())), true)));
            fp.do_parse_file(f, "./")
        };
        let err = one("bad2.txt").unwrap_err();
        assert_eq!((err.code, err.what()), (1, "\"include\" takes a single argument at bad2.txt:1"));
        let err = one("bad3.txt").unwrap_err();
        assert_eq!((err.code, err.what()), (3, "Couldn't open file './missing.txt'\n at bad3.txt:2"));
        let err = one("bad4.txt").unwrap_err();
        assert_eq!((err.code, err.what()), (7, "bad fail here at bad1.txt:2 at bad4.txt:2"));
        let err = one("bad5.txt").unwrap_err();
        assert_eq!((err.code, err.what()), (6, "Missing end bracket at bad5.txt:1"));
        let err = one("bad6.txt").unwrap_err();
        assert_eq!((err.code, err.what()), (1, "\"include\" takes a single argument at bad2.txt:1 at bad6.txt:2"));
        assert_eq!(one("bad7.txt").unwrap(), 3);
    });
}
