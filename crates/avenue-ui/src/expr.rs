//! The expression language of the templates: pure, total, no side effects.
//!
//! `{{ funds.balance | money }}`, `av-if="mod.zones.length == 0"`, `class:on="speed == s"`,
//! `on:click="call('tool.select', { kind: 'zone', id: z.id })"`.
//!
//! Values are JSON values. A path that does not exist is `null`, never an error: a template written for a newer
//! state schema still renders on an older game. Grammar, lowest precedence first:
//!
//! ```text
//! pipe    := ternary ('|' filter (':' ternary)*)*
//! ternary := or ('?' ternary ':' ternary)?
//! or      := and ('||' and)*          and := eq ('&&' eq)*
//! eq      := cmp (('==' | '!=') cmp)* cmp := add (('<' | '<=' | '>' | '>=') add)*
//! add     := mul (('+' | '-') mul)*   mul := unary (('*' | '/' | '%') unary)*
//! unary   := ('!' | '-') unary | postfix
//! postfix := primary ('.' name | '[' pipe ']' | '(' args ')')*
//! primary := number | 'string' | "string" | true | false | null | name | '(' pipe ')' | '[' args ']' | '{' pairs '}'
//! ```

use std::borrow::Cow;
use std::fmt;
use std::rc::Rc;

use serde_json::{Map, Number, Value};

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Literal(Value),
    /// A name looked up in the scope: a loop variable first, then a key of the state.
    Name(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `value | name: arg, ...`.
    Filter(Box<Expr>, String, Vec<Expr>),
    /// `name(args)`: only meaningful in an event attribute ([`Expr::as_action`]).
    Call(String, Vec<Expr>),
    /// `a; b`: several actions in one event attribute (a call and closing a popup, say).
    Seq(Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Neg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

/// Why an expression did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExprError {
    pub message: String,
    /// Byte offset in the expression.
    pub at: usize,
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at column {})", self.message, self.at + 1)
    }
}

impl std::error::Error for ExprError {}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Name(String),
    Op(&'static str),
    End,
}

const OPS: [&str; 27] = [
    "==", "!=", "<=", ">=", "&&", "||", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "|", ".", ",", "(", ")", "[",
    "]", "{", "}", "=", ";",
];

struct Lexer<'a> {
    src: &'a str,
    at: usize,
}

impl Lexer<'_> {
    fn next(&mut self) -> Result<(Tok, usize), ExprError> {
        let bytes = self.src.as_bytes();
        while self.at < bytes.len() && bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
        let start = self.at;
        let Some(&c) = bytes.get(start) else { return Ok((Tok::End, start)) };
        if c.is_ascii_digit() {
            while self.at < bytes.len() && (bytes[self.at].is_ascii_digit() || bytes[self.at] == b'.') {
                self.at += 1;
            }
            let text = &self.src[start..self.at];
            return text
                .parse::<f64>()
                .map(|n| (Tok::Num(n), start))
                .map_err(|_| ExprError { message: format!("bad number {text:?}"), at: start });
        }
        if c == b'\'' || c == b'"' {
            let mut out = String::new();
            let mut chars = self.src[start + 1..].char_indices();
            while let Some((i, ch)) = chars.next() {
                if ch as u32 == u32::from(c) {
                    self.at = start + 1 + i + 1;
                    return Ok((Tok::Str(out), start));
                }
                if ch == '\\' {
                    match chars.next() {
                        Some((_, 'n')) => out.push('\n'),
                        Some((_, other)) => out.push(other),
                        None => break,
                    }
                } else {
                    out.push(ch);
                }
            }
            return Err(ExprError { message: "unterminated string".into(), at: start });
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            while self.at < bytes.len()
                && (bytes[self.at].is_ascii_alphanumeric() || bytes[self.at] == b'_' || bytes[self.at] == b'$')
            {
                self.at += 1;
            }
            return Ok((Tok::Name(self.src[start..self.at].to_owned()), start));
        }
        for op in OPS {
            if self.src[start..].starts_with(op) {
                self.at += op.len();
                return Ok((Tok::Op(op), start));
            }
        }
        let ch = self.src[start..].chars().next().unwrap_or(' ');
        Err(ExprError { message: format!("unexpected {ch:?}"), at: start })
    }
}

/// The deepest nesting of `!`, `-`, parentheses, brackets, braces and `?:` an expression may have.
pub const MAX_EXPR_DEPTH: usize = 64;
/// The longest expression source, in bytes: a long flat chain (`1+1+1+...`) nests as deep as it is long.
pub const MAX_EXPR_BYTES: usize = 4096;

struct Parser<'a> {
    lexer: Lexer<'a>,
    tok: Tok,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn advance(&mut self) -> Result<(), ExprError> {
        let (tok, at) = self.lexer.next()?;
        self.tok = tok;
        self.at = at;
        Ok(())
    }

    fn eat(&mut self, op: &str) -> Result<bool, ExprError> {
        if matches!(&self.tok, Tok::Op(o) if *o == op) {
            self.advance()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn expect(&mut self, op: &str) -> Result<(), ExprError> {
        if self.eat(op)? { Ok(()) } else { Err(self.error(&format!("expected {op:?}"))) }
    }

    fn error(&self, message: &str) -> ExprError {
        ExprError { message: message.to_owned(), at: self.at }
    }

    fn pipe(&mut self) -> Result<Expr, ExprError> {
        let mut value = self.ternary()?;
        while self.eat("|")? {
            let Tok::Name(name) = self.tok.clone() else { return Err(self.error("expected a filter name")) };
            self.advance()?;
            let mut args = Vec::new();
            if self.eat(":")? {
                args.push(self.ternary()?);
                while self.eat(",")? {
                    args.push(self.ternary()?);
                }
            }
            value = Expr::Filter(Box::new(value), name, args);
        }
        Ok(value)
    }

    /// Runs `step` one level deeper, failing past [`MAX_EXPR_DEPTH`] so hostile input cannot overflow the stack.
    fn nested<T>(&mut self, step: impl FnOnce(&mut Self) -> Result<T, ExprError>) -> Result<T, ExprError> {
        if self.depth >= MAX_EXPR_DEPTH {
            return Err(self.error("the expression is nested too deeply"));
        }
        self.depth += 1;
        let result = step(self);
        self.depth -= 1;
        result
    }

    fn ternary(&mut self) -> Result<Expr, ExprError> {
        self.nested(Self::ternary_inner)
    }

    fn ternary_inner(&mut self) -> Result<Expr, ExprError> {
        let cond = self.binary(0)?;
        if !self.eat("?")? {
            return Ok(cond);
        }
        let yes = self.ternary()?;
        self.expect(":")?;
        let no = self.ternary()?;
        Ok(Expr::Ternary(Box::new(cond), Box::new(yes), Box::new(no)))
    }

    /// Binary operators by precedence level.
    fn binary(&mut self, level: usize) -> Result<Expr, ExprError> {
        const LEVELS: [&[(&str, BinaryOp)]; 6] = [
            &[("||", BinaryOp::Or)],
            &[("&&", BinaryOp::And)],
            &[("==", BinaryOp::Eq), ("!=", BinaryOp::Ne)],
            &[("<=", BinaryOp::Le), (">=", BinaryOp::Ge), ("<", BinaryOp::Lt), (">", BinaryOp::Gt)],
            &[("+", BinaryOp::Add), ("-", BinaryOp::Sub)],
            &[("*", BinaryOp::Mul), ("/", BinaryOp::Div), ("%", BinaryOp::Rem)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        'more: loop {
            for (text, op) in LEVELS[level] {
                if self.eat(text)? {
                    let right = self.binary(level + 1)?;
                    left = Expr::Binary(*op, Box::new(left), Box::new(right));
                    continue 'more;
                }
            }
            return Ok(left);
        }
    }

    fn unary(&mut self) -> Result<Expr, ExprError> {
        self.nested(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> Result<Expr, ExprError> {
        if self.eat("!")? {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.unary()?)));
        }
        if self.eat("-")? {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, ExprError> {
        let mut value = self.primary()?;
        loop {
            if self.eat(".")? {
                let Tok::Name(name) = self.tok.clone() else { return Err(self.error("expected a name after '.'")) };
                self.advance()?;
                value = Expr::Member(Box::new(value), name);
            } else if self.eat("[")? {
                let index = self.pipe()?;
                self.expect("]")?;
                value = Expr::Index(Box::new(value), Box::new(index));
            } else if matches!(&self.tok, Tok::Op("(")) {
                let Expr::Name(name) = value else { return Err(self.error("only a plain name can be called")) };
                self.advance()?;
                value = Expr::Call(name, self.list(")")?);
            } else {
                return Ok(value);
            }
        }
    }

    /// Comma-separated expressions up to `close` (consumed).
    fn list(&mut self, close: &str) -> Result<Vec<Expr>, ExprError> {
        let mut items = Vec::new();
        if self.eat(close)? {
            return Ok(items);
        }
        loop {
            items.push(self.pipe()?);
            if self.eat(close)? {
                return Ok(items);
            }
            self.expect(",")?;
        }
    }

    fn primary(&mut self) -> Result<Expr, ExprError> {
        let tok = self.tok.clone();
        match tok {
            Tok::Num(n) => {
                self.advance()?;
                Ok(Expr::Literal(number(n)))
            }
            Tok::Str(s) => {
                self.advance()?;
                Ok(Expr::Literal(Value::String(s)))
            }
            Tok::Name(name) => {
                self.advance()?;
                Ok(match name.as_str() {
                    "true" => Expr::Literal(Value::Bool(true)),
                    "false" => Expr::Literal(Value::Bool(false)),
                    "null" => Expr::Literal(Value::Null),
                    _ => Expr::Name(name),
                })
            }
            Tok::Op("(") => {
                self.advance()?;
                let inner = self.pipe()?;
                self.expect(")")?;
                Ok(inner)
            }
            Tok::Op("[") => {
                self.advance()?;
                Ok(Expr::Array(self.list("]")?))
            }
            Tok::Op("{") => {
                self.advance()?;
                let mut pairs = Vec::new();
                if self.eat("}")? {
                    return Ok(Expr::Object(pairs));
                }
                loop {
                    let key = match self.tok.clone() {
                        Tok::Name(k) | Tok::Str(k) => k,
                        _ => return Err(self.error("expected a key")),
                    };
                    self.advance()?;
                    self.expect(":")?;
                    pairs.push((key, self.pipe()?));
                    if self.eat("}")? {
                        return Ok(Expr::Object(pairs));
                    }
                    self.expect(",")?;
                }
            }
            Tok::End => Err(self.error("the expression ends too soon")),
            Tok::Op(op) => Err(self.error(&format!("unexpected {op:?}"))),
        }
    }
}

impl Expr {
    /// Parses one expression; the whole text must be used.
    pub fn parse(src: &str) -> Result<Expr, ExprError> {
        if src.len() > MAX_EXPR_BYTES {
            return Err(ExprError { message: format!("the expression is over {MAX_EXPR_BYTES} bytes"), at: 0 });
        }
        let mut parser = Parser { lexer: Lexer { src, at: 0 }, tok: Tok::End, at: 0, depth: 0 };
        parser.advance()?;
        let mut expr = parser.pipe()?;
        if parser.tok == Tok::Op(";") {
            let mut steps = vec![expr];
            while parser.eat(";")? {
                if parser.tok == Tok::End {
                    break;
                }
                steps.push(parser.pipe()?);
            }
            expr = Expr::Seq(steps);
        }
        if parser.tok != Tok::End {
            return Err(parser.error("unexpected text after the expression"));
        }
        Ok(expr)
    }

    /// The expression's value in `scope`, borrowed from the state when it is a plain path (`a.b[0]`): reading a
    /// name, a member or an item copies nothing, so a condition or a comparison on a big list stays cheap.
    #[must_use]
    pub fn eval_ref<'s>(&'s self, scope: &'s Scope<'_>) -> Cow<'s, Value> {
        match self {
            Expr::Literal(v) => Cow::Borrowed(v),
            Expr::Name(name) => scope.lookup_ref(name),
            Expr::Member(base, name) => match base.eval_ref(scope) {
                Cow::Borrowed(base) => member_ref(base, name),
                Cow::Owned(base) => Cow::Owned(member_ref(&base, name).into_owned()),
            },
            Expr::Index(base, index) => {
                let index = index.eval_ref(scope);
                let found = match (base.eval_ref(scope), &*index) {
                    (Cow::Borrowed(Value::Array(items)), Value::Number(n)) => {
                        n.as_f64().filter(|n| *n >= 0.0).and_then(|n| items.get(n as usize)).map(Cow::Borrowed)
                    }
                    (Cow::Owned(Value::Array(items)), Value::Number(n)) => {
                        n.as_f64().filter(|n| *n >= 0.0).and_then(|n| items.get(n as usize).cloned()).map(Cow::Owned)
                    }
                    (Cow::Borrowed(base @ Value::Object(_)), Value::String(key)) => Some(member_ref(base, key)),
                    (Cow::Owned(base @ Value::Object(_)), Value::String(key)) => {
                        Some(Cow::Owned(member_ref(&base, key).into_owned()))
                    }
                    _ => None,
                };
                found.unwrap_or(Cow::Owned(Value::Null))
            }
            other => Cow::Owned(other.eval(scope)),
        }
    }

    /// The expression's value in `scope`.
    #[must_use]
    pub fn eval(&self, scope: &Scope<'_>) -> Value {
        match self {
            Expr::Literal(_) | Expr::Name(_) | Expr::Member(..) | Expr::Index(..) => self.eval_ref(scope).into_owned(),
            Expr::Array(items) => Value::Array(items.iter().map(|i| i.eval(scope)).collect()),
            Expr::Object(pairs) => {
                Value::Object(pairs.iter().map(|(k, v)| (k.clone(), v.eval(scope))).collect::<Map<_, _>>())
            }
            Expr::Unary(UnaryOp::Not, v) => Value::Bool(!truthy(&v.eval_ref(scope))),
            Expr::Unary(UnaryOp::Neg, v) => number(-as_number(&v.eval_ref(scope))),
            Expr::Binary(op, a, b) => binary(*op, a, b, scope),
            Expr::Ternary(cond, yes, no) => {
                if truthy(&cond.eval_ref(scope)) {
                    yes.eval(scope)
                } else {
                    no.eval(scope)
                }
            }
            Expr::Filter(value, name, args) => {
                let args: Vec<Value> = args.iter().map(|a| a.eval(scope)).collect();
                filter(name, &value.eval(scope), &args)
            }
            // A call has no value outside an event attribute.
            Expr::Call(..) | Expr::Seq(_) => Value::Null,
        }
    }

    /// For an event attribute: the function's name and its evaluated arguments.
    #[must_use]
    pub fn as_action(&self, scope: &Scope<'_>) -> Option<(String, Vec<Value>)> {
        match self {
            Expr::Call(name, args) => Some((name.clone(), args.iter().map(|a| a.eval(scope)).collect())),
            _ => None,
        }
    }

    /// For an event attribute: every function it runs, in order (`a; b` runs two). `None` when a step is not a
    /// call.
    #[must_use]
    pub fn as_actions(&self, scope: &Scope<'_>) -> Option<Vec<(String, Vec<Value>)>> {
        match self {
            Expr::Seq(steps) => steps.iter().map(|step| step.as_action(scope)).collect(),
            other => other.as_action(scope).map(|action| vec![action]),
        }
    }
}

/// Where names resolve: the loop variables (innermost last), then the state's top-level keys.
#[derive(Clone, Debug)]
pub struct Scope<'a> {
    pub state: &'a Value,
    pub locals: Vec<(String, Rc<Value>)>,
}

impl<'a> Scope<'a> {
    #[must_use]
    pub fn new(state: &'a Value) -> Scope<'a> {
        Scope { state, locals: Vec::new() }
    }

    /// The same scope with one more local.
    #[must_use]
    pub fn with(&self, name: &str, value: Value) -> Scope<'a> {
        let mut scope = self.clone();
        scope.locals.push((name.to_owned(), Rc::new(value)));
        scope
    }

    fn lookup_ref(&self, name: &str) -> Cow<'_, Value> {
        if let Some((_, v)) = self.locals.iter().rev().find(|(n, _)| n == name) {
            return Cow::Borrowed(v);
        }
        member_ref(self.state, name)
    }
}

/// A member of an object, or the length of a list or a text; `null` when there is none.
fn member_ref<'v>(base: &'v Value, name: &str) -> Cow<'v, Value> {
    match base {
        Value::Object(map) => map.get(name).map_or(Cow::Owned(Value::Null), Cow::Borrowed),
        Value::Array(items) if name == "length" => Cow::Owned(Value::from(items.len())),
        Value::String(s) if name == "length" => Cow::Owned(Value::from(s.chars().count())),
        _ => Cow::Owned(Value::Null),
    }
}

/// A JSON number: whole values stay integers so that `3` prints as `3`, not `3.0`.
fn number(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        return Value::from(n as i64);
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

/// What counts as true: everything but `null`, `false`, `0`, `""`.
#[must_use]
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn as_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// How a value prints in text and attributes.
#[must_use]
pub fn display(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => {
                let text = format!("{f:.3}");
                text.trim_end_matches('0').trim_end_matches('.').to_owned()
            }
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn loose_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

fn binary(op: BinaryOp, a: &Expr, b: &Expr, scope: &Scope<'_>) -> Value {
    // The logical operators give back an operand, so `a || 'default'` works.
    match op {
        BinaryOp::Or => {
            let left = a.eval_ref(scope);
            return if truthy(&left) { left.into_owned() } else { b.eval(scope) };
        }
        BinaryOp::And => {
            let left = a.eval_ref(scope);
            return if truthy(&left) { b.eval(scope) } else { left.into_owned() };
        }
        _ => {}
    }
    let (left, right) = (a.eval_ref(scope), b.eval_ref(scope));
    let (left, right) = (&*left, &*right);
    let ordering = || match (&left, &right) {
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        _ => as_number(&left).partial_cmp(&as_number(&right)),
    };
    match op {
        BinaryOp::Eq => Value::Bool(loose_eq(&left, &right)),
        BinaryOp::Ne => Value::Bool(!loose_eq(&left, &right)),
        BinaryOp::Lt => Value::Bool(ordering().is_some_and(std::cmp::Ordering::is_lt)),
        BinaryOp::Le => Value::Bool(ordering().is_some_and(std::cmp::Ordering::is_le)),
        BinaryOp::Gt => Value::Bool(ordering().is_some_and(std::cmp::Ordering::is_gt)),
        BinaryOp::Ge => Value::Bool(ordering().is_some_and(std::cmp::Ordering::is_ge)),
        BinaryOp::Add if left.is_string() || right.is_string() => {
            Value::String(display(&left) + display(&right).as_str())
        }
        BinaryOp::Add => number(as_number(&left) + as_number(&right)),
        BinaryOp::Sub => number(as_number(&left) - as_number(&right)),
        BinaryOp::Mul => number(as_number(&left) * as_number(&right)),
        BinaryOp::Div | BinaryOp::Rem if as_number(&right) == 0.0 => Value::Null,
        BinaryOp::Div => number(as_number(&left) / as_number(&right)),
        BinaryOp::Rem => number(as_number(&left) % as_number(&right)),
        BinaryOp::Or | BinaryOp::And => unreachable!("handled above"),
    }
}

/// `1234567` as `1,234,567`.
fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn rounded(v: &Value) -> i64 {
    as_number(v).round() as i64
}

/// The built-in filters. An unknown filter leaves the value as it is.
///
/// - `money`: the game's currency, `§1,234` / `-§1,234`
/// - `signed`: `+1,234` / `-1,234` / `0`
/// - `compact`: `950`, `12.5K`, `1.2M`, `3.4B`
/// - `int`: rounded, grouped: `1,234`
/// - `percent`: a 0..1 fraction as `42%`
/// - `fixed: n`: n decimals
/// - `upper`, `lower`
/// - `default: value`: the argument when the value is empty
/// - `search: text`: the items of a list, or of every group (`{ items: [...] }`) of a list of groups, whose `label`
///   holds the text (upper and lower case alike); every item when the text is empty
#[must_use]
pub fn filter(name: &str, value: &Value, args: &[Value]) -> Value {
    let text = match name {
        "money" => {
            let n = rounded(value);
            // The sign goes before the currency sign; `grouped` takes the size without negating `i64::MIN`.
            format!("{}\u{a7}{}", if n < 0 { "-" } else { "" }, grouped(n).trim_start_matches('-'))
        }
        "signed" => {
            let n = rounded(value);
            format!("{}{}", if n > 0 { "+" } else { "" }, grouped(n))
        }
        "compact" => {
            let n = as_number(value);
            let (abs, sign) = (n.abs(), if n < 0.0 { "-" } else { "" });
            let short = |scaled: f64, unit: &str| {
                let text = format!("{scaled:.1}");
                format!("{sign}{}{unit}", text.trim_end_matches('0').trim_end_matches('.'))
            };
            if abs >= 1.0e9 {
                short(abs / 1.0e9, "B")
            } else if abs >= 1.0e6 {
                short(abs / 1.0e6, "M")
            } else if abs >= 1.0e4 {
                short(abs / 1.0e3, "K")
            } else {
                grouped(rounded(value))
            }
        }
        "int" => grouped(rounded(value)),
        "percent" => format!("{}%", (as_number(value) * 100.0).round() as i64),
        "fixed" => {
            let places = args.first().map_or(0.0, as_number).clamp(0.0, 6.0) as usize;
            format!("{:.places$}", as_number(value))
        }
        "upper" => display(value).to_uppercase(),
        "lower" => display(value).to_lowercase(),
        "default" => {
            return if truthy(value) { value.clone() } else { args.first().cloned().unwrap_or(Value::Null) };
        }
        "search" => return search(value, &args.first().map(display).unwrap_or_default()),
        "find" => return find(value, args.first().unwrap_or(&Value::Null)),
        _ => return value.clone(),
    };
    Value::String(text)
}

/// The `find` filter: the first item of the list whose `id` is `id`, or null when none is.
fn find(list: &Value, id: &Value) -> Value {
    list.as_array()
        .into_iter()
        .flatten()
        .find(|item| item.get("id").is_some_and(|own| own == id))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The `search` filter: the items whose `label` holds `text`, in order.
fn search(list: &Value, text: &str) -> Value {
    let needle = text.trim().to_lowercase();
    let mut found = Vec::new();
    let mut take = |item: &Value| {
        let label = item.get("label").map(display).unwrap_or_default().to_lowercase();
        if label.contains(&needle) {
            found.push(item.clone());
        }
    };
    for entry in list.as_array().into_iter().flatten() {
        match entry.get("items").and_then(Value::as_array) {
            Some(items) => items.iter().for_each(&mut take),
            None => take(entry),
        }
    }
    Value::Array(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn eval(src: &str, state: &Value) -> Value {
        Expr::parse(src).unwrap_or_else(|e| panic!("{src}: {e}")).eval(&Scope::new(state))
    }

    /// The status bar shows money, deltas and head counts the way the game writes them: the section sign for
    /// currency, an explicit plus on gains, thousands grouped, large numbers shortened.
    #[test]
    fn filters_format_the_numbers_of_a_hud() {
        let s = json!({ "funds": { "balance": 184_220, "monthlyNet": -1250 }, "city": { "population": 1_254_300 } });
        assert_eq!(eval("funds.balance | money", &s), json!("\u{a7}184,220"));
        assert_eq!(eval("funds.monthlyNet | money", &s), json!("-\u{a7}1,250"));
        assert_eq!(eval("funds.monthlyNet | signed", &s), json!("-1,250"));
        assert_eq!(eval("1250 | signed", &s), json!("+1,250"));
        assert_eq!(eval("0 | signed", &s), json!("0"));
        assert_eq!(eval("city.population | compact", &s), json!("1.3M"));
        assert_eq!(eval("12500 | compact", &s), json!("12.5K"));
        assert_eq!(eval("9999 | compact", &s), json!("9,999"));
        assert_eq!(eval("1234.6 | int", &s), json!("1,235"));
        assert_eq!(eval("0.425 | percent", &s), json!("43%"));
        assert_eq!(eval("3.14159 | fixed: 2", &s), json!("3.14"));
        assert_eq!(eval("missing | default: 'n/a'", &s), json!("n/a"));
    }

    /// `find` picks the item of a list whose `id` is the one given, and nothing when none is (an id that left the
    /// list, no list at all), so `(list | find: chosen) || list[0]` falls back to the first item.
    #[test]
    fn find_picks_the_item_with_the_id() {
        let s = json!({ "mods": [{ "id": "a", "n": 1 }, { "id": "b", "n": 2 }], "chosen": "b", "gone": "z" });
        assert_eq!(eval("mods | find: chosen", &s), json!({ "id": "b", "n": 2 }));
        assert_eq!(eval("mods | find: gone", &s), Value::Null);
        assert_eq!(eval("((mods | find: gone) || mods[0]).id", &s), json!("a"));
        assert_eq!(eval("((mods | find: missing) || mods[0]).id", &s), json!("a"));
        assert_eq!(eval("missing | find: chosen", &s), Value::Null);
    }

    /// The search of a build menu looks through every group of the menu, by name, whatever the letter case.
    #[test]
    fn search_finds_items_across_groups_by_name() {
        let s = json!({ "groups": [
            { "items": [{ "label": "Road" }, { "label": "Avenue" }] },
            { "items": [{ "label": "Elevated Highway" }, { "label": "Rail Road" }] } ] });
        assert_eq!(eval("groups | search: 'ROAD'", &s), json!([{ "label": "Road" }, { "label": "Rail Road" }]));
        assert_eq!(eval("groups | search: ' high '", &s), json!([{ "label": "Elevated Highway" }]));
        assert_eq!(eval("groups | search: 'zzz'", &s), json!([]));
        assert_eq!(eval("groups | search: ''", &s).as_array().map(Vec::len), Some(4));
        assert_eq!(eval("groups[1].items | search: 'rail'", &s), json!([{ "label": "Rail Road" }]));
    }

    /// A template must keep rendering when the state lacks a key (an older game, a mod that is not loaded): a
    /// missing path is null, null is false, and nothing panics.
    #[test]
    fn a_missing_path_is_null_and_never_an_error() {
        let s = json!({ "activeTool": null });
        assert_eq!(eval("activeTool.id", &s), Value::Null);
        assert_eq!(eval("nothing.at.all", &s), Value::Null);
        assert_eq!(eval("nothing.length == 0", &s), json!(false));
        assert_eq!(eval("!activeTool", &s), json!(true));
        assert_eq!(eval("activeTool.id == 'road'", &s), json!(false));
        assert_eq!(eval("1 / 0", &s), Value::Null);
    }

    /// The operators bind as in every C-like language, so `a + b * c` and `x == 1 || y == 2 && z` read the usual way.
    #[test]
    fn operators_have_the_usual_precedence() {
        let s = json!({ "speed": 2, "list": [10, 20, 30], "name": "Avenue" });
        assert_eq!(eval("1 + 2 * 3", &s), json!(7));
        assert_eq!(eval("(1 + 2) * 3", &s), json!(9));
        assert_eq!(eval("speed == 2 && list.length == 3", &s), json!(true));
        assert_eq!(eval("speed == 1 || speed == 2 && false", &s), json!(false));
        assert_eq!(eval("speed > 1 ? 'fast' : 'slow'", &s), json!("fast"));
        assert_eq!(eval("list[1] + list[2]", &s), json!(50));
        assert_eq!(eval("'Hello ' + name", &s), json!("Hello Avenue"));
        assert_eq!(eval("-speed", &s), json!(-2));
        assert_eq!(eval("7 % 4", &s), json!(3));
        assert_eq!(eval("name.length", &s), json!(6));
        assert_eq!(eval("speed >= 2 ? list[0] : list[9]", &s), json!(10));
    }

    /// `on:click="call('tool.select', { kind: 'zone', id: z.id })"` must carry the loop variable's value of the
    /// row it was written on, so the arguments are evaluated when the row is rendered.
    #[test]
    fn a_call_captures_its_arguments_from_the_scope() {
        let s = json!({});
        let scope = Scope::new(&s).with("z", json!({ "id": "res-low" }));
        let expr = Expr::parse("call('tool.select', { kind: 'zone', id: z.id })").unwrap();
        let (name, args) = expr.as_action(&scope).unwrap();
        assert_eq!(name, "call");
        assert_eq!(args, vec![json!("tool.select"), json!({ "kind": "zone", "id": "res-low" })]);
        assert!(Expr::parse("speed == 1").unwrap().as_action(&scope).is_none());
    }

    /// `a; b` is two actions, and a trailing `;` is fine.
    #[test]
    fn semicolons_chain_actions() {
        let s = json!({});
        let scope = Scope::new(&s);
        let expr = Expr::parse("call('sim.setSpeed', 2); set('win', null);").unwrap();
        let steps = expr.as_actions(&scope).unwrap();
        assert_eq!(steps.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["call", "set"]);
        assert!(Expr::parse("1; 2").unwrap().as_actions(&scope).is_none());
        assert_eq!(Expr::parse("set('a', 1)").unwrap().as_actions(&scope).unwrap().len(), 1);
    }

    /// A typo in a theme's template must name the place, so the toast that reports it is useful.
    #[test]
    fn deeply_nested_expressions_are_refused_not_overflowed() {
        assert!(Expr::parse(&format!("{}1", "!".repeat(200))).is_err());
        assert!(Expr::parse(&format!("{}1", "-".repeat(200))).is_err());
        assert!(Expr::parse(&format!("{}1{}", "(".repeat(500), ")".repeat(500))).is_err());
        assert!(Expr::parse(&format!("{}1{}", "[".repeat(500), "]".repeat(500))).is_err());
        assert!(Expr::parse(&format!("{}1", "1?1:".repeat(300))).is_err());
        assert!(Expr::parse(&format!("{}1", "!".repeat(30))).is_ok());
        assert!(Expr::parse(&vec!["1"; 3000].join("+")).is_err(), "a long flat chain is over the byte cap");
    }

    #[test]
    fn a_syntax_error_says_where() {
        let e = Expr::parse("funds.balance | ").unwrap_err();
        assert_eq!(e.at, 16);
        assert!(Expr::parse("a ==").is_err());
        assert!(Expr::parse("a b").is_err());
        assert!(Expr::parse("'open").is_err());
        assert!(Expr::parse("(1 + 2").is_err());
    }

    /// A loop variable hides a state key of the same name, and the innermost loop wins.
    #[test]
    fn locals_shadow_the_state() {
        let s = json!({ "s": "state" });
        let scope = Scope::new(&s).with("s", json!(1)).with("s", json!(2));
        assert_eq!(Expr::parse("s").unwrap().eval(&scope), json!(2));
    }

    fn parse_error(src: &str) -> ExprError {
        Expr::parse(src).expect_err(src)
    }

    /// The money filter takes whatever number a mod's data holds: the most negative amount it can round to shows
    /// with one minus sign, and never overflows while taking the amount's size.
    #[test]
    fn money_shows_the_most_negative_amount_with_one_sign() {
        let s = json!({ "low": -1e19, "high": 1e19 });
        assert_eq!(eval("low | money", &s), json!("-\u{a7}9,223,372,036,854,775,808"));
        assert_eq!(eval("high | money", &s), json!("\u{a7}9,223,372,036,854,775,807"));
        assert_eq!(eval("-0.4 | money", &s), json!("\u{a7}0"), "a sum that rounds to zero has no sign");
        assert_eq!(eval("low | signed", &s), json!("-9,223,372,036,854,775,808"));
    }

    /// Strings take `\n`, an escaped quote and an escaped backslash; any other escaped character is itself.
    #[test]
    fn string_escapes() {
        let s = json!({});
        assert_eq!(eval(r"'it\'s'", &s), json!("it's"));
        assert_eq!(eval(r#""say \"hi\"""#, &s), json!("say \"hi\""));
        assert_eq!(eval(r"'one\ntwo'", &s), json!("one\ntwo"));
        assert_eq!(eval(r"'a\\b'", &s), json!("a\\b"));
        assert_eq!(eval(r"'\t'", &s), json!("t"));
        assert_eq!(eval("'s\u{e3}o' + \"\u{1f3d9}\"", &s), json!("s\u{e3}o\u{1f3d9}"));
        let unterminated = parse_error(r"'ends with \");
        assert_eq!((unterminated.message.as_str(), unterminated.at), ("unterminated string", 0));
    }

    /// A character the language does not use is named, with its column, and a character outside ASCII is reported
    /// rather than split.
    #[test]
    fn an_unknown_character_is_named_with_its_place() {
        let e = parse_error("a # b");
        assert_eq!((e.message.as_str(), e.at), ("unexpected '#'", 2));
        assert_eq!(e.to_string(), "unexpected '#' (at column 3)");
        let e = parse_error("caf\u{e9}");
        assert_eq!((e.message.as_str(), e.at), ("unexpected '\u{e9}'", 3));
        assert!(Expr::parse("a\u{a0}b").is_err(), "a non-breaking space is not a space");
        assert!(Expr::parse("a @ b").is_err());
    }

    /// Each kind of malformed expression is refused with a message that says what was expected.
    #[test]
    fn malformed_expressions_say_what_was_expected() {
        let cases = [
            ("x | 3", "expected a filter name"),
            ("a.1", "expected a name after '.'"),
            ("a.", "expected a name after '.'"),
            ("a.b()", "only a plain name can be called"),
            ("{ 1: 2 }", "expected a key"),
            ("{ a: 1, }", "expected a key"),
            ("{ a 1 }", "expected \":\""),
            ("{ a: 1 b: 2 }", "expected \",\""),
            ("* 2", "unexpected \"*\""),
            (")", "unexpected \")\""),
            ("[1, 2", "expected \",\""),
            ("[1,", "the expression ends too soon"),
            ("f(1 2)", "expected \",\""),
            ("1.2.3", "bad number \"1.2.3\""),
            ("a ? b", "expected \":\""),
            ("", "the expression ends too soon"),
            ("; a", "unexpected \";\""),
            ("a;; b", "unexpected \";\""),
            ("(1))", "unexpected text after the expression"),
        ];
        for (src, message) in cases {
            assert_eq!(parse_error(src).message, message, "{src}");
        }
    }

    /// The byte cap counts the source as it is: exactly at the cap parses, one byte over does not.
    #[test]
    fn the_byte_cap_is_exact() {
        let at_cap = format!("1{}", " ".repeat(MAX_EXPR_BYTES - 1));
        assert!(Expr::parse(&at_cap).is_ok());
        let over = format!("1{}", " ".repeat(MAX_EXPR_BYTES));
        let e = parse_error(&over);
        assert_eq!(e.at, 0);
        assert!(e.message.contains("4096 bytes"), "{e}");
    }

    /// Objects and lists built in the expression can be indexed like the state's: an object by key, a list by
    /// position; a wrong kind of index, a negative one or one past the end is null.
    #[test]
    fn built_values_can_be_indexed() {
        let s = json!({ "list": [10, 20, 30], "obj": { "a": 1 } });
        assert_eq!(eval("[10, 20, 30][1]", &s), json!(20));
        assert_eq!(eval("{ a: 1, 'b c': 2 }['b c']", &s), json!(2));
        assert_eq!(eval("{}", &s), json!({}));
        assert_eq!(eval("[]", &s), json!([]));
        assert_eq!(eval("[1, 2][-1]", &s), Value::Null);
        assert_eq!(eval("[1, 2][5]", &s), Value::Null);
        assert_eq!(eval("[1, 2]['a']", &s), Value::Null);
        assert_eq!(eval("{ a: 1 }[0]", &s), Value::Null);
        assert_eq!(eval("list['length']", &s), Value::Null, "a list's length is a member, not a key");
        assert_eq!(eval("obj[0]", &s), Value::Null);
        assert_eq!(eval("list[-1]", &s), Value::Null);
        assert_eq!(eval("list[list.length - 1]", &s), json!(30));
        assert_eq!(eval("(list)[0] + obj['a']", &s), json!(11));
        assert_eq!(eval("[obj][0].a", &s), json!(1), "a member of a built value");
        assert_eq!(eval("'abc'[0]", &s), Value::Null, "a text has no items");
        assert_eq!(eval("'s\u{e3}o'.length", &s), json!(3), "the length counts characters");
    }

    /// A call or a chain of calls is an action: outside an event attribute it has no value.
    #[test]
    fn calls_have_no_value() {
        let s = json!({});
        assert_eq!(eval("call('sim.setSpeed', 1)", &s), Value::Null);
        assert_eq!(eval("set('a', 1); set('b', 2)", &s), Value::Null);
        assert_eq!(eval("!call('x')", &s), json!(true));
    }

    /// What counts as true: everything but null, false, zero and the empty text; empty lists and objects are true.
    #[test]
    fn truthiness_of_every_kind_of_value() {
        for value in [json!(true), json!(1), json!(-0.5), json!("0"), json!(" "), json!([]), json!({})] {
            assert!(truthy(&value), "{value}");
        }
        for value in [json!(null), json!(false), json!(0), json!(0.0), json!("")] {
            assert!(!truthy(&value), "{value}");
        }
        let s = json!({ "empty": [], "none": {} });
        assert_eq!(eval("!!empty", &s), json!(true));
        assert_eq!(eval("none ? 'yes' : 'no'", &s), json!("yes"));
    }

    /// Arithmetic takes booleans as 0 and 1, numeric text as its number and anything else as 0; `+` joins as text
    /// when either side is text.
    #[test]
    fn arithmetic_coerces_its_operands() {
        let s = json!({ "n": 4 });
        assert_eq!(eval("true + 1", &s), json!(2));
        assert_eq!(eval("'3' * '4'", &s), json!(12));
        assert_eq!(eval("' 5 ' - 2", &s), json!(3));
        assert_eq!(eval("'abc' * 2", &s), json!(0));
        assert_eq!(eval("null + 1", &s), json!(1));
        assert_eq!(eval("[1] * 2", &s), json!(0));
        assert_eq!(eval("missing - n", &s), json!(-4));
        assert_eq!(eval("'a' + 1", &s), json!("a1"));
        assert_eq!(eval("1 + 'a'", &s), json!("1a"));
        assert_eq!(eval("null + 'x'", &s), json!("x"));
        assert_eq!(eval("'v' + 1.5", &s), json!("v1.5"));
        assert_eq!(eval("'flag: ' + true", &s), json!("flag: true"));
        assert_eq!(eval("1.5 + 1", &s), json!(2.5));
        assert_eq!(eval("0.1 + 0.2 == 0.3", &s), json!(false), "floating point is not rounded for comparison");
        assert_eq!(eval("-'7'", &s), json!(-7));
        assert!(Expr::parse("1e3").is_err(), "no exponent syntax: `e3` is left over");
    }

    /// Division and remainder by zero (or by anything that counts as zero) give null, never infinity.
    #[test]
    fn division_by_zero_is_null() {
        let s = json!({ "zero": 0, "n": 7 });
        for src in ["5 % 0", "n / zero", "0 / 0", "1 / '0'", "1 / null", "1 / missing", "n % false", "1 / 'x'"] {
            assert_eq!(eval(src, &s), Value::Null, "{src}");
        }
        assert_eq!(eval("n / 2", &s), json!(3.5));
        assert_eq!(eval("n / 7", &s), json!(1), "a whole quotient stays a whole number");
        assert_eq!(eval("-7 % 3", &s), json!(-1));
        assert_eq!(eval("7.5 % 2", &s), json!(1.5));
        assert_eq!(eval("(n / zero) | default: '-'", &s), json!("-"));
    }

    /// Two texts compare by their characters; anything else compares as numbers, with the same coercion as
    /// arithmetic.
    #[test]
    fn comparisons_of_texts_and_numbers() {
        let s = json!({});
        for (src, expected) in [
            ("'apple' < 'banana'", true),
            ("'b' <= 'b'", true),
            ("'b' >= 'c'", false),
            ("'10' < '9'", true),
            ("10 < '9'", false),
            ("null < 1", true),
            ("2 >= 2", true),
            ("3 <= 2", false),
            ("2 > 1", true),
            ("true > false", true),
            ("1 == 1.0", true),
            ("'1' == 1", false),
            ("null == false", false),
            ("null != missing", false),
            ("[1] == [1]", true),
            ("{ a: 1 } != { a: 2 }", true),
        ] {
            assert_eq!(eval(src, &s), json!(expected), "{src}");
        }
    }

    /// `||` and `&&` give back an operand, not a boolean: the left one when it decides, else the right one.
    #[test]
    fn logical_operators_give_back_an_operand() {
        let s = json!({ "name": "Porto" });
        assert_eq!(eval("0 || 'x'", &s), json!("x"));
        assert_eq!(eval("name || 'x'", &s), json!("Porto"));
        assert_eq!(eval("'a' && 'b'", &s), json!("b"));
        assert_eq!(eval("0 && 'b'", &s), json!(0));
        assert_eq!(eval("null || null", &s), Value::Null);
        assert_eq!(eval("'' || 0 || 'last'", &s), json!("last"));
        assert_eq!(eval("1 && 2 && 3", &s), json!(3));
    }

    /// Conditionals nest to the right, so a chain reads as an if / else if / else.
    #[test]
    fn nested_conditionals_read_as_else_if() {
        let chain = "x > 1 ? 'big' : x > 0 ? 'small' : x == 0 ? 'zero' : 'negative'";
        for (x, expected) in [(5, "big"), (1, "small"), (0, "zero"), (-3, "negative")] {
            assert_eq!(eval(chain, &json!({ "x": x })), json!(expected), "x = {x}");
        }
        let s = json!({ "a": true, "b": false });
        assert_eq!(eval("a ? b ? 1 : 2 : 3", &s), json!(2));
        assert_eq!(eval("!a ? 1 : b ? 2 : 3", &s), json!(3));
        assert_eq!(eval("(a ? 'x' : 'y') + (b ? 'x' : 'y')", &s), json!("xy"));
    }

    /// How values print in a template: null prints nothing, fractions to three places without trailing zeros,
    /// lists and objects as JSON.
    #[test]
    fn values_print_the_way_a_template_shows_them() {
        assert_eq!(display(&Value::Null), "");
        assert_eq!(display(&json!(true)), "true");
        assert_eq!(display(&json!(3)), "3");
        assert_eq!(display(&json!(-12)), "-12");
        assert_eq!(display(&json!(2.5)), "2.5");
        assert_eq!(display(&json!(1.23456)), "1.235");
        assert_eq!(display(&json!(2.0)), "2");
        assert_eq!(display(&json!(0.0001)), "0");
        assert_eq!(display(&json!([1, "a"])), "[1,\"a\"]");
        assert_eq!(display(&json!({ "a": 1 })), "{\"a\":1}");
        assert_eq!(display(&eval("0.1 + 0.2", &json!({}))), "0.3");
    }

    /// The remaining number filters: billions, negative short counts, percentages and the decimal places of
    /// `fixed`, held to 0..=6.
    #[test]
    fn number_filters_at_their_edges() {
        let s = json!({});
        assert_eq!(eval("3400000000 | compact", &s), json!("3.4B"));
        assert_eq!(eval("2000000000 | compact", &s), json!("2B"));
        assert_eq!(eval("-1500000 | compact", &s), json!("-1.5M"));
        assert_eq!(eval("-12500 | compact", &s), json!("-12.5K"));
        assert_eq!(eval("-950 | compact", &s), json!("-950"));
        assert_eq!(eval("10000 | compact", &s), json!("10K"));
        assert_eq!(eval("-0.25 | percent", &s), json!("-25%"));
        assert_eq!(eval("1.5 | percent", &s), json!("150%"));
        assert_eq!(eval("1 | fixed: 10", &s), json!("1.000000"));
        assert_eq!(eval("1.26 | fixed: -2", &s), json!("1"));
        assert_eq!(eval("2.7 | fixed", &s), json!("3"), "no argument: no decimals");
        assert_eq!(eval("'12.345' | fixed: 1", &s), json!("12.3"));
        assert_eq!(eval("-1234567 | int", &s), json!("-1,234,567"));
        assert_eq!(eval("999 | int", &s), json!("999"));
        assert_eq!(eval("1000 | int", &s), json!("1,000"));
    }

    /// Text filters work on whatever prints, an unknown filter leaves the value alone, and `default` takes its
    /// first argument when given several.
    #[test]
    fn text_unknown_and_default_filters() {
        let s = json!({ "name": "Porto Alegre", "zero": 0 });
        assert_eq!(eval("name | upper", &s), json!("PORTO ALEGRE"));
        assert_eq!(eval("name | lower", &s), json!("porto alegre"));
        assert_eq!(eval("12 | upper", &s), json!("12"));
        assert_eq!(eval("'s\u{e3}o' | upper", &s), json!("S\u{c3}O"));
        assert_eq!(eval("5 | shout", &s), json!(5));
        assert_eq!(eval("name | shout: 1, 2", &s), json!("Porto Alegre"));
        assert_eq!(eval("zero | default: 'none', 'other'", &s), json!("none"));
        assert_eq!(eval("zero | default", &s), Value::Null);
        assert_eq!(eval("name | default: 'none'", &s), json!("Porto Alegre"));
        assert_eq!(eval("missing | default: 1 | money", &s), json!("\u{a7}1"), "filters chain left to right");
    }

    /// The search filter on anything but a list finds nothing; an item without a label only matches an empty
    /// search.
    #[test]
    fn search_on_odd_input() {
        let s = json!({ "items": [{ "label": "Road" }, { "id": "nolabel" }], "text": "road" });
        assert_eq!(eval("text | search: 'r'", &s), json!([]));
        assert_eq!(eval("missing | search: 'r'", &s), json!([]));
        assert_eq!(eval("items | search: 'ro'", &s), json!([{ "label": "Road" }]));
        assert_eq!(eval("items | search", &s).as_array().map(Vec::len), Some(2), "no text: every item");
        assert_eq!(eval("items | search: 0", &s), json!([]), "a number is searched as its text");
    }

    /// An event attribute with a step that is not a call is not an action at all.
    #[test]
    fn an_action_chain_with_a_value_step_is_refused() {
        let s = json!({});
        let scope = Scope::new(&s);
        assert!(Expr::parse("set('a', 1); 2").unwrap().as_actions(&scope).is_none());
        assert!(Expr::parse("1").unwrap().as_actions(&scope).is_none());
        let steps = Expr::parse("toggle('a');").unwrap().as_actions(&scope).unwrap();
        assert_eq!(steps, [("toggle".to_owned(), vec![json!("a")])]);
    }
}
