//! The script runtime: a short TypeScript program, its types stripped by oxc, runs in a `QuickJS` context that has
//! only the language and the API objects. No file system, network, processes, timers, `require` or `import`. The
//! program's `console.log` lines are captured, its answer is the value it returns (or the value of its last
//! expression statement), and an error names the script line it came from.
//!
//! The API objects are plain JavaScript (the prelude, crate `api`) over three native functions: `__call(op, json)`
//! hands one operation to the engine and returns its JSON answer, `__log(text)` keeps a console line and
//! `__settle(ok, text, stack)` takes the program's outcome.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use oxc_allocator::Allocator;
use oxc_ast::ast::Statement;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use oxc_transformer::{TransformOptions, Transformer};
use rquickjs::context::EvalOptions;
use rquickjs::{Context, Ctx, Exception, Function, Promise, Runtime};
use serde_json::Value;

/// The file name the script's frames carry in a stack.
const SCRIPT_FILE: &str = "script.ts";
const PRELUDE_FILE: &str = "qa-prelude.js";

/// How long and how big a script may get.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Wall time for the whole script. A game operation in progress is not cut; the script stops at its next step.
    pub timeout: Duration,
    /// Characters of console lines plus answer; the rest is cut with a notice.
    pub max_output: usize,
    /// The `QuickJS` heap.
    pub memory_bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { timeout: Duration::from_secs(600), max_output: 90_000, memory_bytes: 256 << 20 }
    }
}

/// What a script did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub logs: Vec<String>,
    /// The answer (ok) or the error with its script line (not ok).
    pub answer: String,
}

impl Outcome {
    fn failed(logs: Vec<String>, answer: impl Into<String>) -> Outcome {
        Outcome { ok: false, logs, answer: answer.into() }
    }

    /// The text a caller reads: the console lines, a blank line, then the answer; cut at `max` characters.
    pub fn render(&self, max: usize) -> String {
        let mut text = String::new();
        for line in &self.logs {
            text.push_str(line);
            text.push('\n');
        }
        if !self.logs.is_empty() && !self.answer.is_empty() {
            text.push('\n');
        }
        text.push_str(&self.answer);
        if self.logs.is_empty() && self.answer.is_empty() {
            text.push_str(if self.ok { "(no answer: the script returned nothing)" } else { "(failed)" });
        }
        cut(&text, max)
    }
}

/// `text` cut to `max` characters with a notice of how much was left out.
pub fn cut(text: &str, max: usize) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    format!(
        "{kept}\n... [output cut: {} of {total} characters left out; return less, or filter in the script]",
        total - max
    )
}

/// The script with its types stripped, and for each line of it the script line it came from.
#[derive(Clone, Debug)]
pub struct Stripped {
    pub js: String,
    /// `lines[i]` is the 1-based source line of generated line `i` (0-based).
    lines: Vec<u32>,
}

impl Stripped {
    /// The source line of a 1-based generated line; none past the script (the wrapper around it).
    pub fn source_line(&self, generated: u32) -> Option<u32> {
        let i = usize::try_from(generated.checked_sub(1)?).ok()?;
        self.lines.get(i).copied()
    }
}

/// 1-based line and column of a byte offset.
fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

fn source_line_text(source: &str, line: usize) -> &str {
    source.lines().nth(line.saturating_sub(1)).unwrap_or("").trim()
}

fn located(source: &str, offset: usize, message: &str) -> String {
    let (line, col) = line_col(source, offset);
    format!("line {line}:{col}: {message}\n  {}", source_line_text(source, line))
}

/// Strips the TypeScript types and makes the program's last expression statement its answer (`return (expr);`).
/// Refuses `import` and `export`: the API objects are globals.
pub fn strip_types(source: &str) -> Result<Stripped, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::ts().with_module(true);
    let options = ParseOptions { allow_return_outside_function: true, ..ParseOptions::default() };
    let first = Parser::new(&allocator, source, source_type).with_options(options).parse();
    if let Some(e) = first.diagnostics.errors().next() {
        let offset = e.labels.first().map_or(0, |l| l.offset() as usize);
        return Err(format!("TypeScript syntax error at {}", located(source, offset, &e.message)));
    }
    for statement in &first.program.body {
        if statement.is_module_declaration() {
            let offset = statement.span().start as usize;
            return Err(format!(
                "not available at {}",
                located(source, offset, "import/export: there are no modules; qa, game and ids are globals")
            ));
        }
    }
    let answer = match first.program.body.last() {
        Some(Statement::ExpressionStatement(s)) => {
            Some((s.expression.span().start as usize, s.expression.span().end as usize, s.span.end as usize))
        }
        _ => None,
    };
    // Same lines as the source: the answer's `return (` and `);` go on the expression's own lines.
    let text = match answer {
        Some((start, end, stmt_end)) => {
            format!("{}return ({});{}", &source[..start], &source[start..end], &source[stmt_end..])
        }
        None => source.to_string(),
    };
    let parsed = Parser::new(&allocator, &text, source_type).with_options(options).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        let offset = e.labels.first().map_or(0, |l| l.offset() as usize);
        return Err(format!("TypeScript syntax error at {}", located(&text, offset, &e.message)));
    }
    let mut program = parsed.program;
    let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
    let transformed = Transformer::new(&allocator, Path::new(SCRIPT_FILE), &TransformOptions::default())
        .build_with_scoping(scoping, &mut program);
    if let Some(e) = transformed.diagnostics.errors().next() {
        let offset = e.labels.first().map_or(0, |l| l.offset() as usize);
        return Err(format!("TypeScript error at {}", located(&text, offset, &e.message)));
    }
    let out = Codegen::new()
        .with_options(CodegenOptions { source_map_path: Some(PathBuf::from(SCRIPT_FILE)), ..CodegenOptions::default() })
        .build(&program);
    let count = out.code.lines().count().max(1);
    let mut lines: Vec<Option<u32>> = vec![None; count];
    if let Some(map) = &out.map {
        for token in map.get_tokens() {
            let dst = token.get_dst_line() as usize;
            if dst < count && lines[dst].is_none() {
                lines[dst] = Some(token.get_src_line() + 1);
            }
        }
    }
    let mut last = 1;
    let lines = lines
        .into_iter()
        .map(|l| {
            last = l.unwrap_or(last);
            last
        })
        .collect();
    Ok(Stripped { js: out.code, lines })
}

/// The engine side of `__call`: one operation and its JSON arguments in, its JSON answer or an error out.
pub type CallFn = Box<dyn FnMut(&str, Value) -> Result<Value, String>>;

/// Runs `source` (TypeScript) after `prelude` (JavaScript that defines the API objects over `__call`).
pub fn run(source: &str, prelude: &str, call: CallFn, limits: &Limits) -> Outcome {
    let stripped = match strip_types(source) {
        Ok(s) => s,
        Err(e) => return Outcome::failed(Vec::new(), e),
    };
    match run_js(&stripped, source, prelude, call, limits) {
        Ok(outcome) => outcome,
        Err(e) => Outcome::failed(Vec::new(), format!("the script runtime failed: {e}")),
    }
}

/// Shared between the native functions and the driver.
#[derive(Default)]
struct State {
    logs: Vec<String>,
    log_chars: usize,
    logs_cut: bool,
    settled: Option<(bool, String, String)>,
}

fn run_js(
    stripped: &Stripped,
    source: &str,
    prelude: &str,
    call: CallFn,
    limits: &Limits,
) -> rquickjs::Result<Outcome> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(limits.memory_bytes);
    runtime.set_max_stack_size(4 << 20);
    let deadline = Instant::now() + limits.timeout;
    let timed_out = Rc::new(Cell::new(false));
    let flag = timed_out.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let late = Instant::now() >= deadline;
        if late {
            flag.set(true);
        }
        late
    })));
    let context = Context::full(&runtime)?;
    let state = Rc::new(RefCell::new(State::default()));
    let call = Rc::new(RefCell::new(call));
    let max_output = limits.max_output;
    let outcome = context.with(|ctx| -> rquickjs::Result<Outcome> {
        install_natives(&ctx, &state, &call, max_output)?;
        let mut options = EvalOptions::default();
        options.strict = false;
        options.filename = Some(PRELUDE_FILE.into());
        if let Err(e) = ctx.eval_with_options::<(), _>(prelude, options) {
            return Ok(Outcome::failed(Vec::new(), format!("the API prelude failed: {}", js_error(&ctx, &e))));
        }
        let wrapped = format!("(async () => {{\n{}\n}})().then((v) => __done(v), (e) => __fail(e));", stripped.js);
        let mut options = EvalOptions::default();
        options.strict = true;
        options.backtrace_barrier = true;
        options.filename = Some(SCRIPT_FILE.into());
        let promise = ctx.eval_with_options::<Promise, _>(wrapped, options);
        let finished = promise.and_then(|p| p.finish::<rquickjs::Value>());
        let mut st = state.borrow_mut();
        let logs = std::mem::take(&mut st.logs);
        if timed_out.get() {
            return Ok(Outcome::failed(
                logs,
                format!("the script ran past its time limit ({} s) and was stopped", limits.timeout.as_secs()),
            ));
        }
        if let Some((ok, text, stack)) = st.settled.take() {
            if ok {
                return Ok(Outcome { ok, logs, answer: text });
            }
            return Ok(Outcome::failed(logs, describe_error(&text, &stack, stripped, source)));
        }
        let why = match finished {
            Err(rquickjs::Error::WouldBlock) => {
                "the script never finished: it awaits something that never settles (there are no timers)".to_string()
            }
            Err(e) => js_error(&ctx, &e),
            Ok(_) => "the script ended without an answer".to_string(),
        };
        Ok(Outcome::failed(logs, why))
    })?;
    Ok(outcome)
}

fn install_natives(
    ctx: &Ctx<'_>,
    state: &Rc<RefCell<State>>,
    call: &Rc<RefCell<CallFn>>,
    max_output: usize,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    let call = call.clone();
    globals.set(
        "__call",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, op: String, args: String| -> rquickjs::Result<String> {
            let args: Value = serde_json::from_str(&args).unwrap_or(Value::Null);
            let answer = (call.borrow_mut())(&op, args);
            match answer {
                Ok(v) => Ok(v.to_string()),
                Err(e) => Err(Exception::throw_message(&ctx, &e)),
            }
        })?,
    )?;
    let logs = state.clone();
    globals.set(
        "__log",
        Function::new(ctx.clone(), move |text: String| {
            let mut st = logs.borrow_mut();
            if st.logs_cut {
                return;
            }
            st.log_chars += text.chars().count() + 1;
            if st.log_chars > max_output {
                st.logs_cut = true;
                st.logs.push("... [console output cut: over the output limit]".into());
            } else {
                st.logs.push(text);
            }
        })?,
    )?;
    let settle = state.clone();
    globals.set(
        "__settle",
        Function::new(ctx.clone(), move |ok: bool, text: String, stack: String| {
            settle.borrow_mut().settled = Some((ok, text, stack));
        })?,
    )?;
    Ok(())
}

/// The message of a caught `QuickJS` error.
fn js_error(ctx: &Ctx<'_>, e: &rquickjs::Error) -> String {
    if !matches!(e, rquickjs::Error::Exception) {
        return e.to_string();
    }
    let caught = ctx.catch();
    if let Some(ex) = caught.as_exception() {
        let message = ex.message().unwrap_or_default();
        let stack = ex.stack().unwrap_or_default();
        return format!("{message}\n{stack}").trim().to_string();
    }
    caught.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| format!("{caught:?}"))
}

/// The error with the script lines of its stack frames.
fn describe_error(text: &str, stack: &str, stripped: &Stripped, source: &str) -> String {
    let mut out = text.to_string();
    let mut first = true;
    for frame in stack.lines() {
        let Some(at) = frame.find(SCRIPT_FILE) else { continue };
        let rest = &frame[at + SCRIPT_FILE.len()..];
        let digits: String = rest.trim_start_matches(':').chars().take_while(char::is_ascii_digit).collect();
        let Ok(generated) = digits.parse::<u32>() else { continue };
        // The wrapper adds one line before the script.
        let Some(line) = generated.checked_sub(1).and_then(|g| stripped.source_line(g)) else { continue };
        let function = frame.trim().trim_start_matches("at ").split(" (").next().unwrap_or("").trim();
        let function = if function.is_empty() || function == "<anonymous>" || function.contains(SCRIPT_FILE) {
            String::new()
        } else {
            format!(" (in {function})")
        };
        if first {
            let _ = write!(out, "\n  at script line {line}{function}: {}", source_line_text(source, line as usize));
            first = false;
        } else {
            let _ = write!(out, "\n  called from script line {line}{function}");
        }
    }
    out
}

#[cfg(test)]
mod tests;
