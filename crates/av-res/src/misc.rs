//! `fn::` port of the original game module (card R2-O0-13): free functions of `Res`.
//!
//! - `(anonymous namespace)::FillWithTransparencyGrid`: the 4x4 checkerboard that shows the
//!   transparency under an ARGB color.
//! - The expression evaluator of `cSCEditValueDlg` (EvalExpression/EvalTerm/EvalFactor; the
//!   `EvalSignedNumber`, the parentheses and `EvalCharConst` came from card R2-O1-08). The
//!   original has no body: the port follows the machine code cited in each function. The cursor
//!   `char const*&` is a `&mut &[u8]`; the end of the slice counts as the original's NUL (`peek` gives 0).

use framework::cast::*;
use framework::math::Rect;
use framework::x86_libm as m;
use graphic::BufferInterface;

use crate::res_command_parser::{ParseError, str_to_d_english};

/// `isspace` from C (`__DefaultRuneLocale`, mask `_CTYPE_S` 0x4000), as the loops of
/// EvalExpression/EvalTerm/EvalFactor call it (`movsbq`: signed char; negative goes to the
/// `__maskrune`, which in the "C" locale marks nothing above 0x7f).
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// O byte sob o cursor (`*p`), 0 no fim da fatia (o NUL da string C).
fn peek(p: &[u8]) -> u8 {
    p.first().copied().unwrap_or(0)
}

/// `++p` do original.
fn advance(p: &mut &[u8]) {
    if !p.is_empty() {
        *p = &p[1..];
    }
}

/// `while (isspace(*p)) ++p;`: the loop common to the three functions.
fn skip_spaces(p: &mut &[u8]) {
    while is_space(peek(p)) {
        advance(p);
    }
}

/// Skips leading spaces and consumes `c`. Any other character is a parse error: "Expected '%c'".
pub fn eval_char_const(p: &mut &[u8], c: u8) -> Result<(), ParseError> {
    skip_spaces(p);
    if peek(p) != c {
        return Err(ParseError::new(format!("Expected '{}'", c as char)));
    }
    advance(p);
    Ok(())
}

/// Parses a parenthesised expression: `(` expression `)`.
pub fn eval_parentheses(p: &mut &[u8]) -> Result<f64, ParseError> {
    eval_char_const(p, b'(')?;
    let v = eval_expression(p)?;
    eval_char_const(p, b')')?;
    Ok(v)
}

/// Parses `(` expression `,` expression `)`. The first value is written to `a` before the comma is read, and the second to `b` before the `)`. On error, whatever was already read stays written.
pub fn eval_parentheses2(p: &mut &[u8], a: &mut f64, b: &mut f64) -> Result<(), ParseError> {
    eval_char_const(p, b'(')?;
    *a = eval_expression(p)?;
    eval_char_const(p, b',')?;
    *b = eval_expression(p)?;
    eval_char_const(p, b')')
}

/// `__DefaultRuneLocale` in the "C" locale for a signed `char`: only ASCII has a class (the
/// `__maskrune` of the negatives marks nothing).
fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// `_CTYPE_A` (0x100).
fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

/// `_CTYPE_A | _CTYPE_D` (0x500).
fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// Calls C `strtoul` with automatic base detection on a copy terminated by NUL, since the end of the slice stands in for the NUL. Returns the value and the number of bytes consumed.
fn c_strtoul(p: &[u8]) -> (u64, usize) {
    av_core::cstr::strtoul(p, 0)
}

/// `nSCRes::StrToDEnglish` over the cursor: the slice becomes a `&str` up to the first byte that is
/// not UTF-8 (its scan stops at the first negative byte, which comes earlier).
fn str_to_d_at(p: &mut &[u8]) -> f64 {
    let s = match std::str::from_utf8(p) {
        Ok(s) => s,
        Err(e) => std::str::from_utf8(&p[..e.valid_up_to()]).unwrap_or(""),
    };
    let (v, n) = str_to_d_english(s);
    *p = &p[n.min(p.len())..];
    v
}

/// x86 NaN semantics. An invalid operation with no NaN input (0/0, inf-inf, asin(2), log(-1), sqrt(-1)) yields the x86 default NaN with the sign bit set (0xFFF8000000000000), not the positive NaN that arm64 produces.
/// If an input is NaN, the first NaN operand is returned, quieted.
/// Matches the expected results for dasin(2), log(-1), acos(2), sqrt(-1) and 0/0.
fn x86_nan(a: f64, b: f64, r: f64) -> f64 {
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f64::from_bits(a.to_bits() | 0x0008_0000_0000_0000)
    } else if b.is_nan() {
        f64::from_bits(b.to_bits() | 0x0008_0000_0000_0000)
    } else {
        f64::from_bits(0xFFF8_0000_0000_0000)
    }
}

/// One-argument function with the x86 NaN.
fn x1(x: f64, f: fn(f64) -> f64) -> f64 {
    x86_nan(x, 0.0, f(x))
}

/// Pi, as a single-precision value widened to double.
const PI_F32: f64 = 3.1415927410125732;
/// Euler's number e.
const E: f64 = 2.718281828459045;
/// Degrees-to-radians factor, single precision.
const DEG_TO_RAD: f32 = f32::from_bits(0x3c8efa35);
/// Radians-to-degrees factor, single precision.
const RAD_TO_DEG: f32 = f32::from_bits(0x42652ee1);

/// `sind`, `cosd` and `tand` convert the argument to single precision, multiply by the constant, and widen the result back to double.
fn deg(x: f64) -> f64 {
    f64::from((x.to_f32_lossy()) * DEG_TO_RAD)
}

/// `dasin`, `dacos`, `datan` and `datan2` apply the same conversion to the result, in the opposite direction.
fn to_deg(x: f64) -> f64 {
    f64::from((x.to_f32_lossy()) * RAD_TO_DEG)
}

/// Parses a signed number. Spaces are skipped. `+` and `-` recurse on what follows, and `-` negates the result.
/// After spaces: `0x` (lowercase x only) followed by digits is read with `strtoul` and truncated to 32 bits. Other digits or `.` are parsed as a decimal number. `(` starts a parenthesised expression.
/// A letter starts a name (letters, digits and `_`), matched against: pi, e, sqrt, exp, log, abs, sin, cos, tan, asin, acos, atan, sind, cosd, tand, dasin, dacos, datan, floor, ceil, sqr, pow, atan2, datan2.
/// An unknown name is an error: "Unknown function '%s'". Any other unexpected character is an error: "Bad numerical expression".
/// The transcendental functions (sin, cos, tan, asin, acos, atan, exp, log, pow, atan2 and the degree variants) use the bit-exact x86 libm implementations in `framework::x86_libm`, including their NaN behaviour. sqrt, floor, ceil and abs are computed inline.
pub fn eval_signed_number(p: &mut &[u8]) -> Result<f64, ParseError> {
    skip_spaces(p);
    match peek(p) {
        b'+' => {
            advance(p);
            return eval_signed_number(p);
        }
        b'-' => {
            advance(p);
            return Ok(-eval_signed_number(p)?);
        }
        _ => {}
    }
    skip_spaces(p);
    let c = peek(p);
    if is_digit(c) {
        if c == b'0' && p.get(1) == Some(&b'x') {
            let (v, n) = c_strtoul(p);
            *p = &p[n.min(p.len())..];
            return Ok(f64::from(v.trunc::<u32>()));
        }
        return Ok(str_to_d_at(p));
    }
    match c {
        b'(' => return eval_parentheses(p),
        b'.' => return Ok(str_to_d_at(p)),
        _ => {}
    }
    if !is_alpha(c) {
        return Err(ParseError::new("Bad numerical expression"));
    }
    let start = *p;
    advance(p);
    while peek(p) == b'_' || is_alnum(peek(p)) {
        advance(p);
    }
    let name = &start[..start.len() - p.len()];
    let one = |p: &mut &[u8], f: fn(f64) -> f64| eval_parentheses(p).map(f);
    let two = |p: &mut &[u8], f: fn(f64, f64) -> f64| {
        let (mut a, mut b) = (0.0, 0.0);
        eval_parentheses2(p, &mut a, &mut b)?;
        Ok(f(a, b))
    };
    match name {
        b"pi" => Ok(PI_F32),
        b"e" => Ok(E),
        b"sqrt" => one(p, |x| x1(x, f64::sqrt)),
        b"exp" => one(p, m::exp),
        b"log" => one(p, m::log),
        b"abs" => one(p, f64::abs),
        b"sin" => one(p, m::sin),
        b"cos" => one(p, m::cos),
        b"tan" => one(p, m::tan),
        b"asin" => one(p, m::asin),
        b"acos" => one(p, m::acos),
        b"atan" => one(p, m::atan),
        b"sind" => one(p, |x| m::sin(deg(x))),
        b"cosd" => one(p, |x| m::cos(deg(x))),
        b"tand" => one(p, |x| m::tan(deg(x))),
        b"dasin" => one(p, |x| to_deg(m::asin(x))),
        b"dacos" => one(p, |x| to_deg(m::acos(x))),
        b"datan" => one(p, |x| to_deg(m::atan(x))),
        b"floor" => one(p, f64::floor),
        b"ceil" => one(p, f64::ceil),
        b"sqr" => one(p, |x| x86_nan(x, x, x * x)),
        b"pow" => two(p, m::pow),
        b"atan2" => two(p, m::atan2),
        b"datan2" => two(p, |a, b| to_deg(m::atan2(a, b))),
        _ => Err(ParseError::new(format!("Unknown function '{}'", String::from_utf8_lossy(name)))),
    }
}

/// Parses a signed number, then handles `^` as exponentiation: `base ^ exponent`. The exponent is parsed by this same function, so `^` is right-associative. The result is computed with `pow`.
pub fn eval_factor(p: &mut &[u8]) -> Result<f64, ParseError> {
    let base = eval_signed_number(p)?;
    skip_spaces(p);
    if peek(p) == b'^' {
        advance(p);
        let e = eval_factor(p)?;
        return Ok(m::pow(base, e));
    }
    Ok(base)
}

/// Parses factors joined by `%`, `/` and `*`, evaluated left to right in double precision. `%` is computed as `a - floor(a / b) * b`.
pub fn eval_term(p: &mut &[u8]) -> Result<f64, ParseError> {
    let mut acc = eval_factor(p)?;
    loop {
        skip_spaces(p);
        match peek(p) {
            b'%' => {
                advance(p);
                let b = eval_factor(p)?;
                let q = x86_nan(acc, b, acc / b).floor();
                let m = x86_nan(q, b, q * b);
                acc = x86_nan(acc, m, acc - m);
            }
            b'/' => {
                advance(p);
                let b = eval_factor(p)?;
                acc = x86_nan(acc, b, acc / b);
            }
            b'*' => {
                advance(p);
                let b = eval_factor(p)?;
                acc = x86_nan(acc, b, acc * b);
            }
            _ => return Ok(acc),
        }
    }
}

/// Parses terms joined by `-` and `+`, evaluated left to right.
pub fn eval_expression(p: &mut &[u8]) -> Result<f64, ParseError> {
    let mut acc = eval_term(p)?;
    loop {
        skip_spaces(p);
        match peek(p) {
            b'-' => {
                advance(p);
                let b = eval_term(p)?;
                acc = x86_nan(acc, b, acc - b);
            }
            b'+' => {
                advance(p);
                let b = eval_term(p)?;
                acc = x86_nan(acc, b, acc + b);
            }
            _ => return Ok(acc),
        }
    }
}

/// The channel `c` mixed over the gray `g` with the alpha `a`: `(c*a + (a^0xff)*g) / 255` in u32
/// (`imul $0x80808081` + `shr $0x27` is the compiler's division by 255), truncated to u8 (`movzbl`).
fn blend(c: u32, a: u32, g: u32) -> u8 {
    ((c * a + (a ^ 0xff) * g) / 255).trunc::<u8>()
}

/// Fills a rect with a two-gray checkerboard. The ARGB color is mixed over light gray 224 and dark gray 192, and both results are converted to the native pixel format.
/// Does nothing unless the buffer lock with flag 0x8001 is granted. When locked, the whole rect is filled light, then 4x4 squares where `((x ^ y) & 4) != 0` are filled dark. Squares are clipped at the right and bottom edges of the rect. The buffer is then unlocked.
pub fn fill_with_transparency_grid(buf: &dyn BufferInterface, rect: &Rect, color: u32) {
    let a = color >> 24;
    let r = (color >> 16) & 0xff;
    let g = (color >> 8) & 0xff;
    let b = color & 0xff;
    let light = buf.convert_rgb_value_to_native(blend(r, a, 0xe0), blend(g, a, 0xe0), blend(b, a, 0xe0));
    let dark = buf.convert_rgb_value_to_native(blend(r, a, 0xc0), blend(g, a, 0xc0), blend(b, a, 0xc0));
    if !buf.lock(0x8001) {
        return;
    }
    buf.fill(light, rect, None);
    let mut y = rect.top;
    if y < rect.bottom {
        loop {
            let y4 = y.wrapping_add(4);
            let mut x = rect.left;
            while x < rect.right {
                if (x ^ y) & 4 != 0 {
                    let x4 = x.wrapping_add(4);
                    let cell = Rect { left: x, top: y, right: rect.right.min(x4), bottom: rect.bottom.min(y4) };
                    buf.fill_all(dark, Some(&cell));
                    x = x4;
                } else {
                    x = x.wrapping_add(4);
                }
            }
            if y4 >= rect.bottom {
                break;
            }
            y = y4;
        }
    }
    buf.unlock(0x8001);
}
