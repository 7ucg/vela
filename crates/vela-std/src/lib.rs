//! vela-std — v0 standard library: the native (Rust-backed) capabilities the
//! VM exposes to Vela programs. Pure-Vela stdlib parts come later (M2+).
//!
//! The set of native names here MUST stay in sync with `NATIVES` in
//! `vela-compiler` (that list is how the compiler decides a call is a native).

use velavm::{Value, Vm};

/// Register every v0 native into a VM. On host targets this is the full set;
/// on `wasm32` the host-only capabilities (fs/env/time/http + stdout `print`)
/// are left out — call `register_pure` and supply your own `print` bridge.
pub fn register_std(vm: &mut Vm) {
    register_pure(vm);
    #[cfg(not(target_arch = "wasm32"))]
    register_host(vm);
}

/// The host-independent natives — pure computation, no fs/env/net/clock/stdout.
/// Safe on every target, including `wasm32-unknown-unknown` in a browser.
/// Note: `print` is NOT here (it needs a stdout/console sink); register it per
/// target (native stdout via `register_host`, or a host-import bridge on wasm).
pub fn register_pure(vm: &mut Vm) {
    vm.register("to_str", Box::new(native_to_str));
    vm.register("len", Box::new(native_len));
    vm.register("push", Box::new(native_push));
    vm.register("range", Box::new(native_range));
    vm.register("upper", Box::new(native_upper));
    vm.register("lower", Box::new(native_lower));
    vm.register("split", Box::new(native_split));
    vm.register("join", Box::new(native_join));
    vm.register("contains", Box::new(native_contains));
    vm.register("index_of", Box::new(native_index_of));
    vm.register("parse_int", Box::new(native_parse_int));
    vm.register("hex_color", Box::new(native_hex_color));
    vm.register("abs", Box::new(native_abs));
    vm.register("min", Box::new(native_min));
    vm.register("max", Box::new(native_max));
    vm.register("clamp", Box::new(native_clamp));
    vm.register("sqrt", Box::new(native_sqrt));
    vm.register("sin", Box::new(native_sin));
    vm.register("cos", Box::new(native_cos));
    vm.register("tan", Box::new(native_tan));
    vm.register("asin", Box::new(native_asin));
    vm.register("acos", Box::new(native_acos));
    vm.register("atan", Box::new(native_atan));
    vm.register("atan2", Box::new(native_atan2));
    vm.register("pi", Box::new(native_pi));
    vm.register("map", Box::new(native_map));
    vm.register("set", Box::new(native_set));
    vm.register("get", Box::new(native_get));
    vm.register("has", Box::new(native_has));
    vm.register("keys", Box::new(native_keys));
    vm.register("values", Box::new(native_values));
    vm.register("json_parse", Box::new(native_json_parse));
    vm.register("json_stringify", Box::new(native_json_stringify));
    vm.register("trim", Box::new(native_trim));
    vm.register("replace", Box::new(native_replace));
    vm.register("starts_with", Box::new(native_starts_with));
    vm.register("ends_with", Box::new(native_ends_with));
    vm.register("repeat", Box::new(native_repeat));
    vm.register("pad_start", Box::new(native_pad_start));
    vm.register("pad_end", Box::new(native_pad_end));
    vm.register("floor", Box::new(native_floor));
    vm.register("ceil", Box::new(native_ceil));
    vm.register("round", Box::new(native_round));
    vm.register("pow", Box::new(native_pow));
    vm.register("to_float", Box::new(native_to_float));
    vm.register("to_int", Box::new(native_to_int));
    vm.register("reverse", Box::new(native_reverse));
    vm.register("sort", Box::new(native_sort));
    vm.register("sum", Box::new(native_sum));
    vm.register("slice", Box::new(native_slice));
    vm.register("first", Box::new(native_first));
    vm.register("last", Box::new(native_last));
    vm.register("layout", Box::new(native_layout));
    vm.register("text_width", Box::new(native_text_width));
    vm.register("text_wrap", Box::new(native_text_wrap));
    vm.register("hit_test", Box::new(native_hit_test));
    vm.register("pointer_events", Box::new(native_pointer_events));
    vm.register("pointer_route", Box::new(native_pointer_route));
    vm.register("pointer_press", Box::new(native_pointer_press));
    vm.register("pointer_release", Box::new(native_pointer_release));
    vm.register("pointer_key", Box::new(native_pointer_key));
    vm.register("scene_tree", Box::new(native_scene_tree));
    vm.register("type_of", Box::new(native_type_of));
}

/// The host-only natives: stdout `print`, fs, env, clock, sleep, http. Needs a
/// real OS — not compiled for `wasm32`.
#[cfg(not(target_arch = "wasm32"))]
pub fn register_host(vm: &mut Vm) {
    vm.register("print", Box::new(native_print));
    vm.register("read_file", Box::new(native_read_file));
    vm.register("write_file", Box::new(native_write_file));
    vm.register("file_exists", Box::new(native_file_exists));
    vm.register("env", Box::new(native_env));
    vm.register("args", Box::new(native_args));
    vm.register("now_millis", Box::new(native_now_millis));
    vm.register("sleep_ms", Box::new(native_sleep_ms));
    vm.register("http_get", Box::new(native_http_get));
    vm.register("recall", Box::new(native_recall));
    vm.register("remember", Box::new(native_remember));
}

thread_local! {
    /// A process-lifetime key→value store backing `remember`/`recall` in native
    /// runs (the web runtime keeps its own, driven by the frame loop). Lets a
    /// program hold implicit state across calls without threading it — e.g. the
    /// active theme that `uitheme.vl`'s `set_theme`/`color_token` read.
    static STORE: std::cell::RefCell<std::collections::HashMap<String, Value>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The native names, for the compiler's call resolver. Keep in sync with above
/// AND with `NATIVE_NAMES` in `vela-compiler`.
pub const NATIVE_NAMES: &[&str] = &[
    "print",
    "to_str",
    "len",
    "push",
    "range",
    "upper",
    "lower",
    "split",
    "join",
    "contains",
    "index_of",
    "parse_int",
    "hex_color",
    "abs",
    "min",
    "max",
    "clamp",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "pi",
    "map",
    "set",
    "get",
    "has",
    "keys",
    "values",
    "read_file",
    "write_file",
    "file_exists",
    "env",
    "args",
    "json_parse",
    "json_stringify",
    "now_millis",
    "sleep_ms",
    "http_get",
    "recall",
    "remember",
    "trim",
    "replace",
    "starts_with",
    "ends_with",
    "repeat",
    "pad_start",
    "pad_end",
    "floor",
    "ceil",
    "round",
    "pow",
    "to_float",
    "to_int",
    "reverse",
    "sort",
    "sum",
    "slice",
    "first",
    "last",
    "layout",
    "text_width",
    "text_wrap",
    "hit_test",
    "pointer_events",
    "pointer_route",
    "pointer_press",
    "pointer_release",
    "pointer_key",
    "scene_tree",
    "type_of",
];

fn as_str(v: Option<&Value>, who: &str) -> Result<String, String> {
    match v {
        Some(Value::Str(s)) => Ok((**s).clone()),
        _ => Err(format!("{who} expects a Str")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_print(args: &[Value]) -> Result<Value, String> {
    let line = args
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    println!("{line}");
    Ok(Value::Unit)
}

fn native_to_str(args: &[Value]) -> Result<Value, String> {
    let v = args.first().ok_or("to_str expects 1 argument")?;
    Ok(Value::str(v.to_string()))
}

fn native_len(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => Ok(Value::Int(xs.borrow().len() as i64)),
        Some(Value::Map(m)) => Ok(Value::Int(m.borrow().len() as i64)),
        Some(Value::Str(s)) => Ok(Value::Int(s.chars().count() as i64)),
        _ => Err("len expects a List, Map or Str".into()),
    }
}

fn native_push(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => {
            let item = args.get(1).cloned().unwrap_or(Value::Unit);
            xs.borrow_mut().push(item);
            Ok(Value::Unit)
        }
        _ => Err("push expects (List, value)".into()),
    }
}

/// `range(end)` → 0..end, `range(start, end)` → start..end (end exclusive).
fn native_range(args: &[Value]) -> Result<Value, String> {
    let (start, end) = match args {
        [Value::Int(e)] => (0, *e),
        [Value::Int(s), Value::Int(e)] => (*s, *e),
        _ => return Err("range expects (Int) or (Int, Int)".into()),
    };
    let items = (start..end).map(Value::Int).collect();
    Ok(Value::list(items))
}

fn native_upper(args: &[Value]) -> Result<Value, String> {
    Ok(Value::str(as_str(args.first(), "upper")?.to_uppercase()))
}

fn native_lower(args: &[Value]) -> Result<Value, String> {
    Ok(Value::str(as_str(args.first(), "lower")?.to_lowercase()))
}

fn native_split(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "split")?;
    let sep = as_str(args.get(1), "split")?;
    let parts = if sep.is_empty() {
        s.chars().map(|c| Value::str(c.to_string())).collect()
    } else {
        s.split(&sep).map(Value::str).collect()
    };
    Ok(Value::list(parts))
}

fn native_join(args: &[Value]) -> Result<Value, String> {
    let sep = as_str(args.get(1), "join")?;
    match args.first() {
        Some(Value::List(xs)) => {
            let joined = xs
                .borrow()
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(&sep);
            Ok(Value::str(joined))
        }
        _ => Err("join expects (List, Str)".into()),
    }
}

fn native_contains(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "contains")?;
    let sub = as_str(args.get(1), "contains")?;
    Ok(Value::Bool(s.contains(&sub)))
}

/// `index_of(haystack, needle)` → `Some(i)` of the first match, else `None`.
/// For a List: the first element equal to `needle`. For a Str: the character
/// index of the first occurrence of the substring `needle` (char-based, like
/// `len`, so it stays correct with multi-byte characters).
fn native_index_of(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => {
            let needle = args.get(1).ok_or("index_of expects (list, element)")?;
            let pos = xs.borrow().iter().position(|e| e == needle);
            Ok(pos
                .map(|i| Value::some(Value::Int(i as i64)))
                .unwrap_or_else(Value::none))
        }
        Some(Value::Str(s)) => {
            let sub = as_str(args.get(1), "index_of")?;
            let ci = s.find(&sub).map(|b| s[..b].chars().count());
            Ok(ci
                .map(|i| Value::some(Value::Int(i as i64)))
                .unwrap_or_else(Value::none))
        }
        _ => Err("index_of expects a List or Str as its first argument".into()),
    }
}

fn native_trim(args: &[Value]) -> Result<Value, String> {
    Ok(Value::str(as_str(args.first(), "trim")?.trim().to_string()))
}

fn native_replace(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "replace")?;
    let from = as_str(args.get(1), "replace")?;
    let to = as_str(args.get(2), "replace")?;
    Ok(Value::str(s.replace(&from, &to)))
}

fn native_starts_with(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "starts_with")?;
    let p = as_str(args.get(1), "starts_with")?;
    Ok(Value::Bool(s.starts_with(&p)))
}

fn native_ends_with(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "ends_with")?;
    let p = as_str(args.get(1), "ends_with")?;
    Ok(Value::Bool(s.ends_with(&p)))
}

fn native_repeat(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "repeat")?;
    match args.get(1) {
        Some(Value::Int(n)) if *n >= 0 => Ok(Value::str(s.repeat(*n as usize))),
        _ => Err("repeat expects (Str, non-negative Int)".into()),
    }
}

/// `pad_start(s, width, fill)` → `s` left-padded with the single character
/// `fill` to at least `width` characters (char-based, like `len`); returned
/// unchanged if it is already that long.
fn native_pad_start(args: &[Value]) -> Result<Value, String> {
    pad(args, "pad_start", true)
}

/// `pad_end(s, width, fill)` → `s` right-padded with `fill` to `width` chars.
fn native_pad_end(args: &[Value]) -> Result<Value, String> {
    pad(args, "pad_end", false)
}

/// Shared pad: `(Str, non-negative Int width, single-char Str fill)`.
fn pad(args: &[Value], who: &str, start: bool) -> Result<Value, String> {
    let s = as_str(args.first(), who)?;
    let width = match args.get(1) {
        Some(Value::Int(n)) if *n >= 0 => *n as usize,
        _ => {
            return Err(format!(
                "{who} expects (Str, non-negative Int, single-char Str)"
            ))
        }
    };
    let fill = as_str(args.get(2), who)?;
    let mut it = fill.chars();
    let fc = match (it.next(), it.next()) {
        (Some(c), None) => c,
        _ => return Err(format!("{who}: fill must be exactly one character")),
    };
    let len = s.chars().count();
    if len >= width {
        return Ok(Value::str(s));
    }
    let padding = fc.to_string().repeat(width - len);
    Ok(Value::str(if start {
        format!("{padding}{s}")
    } else {
        format!("{s}{padding}")
    }))
}

/// Float → Int with the VM's "no silent corruption" rule: a non-finite
/// (NaN/±Inf) or out-of-Int-range value is a runtime error, not a silent `0`
/// or saturated `i64::MIN`/`MAX` (which is what a bare `x as i64` would give).
/// `x` must already be integer-valued (callers round first); conversion then
/// truncates toward zero, which is exact for an in-range integer-valued float.
fn float_to_int(x: f64, who: &str) -> Result<i64, String> {
    const LIMIT: f64 = 9_223_372_036_854_775_808.0; // 2^63
    if !x.is_finite() || x >= LIMIT || x < -LIMIT {
        return Err(format!("{who}: {x} has no Int value"));
    }
    Ok(x as i64)
}

fn native_floor(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(Value::Int(float_to_int(x.floor(), "floor")?)),
        Some(Value::Int(n)) => Ok(Value::Int(*n)),
        _ => Err("floor expects a number".into()),
    }
}

fn native_ceil(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(Value::Int(float_to_int(x.ceil(), "ceil")?)),
        Some(Value::Int(n)) => Ok(Value::Int(*n)),
        _ => Err("ceil expects a number".into()),
    }
}

fn native_round(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(Value::Int(float_to_int(x.round(), "round")?)),
        Some(Value::Int(n)) => Ok(Value::Int(*n)),
        _ => Err("round expects a number".into()),
    }
}

/// `pow(base, exp)` → Int**Int (exp>=0) or Float**Float.
fn native_pow(args: &[Value]) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::Int(b)), Some(Value::Int(e))) if *e >= 0 => {
            // checked, like VM Int arithmetic: overflow is an error, not a
            // silent wraparound or a debug-build panic.
            let exp = u32::try_from(*e).map_err(|_| "pow exponent too large")?;
            Ok(Value::Int(b.checked_pow(exp).ok_or("integer overflow")?))
        }
        (Some(Value::Float(b)), Some(Value::Float(e))) => Ok(Value::Float(b.powf(*e))),
        _ => Err("pow expects (Int, Int>=0) or (Float, Float)".into()),
    }
}

fn native_to_float(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Int(n)) => Ok(Value::Float(*n as f64)),
        Some(Value::Float(x)) => Ok(Value::Float(*x)),
        _ => Err("to_float expects a number".into()),
    }
}

/// `to_int(x)` → truncates a Float toward zero; passes an Int through.
fn native_to_int(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(Value::Int(float_to_int(x.trunc(), "to_int")?)),
        Some(Value::Int(n)) => Ok(Value::Int(*n)),
        _ => Err("to_int expects a number".into()),
    }
}

/// `parse_int(str)` → `Some(Int)` or `None`.
fn native_parse_int(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "parse_int")?;
    match s.trim().parse::<i64>() {
        Ok(n) => Ok(Value::some(Value::Int(n))),
        Err(_) => Ok(Value::none()),
    }
}

fn native_abs(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        // checked: abs(i64::MIN) has no i64 result — an error, not a panic.
        Some(Value::Int(n)) => Ok(Value::Int(n.checked_abs().ok_or("integer overflow")?)),
        Some(Value::Float(x)) => Ok(Value::Float(x.abs())),
        _ => Err("abs expects a number".into()),
    }
}

/// `hex_color("#rrggbb")` → `[r, g, b, 255]`, the rgba Int list the `layout`
/// native wants — so hex design tokens can style the scene directly. Accepts
/// `#rgb`, `#rrggbb`, `#rrggbbaa`, with or without the leading `#`.
fn native_hex_color(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "hex_color")?;
    let h = s.strip_prefix('#').unwrap_or(&s);
    let bad = || format!("hex_color: expected #rgb/#rrggbb/#rrggbbaa, got `{s}`");
    if !h.is_ascii() {
        return Err(bad());
    }
    let byte = |slice: &str| u8::from_str_radix(slice, 16).map_err(|_| bad());
    let (r, g, b, a) = match h.len() {
        // #rgb shorthand: each nibble doubled (0xF -> 0xFF)
        3 => {
            let nib = |c: &str| u8::from_str_radix(c, 16).map(|v| v * 17).map_err(|_| bad());
            (nib(&h[0..1])?, nib(&h[1..2])?, nib(&h[2..3])?, 255)
        }
        6 => (byte(&h[0..2])?, byte(&h[2..4])?, byte(&h[4..6])?, 255),
        8 => (
            byte(&h[0..2])?,
            byte(&h[2..4])?,
            byte(&h[4..6])?,
            byte(&h[6..8])?,
        ),
        _ => return Err(bad()),
    };
    Ok(Value::list(
        [r, g, b, a].iter().map(|v| Value::Int(*v as i64)).collect(),
    ))
}

fn native_min(args: &[Value]) -> Result<Value, String> {
    num_pick(args, "min", true)
}

fn native_max(args: &[Value]) -> Result<Value, String> {
    num_pick(args, "max", false)
}

/// `clamp(x, lo, hi)` → x confined to `[lo, hi]` (all three the same number
/// kind). With `lo > hi` the upper bound wins, matching `x.max(lo).min(hi)`.
fn native_clamp(args: &[Value]) -> Result<Value, String> {
    match (args.first(), args.get(1), args.get(2)) {
        (Some(Value::Int(x)), Some(Value::Int(lo)), Some(Value::Int(hi))) => {
            Ok(Value::Int((*x).max(*lo).min(*hi)))
        }
        (Some(Value::Float(x)), Some(Value::Float(lo)), Some(Value::Float(hi))) => {
            Ok(Value::Float(x.max(*lo).min(*hi)))
        }
        _ => Err("clamp expects three numbers of the same kind (x, lo, hi)".into()),
    }
}

fn num_pick(args: &[Value], who: &str, want_min: bool) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::Int(a)), Some(Value::Int(b))) => {
            Ok(Value::Int(if (a < b) == want_min { *a } else { *b }))
        }
        (Some(Value::Float(a)), Some(Value::Float(b))) => {
            Ok(Value::Float(if (a < b) == want_min { *a } else { *b }))
        }
        _ => Err(format!("{who} expects two numbers of the same kind")),
    }
}

fn native_sqrt(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(Value::Float(x.sqrt())),
        Some(Value::Int(n)) => Ok(Value::Float((*n as f64).sqrt())),
        _ => Err("sqrt expects a number".into()),
    }
}

/// Read one numeric argument (Int or Float) as f64, for the trig natives.
fn num_arg(args: &[Value], name: &str) -> Result<f64, String> {
    match args.first() {
        Some(Value::Float(x)) => Ok(*x),
        Some(Value::Int(n)) => Ok(*n as f64),
        _ => Err(format!("{name} expects a number")),
    }
}

fn native_sin(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "sin")?.sin()))
}
fn native_cos(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "cos")?.cos()))
}
fn native_tan(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "tan")?.tan()))
}
fn native_asin(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "asin")?.asin()))
}
fn native_acos(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "acos")?.acos()))
}
fn native_atan(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(num_arg(args, "atan")?.atan()))
}
fn native_atan2(args: &[Value]) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(y), Some(x)) => {
            let yf = num_arg(std::slice::from_ref(y), "atan2")?;
            let xf = num_arg(std::slice::from_ref(x), "atan2")?;
            Ok(Value::Float(yf.atan2(xf)))
        }
        _ => Err("atan2 expects (y, x)".into()),
    }
}
/// π as a Float — `pi()` (nullary), to avoid sprinkling 3.14159… literals.
fn native_pi(_args: &[Value]) -> Result<Value, String> {
    Ok(Value::Float(std::f64::consts::PI))
}

/// `map()` → a new empty map.
fn native_map(_args: &[Value]) -> Result<Value, String> {
    Ok(Value::map(Vec::new()))
}

/// `set(m, k, v)` → insert or replace; returns Unit.
fn native_set(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Map(m)) => {
            let k = args.get(1).cloned().unwrap_or(Value::Unit);
            let v = args.get(2).cloned().unwrap_or(Value::Unit);
            let mut m = m.borrow_mut();
            match m.iter_mut().find(|(ek, _)| *ek == k) {
                Some(slot) => slot.1 = v,
                None => m.push((k, v)),
            }
            Ok(Value::Unit)
        }
        _ => Err("set expects (Map, key, value)".into()),
    }
}

/// `get(m, k)` → `Some(v)` or `None`.
fn native_get(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Map(m)) => {
            let k = args.get(1).cloned().unwrap_or(Value::Unit);
            let found = m
                .borrow()
                .iter()
                .find(|(ek, _)| *ek == k)
                .map(|(_, v)| v.clone());
            Ok(found.map(Value::some).unwrap_or_else(Value::none))
        }
        _ => Err("get expects (Map, key)".into()),
    }
}

fn native_has(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Map(m)) => {
            let k = args.get(1).cloned().unwrap_or(Value::Unit);
            Ok(Value::Bool(m.borrow().iter().any(|(ek, _)| *ek == k)))
        }
        _ => Err("has expects (Map, key)".into()),
    }
}

fn native_keys(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Map(m)) => Ok(Value::list(
            m.borrow().iter().map(|(k, _)| k.clone()).collect(),
        )),
        _ => Err("keys expects a Map".into()),
    }
}

fn native_values(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Map(m)) => Ok(Value::list(
            m.borrow().iter().map(|(_, v)| v.clone()).collect(),
        )),
        _ => Err("values expects a Map".into()),
    }
}

// --- list operations ---

fn native_reverse(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => {
            let mut v = xs.borrow().clone();
            v.reverse();
            Ok(Value::list(v))
        }
        _ => Err("reverse expects a List".into()),
    }
}

/// `sort(xs)` → a new sorted List; homogeneous Int or Str lists only.
fn native_sort(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => {
            let mut v = xs.borrow().clone();
            let all_int = v.iter().all(|x| matches!(x, Value::Int(_)));
            let all_str = v.iter().all(|x| matches!(x, Value::Str(_)));
            if all_int {
                v.sort_by_key(|x| match x {
                    Value::Int(n) => *n,
                    _ => unreachable!(),
                });
            } else if all_str {
                v.sort_by(|a, b| match (a, b) {
                    (Value::Str(a), Value::Str(b)) => a.cmp(b),
                    _ => unreachable!(),
                });
            } else {
                return Err("sort expects a List of all Ints or all Strs".into());
            }
            Ok(Value::list(v))
        }
        _ => Err("sort expects a List".into()),
    }
}

/// `sum(xs)` → Int sum of an Int list, or Float sum of a Float list.
fn native_sum(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => {
            let xs = xs.borrow();
            if xs.iter().all(|x| matches!(x, Value::Float(_))) {
                let s: f64 = xs
                    .iter()
                    .map(|x| match x {
                        Value::Float(f) => *f,
                        _ => 0.0,
                    })
                    .sum();
                Ok(Value::Float(s))
            } else {
                let mut s: i64 = 0;
                for x in xs.iter() {
                    match x {
                        Value::Int(n) => s += n,
                        _ => return Err("sum expects a List of all Ints or all Floats".into()),
                    }
                }
                Ok(Value::Int(s))
            }
        }
        _ => Err("sum expects a List".into()),
    }
}

/// `slice(xs, start, end)` → new List of `xs[start..end]` (clamped, end exclusive).
fn native_slice(args: &[Value]) -> Result<Value, String> {
    match (args.first(), args.get(1), args.get(2)) {
        (Some(Value::List(xs)), Some(Value::Int(s)), Some(Value::Int(e))) => {
            let xs = xs.borrow();
            let n = xs.len() as i64;
            let norm = |i: i64| -> usize { (if i < 0 { i + n } else { i }).clamp(0, n) as usize };
            let (a, b) = (norm(*s), norm(*e));
            let out = if a < b { xs[a..b].to_vec() } else { Vec::new() };
            Ok(Value::list(out))
        }
        _ => Err("slice expects (List, Int, Int)".into()),
    }
}

/// `first(xs)` → `Some(head)` or `None`.
fn native_first(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => Ok(xs
            .borrow()
            .first()
            .cloned()
            .map(Value::some)
            .unwrap_or_else(Value::none)),
        _ => Err("first expects a List".into()),
    }
}

/// `last(xs)` → `Some(tail)` or `None`.
fn native_last(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::List(xs)) => Ok(xs
            .borrow()
            .last()
            .cloned()
            .map(Value::some)
            .unwrap_or_else(Value::none)),
        _ => Err("last expects a List".into()),
    }
}

// --- fs / env: filesystem and environment capabilities ---

/// `read_file(path)` → `Ok(contents)` or `Err(message)`.
#[cfg(not(target_arch = "wasm32"))]
fn native_read_file(args: &[Value]) -> Result<Value, String> {
    let path = as_str(args.first(), "read_file")?;
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(Value::ok(Value::str(s))),
        Err(e) => Ok(Value::err(Value::str(e.to_string()))),
    }
}

/// `write_file(path, contents)` → `Ok(Unit)` or `Err(message)`.
#[cfg(not(target_arch = "wasm32"))]
fn native_write_file(args: &[Value]) -> Result<Value, String> {
    let path = as_str(args.first(), "write_file")?;
    let contents = as_str(args.get(1), "write_file")?;
    match std::fs::write(&path, contents) {
        Ok(()) => Ok(Value::ok(Value::Unit)),
        Err(e) => Ok(Value::err(Value::str(e.to_string()))),
    }
}

/// `file_exists(path)` → Bool.
#[cfg(not(target_arch = "wasm32"))]
fn native_file_exists(args: &[Value]) -> Result<Value, String> {
    let path = as_str(args.first(), "file_exists")?;
    Ok(Value::Bool(std::path::Path::new(&path).exists()))
}

/// `env(name)` → `Some(value)` or `None`.
#[cfg(not(target_arch = "wasm32"))]
fn native_env(args: &[Value]) -> Result<Value, String> {
    let name = as_str(args.first(), "env")?;
    match std::env::var(&name) {
        Ok(v) => Ok(Value::some(Value::str(v))),
        Err(_) => Ok(Value::none()),
    }
}

/// `args()` → the program's command-line arguments as a `List<Str>` (the args
/// after the file in `vela run <file> [args…]`, or a standalone binary's own
/// args). The CLI hands them over via the `VELA_ARGV` env var, newline-joined,
/// keeping this native stateless (ADR 0007, same env-bridge as `env`); an
/// empty/unset value is an empty list.
///
/// A newline *inside* an argument is escaped by the CLI (`\` → `\\`, newline →
/// `\n`) so it survives the newline join; this decoder mirrors that escaping
/// (see `encode_argv` in `vela-cli`), so such arguments round-trip rather than
/// splitting in two. (Env values can't carry a NUL, hence the escaped-newline
/// scheme rather than a NUL separator.)
#[cfg(not(target_arch = "wasm32"))]
fn native_args(_args: &[Value]) -> Result<Value, String> {
    let raw = std::env::var("VELA_ARGV").unwrap_or_default();
    let items = if raw.is_empty() {
        Vec::new()
    } else {
        raw.split('\n')
            .map(|s| Value::str(unescape_argv(s)))
            .collect()
    };
    Ok(Value::list(items))
}

/// Reverse `vela-cli`'s per-argument escaping: `\\` → `\`, `\n` → newline, a
/// trailing lone `\` kept as-is. Real newlines never reach here (they are the
/// argument separators, split off before this is called).
#[cfg(not(target_arch = "wasm32"))]
fn unescape_argv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// --- json: parse / stringify, bridging JSON <-> Vela values ---

/// `json_parse(str)` → `Ok(value)` or `Err(message)`. Objects become Maps,
/// arrays Lists, null becomes Unit.
fn native_json_parse(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "json_parse")?;
    match serde_json::from_str::<serde_json::Value>(&s) {
        Ok(j) => Ok(Value::ok(json_to_value(j))),
        Err(e) => Ok(Value::err(Value::str(e.to_string()))),
    }
}

/// `json_stringify(value)` → compact JSON Str. Errors (aborts) on a value that
/// has no JSON representation (enum, function, closure).
fn native_json_stringify(args: &[Value]) -> Result<Value, String> {
    let v = args.first().ok_or("json_stringify expects 1 argument")?;
    let j = value_to_json(v)?;
    Ok(Value::str(j.to_string()))
}

// --- time: clock + sleep ---

/// `now_millis()` → milliseconds since the Unix epoch, as an Int.
#[cfg(not(target_arch = "wasm32"))]
fn native_now_millis(_args: &[Value]) -> Result<Value, String> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as i64;
    Ok(Value::Int(ms))
}

/// `recall(key, default)` → the value stored under `key`, or `default` if none.
/// A process-lifetime in-memory store (see `STORE`); `key` must be a string.
#[cfg(not(target_arch = "wasm32"))]
fn native_recall(args: &[Value]) -> Result<Value, String> {
    match args {
        [Value::Str(k), d] => Ok(STORE
            .with(|s| s.borrow().get(k.as_str()).cloned())
            .unwrap_or_else(|| d.clone())),
        _ => Err("recall(key, default): key must be a string".into()),
    }
}

/// `remember(key, value)` → store `value` under `key` and return it. Persists for
/// the lifetime of the process (`STORE`); `key` must be a string.
#[cfg(not(target_arch = "wasm32"))]
fn native_remember(args: &[Value]) -> Result<Value, String> {
    match args {
        [Value::Str(k), v] => {
            STORE.with(|s| s.borrow_mut().insert(k.to_string(), v.clone()));
            Ok(v.clone())
        }
        _ => Err("remember(key, value): key must be a string".into()),
    }
}

/// `sleep_ms(n)` → park for n milliseconds; returns Unit. The VM intercepts this
/// name as a cooperative builtin (it yields the task to the scheduler so other
/// tasks run while it waits), so this native body is only a blocking fallback for
/// a context without the scheduler. Kept registered so the name resolves.
#[cfg(not(target_arch = "wasm32"))]
fn native_sleep_ms(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(Value::Int(n)) if *n >= 0 => {
            std::thread::sleep(std::time::Duration::from_millis(*n as u64));
            Ok(Value::Unit)
        }
        _ => Err("sleep_ms expects a non-negative Int".into()),
    }
}

// --- http: minimal blocking GET client ---
// shortcut: plain HTTP/1.1 over TCP, `http://` only (no TLS/https), no redirects.
// Upgrade to a TLS-capable client (ureq/rustls) when https is needed.

/// `http_get(url)` → `Ok(body)` on a 2xx response, else `Err(message)`.
#[cfg(not(target_arch = "wasm32"))]
fn native_http_get(args: &[Value]) -> Result<Value, String> {
    let url = as_str(args.first(), "http_get")?;
    Ok(match http_get_impl(&url) {
        Ok(body) => Value::ok(Value::str(body)),
        Err(e) => Value::err(Value::str(e)),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn http_get_impl(url: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let rest = url
        .strip_prefix("http://")
        .ok_or("http_get: only http:// URLs are supported")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "http_get: bad port")?),
        None => (authority, 80),
    };

    let mut stream = std::net::TcpStream::connect((host, port)).map_err(|e| e.to_string())?;
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: vela\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;

    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("http_get: malformed response (no header/body split)")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = String::from_utf8_lossy(&raw[split + 4..]).into_owned();

    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or("http_get: malformed status line")?;
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(format!("http_get: HTTP {status}"))
    }
}

// --- velora: lay out a scene description into draw commands ---
// A scene node is a Map: {"type":"text","content":Str,"w":Int,"h":Int} or
// {"type":"row"|"col","gap":Int,"pad":Int,"color":[r,g,b,a],"children":[...]}.

/// `text_width(content, size)` → the pixel width `content` needs at font pixel
/// size `size`, the widest line (split on `\n`), using the same monospace metric
/// the renderer draws with. Lets UI code size a label/button to its text instead
/// of hand-measuring.
fn native_text_width(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "text_width")?;
    let size = match args.get(1) {
        Some(Value::Float(x)) => *x,
        Some(Value::Int(n)) => *n as f64,
        _ => return Err("text_width(content, size): size must be a number".into()),
    };
    Ok(Value::Float(
        velora_engine::text_width(&s, size as f32) as f64
    ))
}

/// `text_wrap(content, max_width, size)` → the lines `content` wraps into to fit
/// `max_width` pixels at font pixel size `size` (greedy word wrap, honoring
/// existing `\n` and hard-breaking an over-wide word), using the same monospace
/// metric the renderer draws with. A `List` of line `Str`s — the companion to
/// `text_width` for laying out multi-line labels.
fn native_text_wrap(args: &[Value]) -> Result<Value, String> {
    let s = as_str(args.first(), "text_wrap")?;
    let num = |v: Option<&Value>| -> Result<f32, String> {
        match v {
            Some(Value::Float(x)) => Ok(*x as f32),
            Some(Value::Int(n)) => Ok(*n as f32),
            _ => Err(
                "text_wrap(content, max_width, size): max_width and size must be numbers".into(),
            ),
        }
    };
    let max_w = num(args.get(1))?;
    let size = num(args.get(2))?;
    let lines = velora_engine::wrap_lines(&s, size, max_w)
        .into_iter()
        .map(Value::str)
        .collect();
    Ok(Value::list(lines))
}

/// `layout(scene)` → a List of draw-command Maps (`fill`/`text`).
fn native_layout(args: &[Value]) -> Result<Value, String> {
    let scene = args.first().ok_or("layout expects a scene map")?;
    let node = scene_to_node(scene)?;
    let cmds = velora_engine::layout(&node);
    Ok(Value::list(cmds.iter().map(cmd_to_value).collect()))
}

/// Lay a scene value out and serialize its draw commands to a JSON array string
/// (each a `{"cmd":…,"x":…,…}` object). This is what a non-Rust paint target
/// consumes — e.g. the web build's canvas painter. `Err` if `scene` isn't a
/// scene map.
pub fn layout_json(scene: &Value) -> Result<String, String> {
    let node = scene_to_node(scene)?;
    let cmds = velora_engine::layout(&node);
    let list = Value::list(cmds.iter().map(cmd_to_value).collect());
    serde_json::to_string(&value_to_json(&list)?).map_err(|e| e.to_string())
}

/// `hit_test(scene, x, y)` → `Some([i, j, ...])` index path to the deepest node
/// under the point (empty list = the root), or `None` if outside. Routes
/// pointer events to widgets.
fn native_hit_test(args: &[Value]) -> Result<Value, String> {
    let scene = args.first().ok_or("hit_test expects (scene, x, y)")?;
    let node = scene_to_node(scene)?;
    let x = as_f32(args.get(1).ok_or("hit_test needs an x")?)?;
    let y = as_f32(args.get(2).ok_or("hit_test needs a y")?)?;
    match velora_engine::hit_test(&node, x, y) {
        Some(path) => Ok(Value::some(Value::list(
            path.into_iter().map(|i| Value::Int(i as i64)).collect(),
        ))),
        None => Ok(Value::none()),
    }
}

/// Decode a hover-path argument into `Option<Vec<usize>>`: accepts an
/// `Option<List<Int>>` (what `hit_test` returns), a bare `List<Int>`, or `Unit`
/// (= no hover).
fn decode_path(v: &Value) -> Result<Option<Vec<usize>>, String> {
    match v {
        Value::Unit => Ok(None),
        Value::Enum(e) if e.enum_name == "Option" => match e.variant.as_str() {
            "None" => Ok(None),
            "Some" => decode_path(e.payload.first().ok_or("Some without payload")?),
            _ => Err("pointer_events: expected an Option path".into()),
        },
        Value::List(xs) => {
            let path = xs
                .borrow()
                .iter()
                .map(|e| match e {
                    Value::Int(n) if *n >= 0 => Ok(*n as usize),
                    _ => {
                        Err("pointer_events: path must be a List of non-negative Ints".to_string())
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Some(path))
        }
        _ => Err("pointer_events: expected a path (Option<List<Int>>, List, or Unit)".into()),
    }
}

/// `pointer_events(old, new)` → the DOM-ordered enter/leave events for a hover
/// change from path `old` to path `new`, as a List of `{"kind", "path"}` Maps.
/// Stateless: the caller keeps its own hover (e.g. from `hit_test`). The full
/// stateful router (capture/focus) needs a VM handle mechanism — see TODO.
fn native_pointer_events(args: &[Value]) -> Result<Value, String> {
    let old = decode_path(args.first().ok_or("pointer_events expects (old, new)")?)?;
    let new = decode_path(args.get(1).ok_or("pointer_events needs a new path")?)?;
    Ok(events_to_value(velora_engine::hover_diff(
        old.as_deref(),
        new.as_deref(),
    )))
}

/// A list of engine pointer events as `{"kind", "path"}` Maps (DOM order kept).
fn events_to_value(events: Vec<velora_engine::PointerEvent>) -> Value {
    let out = events
        .into_iter()
        .map(|e| {
            use velora_engine::PointerEvent::{Enter, Leave, Move};
            let (kind, path) = match e {
                Enter(p) => ("enter", p),
                Leave(p) => ("leave", p),
                Move(p) => ("move", p),
            };
            Value::map(vec![
                (Value::str("kind"), Value::str(kind)),
                (
                    Value::str("path"),
                    Value::list(path.into_iter().map(|i| Value::Int(i as i64)).collect()),
                ),
            ])
        })
        .collect();
    Value::list(out)
}

/// Encode an optional node path as `Some([i,…])` / `None`.
fn path_to_value(path: Option<&[usize]>) -> Value {
    match path {
        Some(p) => Value::some(Value::list(
            p.iter().map(|i| Value::Int(*i as i64)).collect(),
        )),
        None => Value::none(),
    }
}

/// Rebuild an engine `Pointer` from a router-state Map (`hover`/`focus`/
/// `captured` fields, each an `Option<List<Int>>`; a missing field = none).
fn pointer_from_state(state: &Value) -> Result<velora_engine::Pointer, String> {
    let field = |k: &str| match map_field(state, k) {
        Some(v) => decode_path(&v),
        None => Ok(None),
    };
    Ok(velora_engine::Pointer::from_parts(
        field("hover")?,
        field("focus")?,
        field("captured")?,
    ))
}

/// Serialize an engine `Pointer` back into a router-state Map.
fn pointer_to_state(p: &velora_engine::Pointer) -> Value {
    Value::map(vec![
        (Value::str("hover"), path_to_value(p.hover())),
        (Value::str("focus"), path_to_value(p.focused())),
        (Value::str("captured"), path_to_value(p.captured())),
    ])
}

/// `pointer_route(state, scene, x, y)` → `{"state", "events"}`: move the pointer.
/// Stateful routing by explicit state threading (no VM handle): the program
/// keeps the returned `state` Map (`hover`/`focus`/`captured`) and passes it
/// back each call. While a node holds capture (after `pointer_press`), a move
/// emits a single `move` event for the captured node and leaves hover unchanged
/// (drag semantics); otherwise it emits the enter/leave hover change.
fn native_pointer_route(args: &[Value]) -> Result<Value, String> {
    let state = args
        .first()
        .ok_or("pointer_route expects (state, scene, x, y)")?;
    let scene = args.get(1).ok_or("pointer_route needs a scene")?;
    let x = as_f32(args.get(2).ok_or("pointer_route needs an x")?)?;
    let y = as_f32(args.get(3).ok_or("pointer_route needs a y")?)?;
    let mut p = pointer_from_state(state)?;
    let node = scene_to_node(scene)?;
    let events = p.moved(&node, x, y);
    Ok(Value::map(vec![
        (Value::str("state"), pointer_to_state(&p)),
        (Value::str("events"), events_to_value(events)),
    ]))
}

/// `pointer_key(state)` → the node path a keyboard event routes to (the focused
/// node, set by the last in-bounds `pointer_press`), as `Some([i,…])`/`None`.
/// Keys go to focus; the program handles the key itself against this target.
fn native_pointer_key(args: &[Value]) -> Result<Value, String> {
    let state = args.first().ok_or("pointer_key expects (state)")?;
    let p = pointer_from_state(state)?;
    Ok(path_to_value(p.key_target()))
}

/// `pointer_press(state, scene, x, y)` → `{"state", "hit"}`: press at a point —
/// if a node is hit it becomes `focus` and starts capturing the pointer. `hit`
/// is `Some(path)`/`None`.
fn native_pointer_press(args: &[Value]) -> Result<Value, String> {
    let state = args
        .first()
        .ok_or("pointer_press expects (state, scene, x, y)")?;
    let scene = args.get(1).ok_or("pointer_press needs a scene")?;
    let x = as_f32(args.get(2).ok_or("pointer_press needs an x")?)?;
    let y = as_f32(args.get(3).ok_or("pointer_press needs a y")?)?;
    let mut p = pointer_from_state(state)?;
    let node = scene_to_node(scene)?;
    let hit = p.press(&node, x, y);
    Ok(Value::map(vec![
        (Value::str("state"), pointer_to_state(&p)),
        (Value::str("hit"), path_to_value(hit.as_deref())),
    ]))
}

/// `pointer_release(state, scene, x, y)` → `{"state", "events"}`: release
/// capture and re-sync hover to the geometry at the point, returning the
/// reconciling enter/leave events.
fn native_pointer_release(args: &[Value]) -> Result<Value, String> {
    let state = args
        .first()
        .ok_or("pointer_release expects (state, scene, x, y)")?;
    let scene = args.get(1).ok_or("pointer_release needs a scene")?;
    let x = as_f32(args.get(2).ok_or("pointer_release needs an x")?)?;
    let y = as_f32(args.get(3).ok_or("pointer_release needs a y")?)?;
    let mut p = pointer_from_state(state)?;
    let node = scene_to_node(scene)?;
    let events = p.release(&node, x, y);
    Ok(Value::map(vec![
        (Value::str("state"), pointer_to_state(&p)),
        (Value::str("events"), events_to_value(events)),
    ]))
}

fn map_field(v: &Value, key: &str) -> Option<Value> {
    match v {
        Value::Map(m) => m
            .borrow()
            .iter()
            .find(|(k, _)| matches!(k, Value::Str(s) if s.as_str() == key))
            .map(|(_, val)| val.clone()),
        _ => None,
    }
}

fn as_f32(v: &Value) -> Result<f32, String> {
    match v {
        Value::Int(n) => Ok(*n as f32),
        Value::Float(x) => Ok(*x as f32),
        _ => Err("expected a number".into()),
    }
}

/// Convert a Vela scene description (a `Map` tree: `{"type":"col"/"row"/"text"/
/// "image", ...}`) into a `velora_engine::Node`. Public so a host (e.g.
/// `vela-host`) can render the scene a `.vl` program returns.
pub fn scene_to_node(v: &Value) -> Result<velora_engine::Node, String> {
    use velora_engine::{Dir, Node, Style};
    let ty = match map_field(v, "type") {
        Some(Value::Str(s)) => (*s).clone(),
        _ => return Err("scene node needs a string \"type\"".into()),
    };
    match ty.as_str() {
        "text" => {
            let content = match map_field(v, "content") {
                Some(Value::Str(s)) => (*s).clone(),
                _ => return Err("text node needs a \"content\" string".into()),
            };
            let w = as_f32(&map_field(v, "w").ok_or("text node needs \"w\"")?)?;
            let h = as_f32(&map_field(v, "h").ok_or("text node needs \"h\"")?)?;
            // optional "color": [r, g, b, a] glyph color
            let color = match map_field(v, "color") {
                Some(c) => Some(to_color(&c)?),
                None => None,
            };
            // optional "wrap": true word-wraps content within w into lines
            let wrap = matches!(map_field(v, "wrap"), Some(Value::Bool(true)));
            // optional "align": "center" | "end" (default left/"start")
            let align = match map_field(v, "align") {
                Some(Value::Str(s)) => match s.as_str() {
                    "center" => velora_engine::Align::Center,
                    "end" | "right" => velora_engine::Align::End,
                    _ => velora_engine::Align::Start,
                },
                _ => velora_engine::Align::Start,
            };
            Ok(Node::text_full(content, w, h, color, wrap, align))
        }
        "image" => {
            let w = as_f32(&map_field(v, "w").ok_or("image node needs \"w\"")?)? as u32;
            let h = as_f32(&map_field(v, "h").ok_or("image node needs \"h\"")?)? as u32;
            let rgba = match map_field(v, "rgba") {
                Some(Value::List(xs)) => xs
                    .borrow()
                    .iter()
                    .map(|e| match e {
                        Value::Int(n) => Ok((*n).clamp(0, 255) as u8),
                        _ => Err("image rgba must be a List of Ints".to_string()),
                    })
                    .collect::<Result<Vec<u8>, _>>()?,
                _ => return Err("image node needs an \"rgba\" Int list".into()),
            };
            if rgba.len() != (w * h * 4) as usize {
                return Err(format!(
                    "image rgba has {} bytes, expected w*h*4 = {}",
                    rgba.len(),
                    w * h * 4
                ));
            }
            Ok(Node::image(w, h, rgba))
        }
        "row" | "col" | "stack" => {
            let dir = match ty.as_str() {
                "row" => Dir::Row,
                "stack" => Dir::Stack,
                _ => Dir::Col,
            };
            let gap = map_field(v, "gap")
                .map(|x| as_f32(&x))
                .transpose()?
                .unwrap_or(0.0);
            let pad = map_field(v, "pad")
                .map(|x| as_f32(&x))
                .transpose()?
                .unwrap_or(0.0);
            let color = match map_field(v, "color") {
                Some(c) => Some(to_color(&c)?),
                None => None,
            };
            let radius = map_field(v, "radius")
                .map(|x| as_f32(&x))
                .transpose()?
                .unwrap_or(0.0);
            // "border": [width, r, g, b, a]
            let border = match map_field(v, "border") {
                Some(Value::List(xs)) => {
                    let xs = xs.borrow();
                    if xs.len() != 5 {
                        return Err("border must be [width, r, g, b, a]".into());
                    }
                    let width = as_f32(&xs[0])?;
                    let mut c = [0u8; 4];
                    for (i, e) in xs[1..].iter().enumerate() {
                        c[i] = match e {
                            Value::Int(n) => (*n).clamp(0, 255) as u8,
                            _ => return Err("border color components must be Ints".into()),
                        };
                    }
                    Some((width, c))
                }
                Some(_) => return Err("border must be a List [width, r, g, b, a]".into()),
                None => None,
            };
            let clip = matches!(map_field(v, "clip"), Some(Value::Bool(true)));
            // "offset": [dx, dy] translate
            let offset = match map_field(v, "offset") {
                Some(Value::List(xs)) => {
                    let xs = xs.borrow();
                    if xs.len() != 2 {
                        return Err("offset must be [dx, dy]".into());
                    }
                    (as_f32(&xs[0])?, as_f32(&xs[1])?)
                }
                Some(_) => return Err("offset must be a List [dx, dy]".into()),
                None => (0.0, 0.0),
            };
            // "scale": uniform scale about the box origin (default 1.0)
            let scale = match map_field(v, "scale") {
                Some(s) => as_f32(&s)?,
                None => 1.0,
            };
            // "main"/"cross": "start" | "center" | "end" alignment (default start)
            let main = to_align(map_field(v, "main").as_ref(), "main")?;
            let cross = to_align(map_field(v, "cross").as_ref(), "cross")?;
            // "flex": weight for a flexible child (0 = inflexible, default)
            let flex = map_field(v, "flex")
                .map(|x| as_f32(&x))
                .transpose()?
                .unwrap_or(0.0);
            // "rotation": radians about the box centre (default 0)
            let rotation = map_field(v, "rotation")
                .map(|x| as_f32(&x))
                .transpose()?
                .unwrap_or(0.0);
            // "w"/"h": pin a box size (otherwise measured from children)
            let w = map_field(v, "w").map(|x| as_f32(&x)).transpose()?;
            let h = map_field(v, "h").map(|x| as_f32(&x)).transpose()?;
            let children = match map_field(v, "children") {
                Some(Value::List(xs)) => xs
                    .borrow()
                    .iter()
                    .map(scene_to_node)
                    .collect::<Result<Vec<_>, _>>()?,
                None => Vec::new(),
                _ => return Err("\"children\" must be a List".into()),
            };
            Ok(Node::boxed(
                dir,
                Style {
                    w,
                    h,
                    gap,
                    pad,
                    color,
                    radius,
                    border,
                    clip,
                    offset,
                    scale,
                    main,
                    cross,
                    flex,
                    rotation,
                },
                children,
            ))
        }
        other => Err(format!("unknown scene node type `{other}`")),
    }
}

/// `scene_tree(node)` → a headless, indented dump of a scene Map: one line per
/// node (`<type>`, its pinned `w×h` if set, and a text node's content), two
/// spaces of indent per level. A devtools view that needs no rasterizer.
fn native_scene_tree(args: &[Value]) -> Result<Value, String> {
    let root = args.first().ok_or("scene_tree expects a scene Map")?;
    Ok(Value::str(scene_tree_string(root)?))
}

/// `type_of(v)` → the runtime type of `v` as a lowercase string: `"unit"`,
/// `"int"`, `"float"`, `"bool"`, `"char"`, `"str"`, `"list"`, `"map"`,
/// `"struct"`, `"enum"` or `"fn"`. Lets a program branch on a dynamic value's
/// shape (e.g. a route tree node that is either a nested map or a leaf string).
fn native_type_of(args: &[Value]) -> Result<Value, String> {
    let v = args.first().ok_or("type_of expects one argument")?;
    let t = match v {
        Value::Unit => "unit",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Bool(_) => "bool",
        Value::Char(_) => "char",
        Value::Str(_) => "str",
        Value::List(_) => "list",
        Value::Map(_) => "map",
        Value::Struct(_) => "struct",
        Value::Enum(_) => "enum",
        Value::Func(_) | Value::Closure(_) => "fn",
    };
    Ok(Value::str(t.to_string()))
}

/// The indented scene-tree dump as a plain string, so tools (e.g. `vela tree`)
/// can render a scene Value without going through the `scene_tree` native.
pub fn scene_tree_string(root: &Value) -> Result<String, String> {
    let mut out = String::new();
    fmt_scene(root, 0, &mut out)?;
    Ok(out)
}

fn fmt_scene(v: &Value, depth: usize, out: &mut String) -> Result<(), String> {
    let ty = match map_field(v, "type") {
        Some(Value::Str(s)) => (*s).clone(),
        _ => return Err("scene node needs a string \"type\"".into()),
    };
    out.push_str(&"  ".repeat(depth));
    out.push_str(&ty);
    let w = map_field(v, "w").map(|x| as_f32(&x)).transpose()?;
    let h = map_field(v, "h").map(|x| as_f32(&x)).transpose()?;
    if let (Some(w), Some(h)) = (w, h) {
        out.push_str(&format!(" {}×{}", w as i64, h as i64));
    }
    if let Some(Value::Str(c)) = map_field(v, "content") {
        out.push_str(&format!(" {:?}", c.as_str()));
    }
    out.push('\n');
    if let Some(Value::List(xs)) = map_field(v, "children") {
        for child in xs.borrow().iter() {
            fmt_scene(child, depth + 1, out)?;
        }
    }
    Ok(())
}

fn to_color(v: &Value) -> Result<[u8; 4], String> {
    match v {
        Value::List(xs) => {
            let xs = xs.borrow();
            if xs.len() != 4 {
                return Err("color must be [r, g, b, a]".into());
            }
            let mut c = [0u8; 4];
            for (i, e) in xs.iter().enumerate() {
                c[i] = match e {
                    Value::Int(n) => (*n).clamp(0, 255) as u8,
                    _ => return Err("color components must be Ints".into()),
                };
            }
            Ok(c)
        }
        _ => Err("color must be a List [r, g, b, a]".into()),
    }
}

/// Parse an alignment field: `"start"` | `"center"` | `"end"` (default start).
fn to_align(v: Option<&Value>, field: &str) -> Result<velora_engine::Align, String> {
    use velora_engine::Align;
    match v {
        None => Ok(Align::Start),
        Some(Value::Str(s)) => match s.as_str() {
            "start" => Ok(Align::Start),
            "center" => Ok(Align::Center),
            "end" => Ok(Align::End),
            "stretch" => Ok(Align::Stretch),
            other => Err(format!(
                "\"{field}\" must be start/center/end/stretch, got `{other}`"
            )),
        },
        Some(_) => Err(format!("\"{field}\" must be a string")),
    }
}

fn cmd_to_value(c: &velora_engine::DrawCmd) -> Value {
    use velora_engine::DrawCmd;
    match c {
        DrawCmd::Fill { rect, color } => Value::map(vec![
            (Value::str("cmd"), Value::str("fill")),
            (Value::str("x"), Value::Float(rect.x as f64)),
            (Value::str("y"), Value::Float(rect.y as f64)),
            (Value::str("w"), Value::Float(rect.w as f64)),
            (Value::str("h"), Value::Float(rect.h as f64)),
            (
                Value::str("color"),
                Value::list(color.iter().map(|b| Value::Int(*b as i64)).collect()),
            ),
        ]),
        DrawCmd::RoundedFill {
            rect,
            color,
            radius,
        } => Value::map(vec![
            (Value::str("cmd"), Value::str("rounded_fill")),
            (Value::str("x"), Value::Float(rect.x as f64)),
            (Value::str("y"), Value::Float(rect.y as f64)),
            (Value::str("w"), Value::Float(rect.w as f64)),
            (Value::str("h"), Value::Float(rect.h as f64)),
            (Value::str("radius"), Value::Float(*radius as f64)),
            (
                Value::str("color"),
                Value::list(color.iter().map(|b| Value::Int(*b as i64)).collect()),
            ),
        ]),
        DrawCmd::Border {
            rect,
            color,
            width,
            radius,
        } => Value::map(vec![
            (Value::str("cmd"), Value::str("border")),
            (Value::str("x"), Value::Float(rect.x as f64)),
            (Value::str("y"), Value::Float(rect.y as f64)),
            (Value::str("w"), Value::Float(rect.w as f64)),
            (Value::str("h"), Value::Float(rect.h as f64)),
            (Value::str("width"), Value::Float(*width as f64)),
            (Value::str("radius"), Value::Float(*radius as f64)),
            (
                Value::str("color"),
                Value::list(color.iter().map(|b| Value::Int(*b as i64)).collect()),
            ),
        ]),
        DrawCmd::Text {
            x,
            y,
            w,
            h,
            content,
            color,
        } => {
            let mut m = vec![
                (Value::str("cmd"), Value::str("text")),
                (Value::str("x"), Value::Float(*x as f64)),
                (Value::str("y"), Value::Float(*y as f64)),
                (Value::str("w"), Value::Float(*w as f64)),
                (Value::str("h"), Value::Float(*h as f64)),
                (Value::str("content"), Value::str(content.clone())),
            ];
            if let Some(c) = color {
                m.push((
                    Value::str("color"),
                    Value::list(c.iter().map(|b| Value::Int(*b as i64)).collect()),
                ));
            }
            Value::map(m)
        }
        DrawCmd::PushClip { rect } => Value::map(vec![
            (Value::str("cmd"), Value::str("push_clip")),
            (Value::str("x"), Value::Float(rect.x as f64)),
            (Value::str("y"), Value::Float(rect.y as f64)),
            (Value::str("w"), Value::Float(rect.w as f64)),
            (Value::str("h"), Value::Float(rect.h as f64)),
        ]),
        DrawCmd::Image {
            x,
            y,
            w,
            h,
            scale,
            rgba,
        } => Value::map(vec![
            (Value::str("cmd"), Value::str("image")),
            (Value::str("x"), Value::Float(*x as f64)),
            (Value::str("y"), Value::Float(*y as f64)),
            (Value::str("w"), Value::Int(*w as i64)),
            (Value::str("h"), Value::Int(*h as i64)),
            (Value::str("scale"), Value::Float(*scale as f64)),
            (
                Value::str("rgba"),
                Value::list(rgba.iter().map(|b| Value::Int(*b as i64)).collect()),
            ),
        ]),
        DrawCmd::PopClip => Value::map(vec![(Value::str("cmd"), Value::str("pop_clip"))]),
        DrawCmd::PushTransform { m } => Value::map(vec![
            (Value::str("cmd"), Value::str("push_transform")),
            (
                Value::str("m"),
                Value::list(m.iter().map(|v| Value::Float(*v as f64)).collect()),
            ),
        ]),
        DrawCmd::PopTransform => Value::map(vec![(Value::str("cmd"), Value::str("pop_transform"))]),
    }
}

fn json_to_value(j: serde_json::Value) -> Value {
    use serde_json::Value as J;
    match j {
        J::Null => Value::Unit,
        J::Bool(b) => Value::Bool(b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        J::String(s) => Value::str(s),
        J::Array(xs) => Value::list(xs.into_iter().map(json_to_value).collect()),
        J::Object(o) => Value::map(
            o.into_iter()
                .map(|(k, v)| (Value::str(k), json_to_value(v)))
                .collect(),
        ),
    }
}

fn value_to_json(v: &Value) -> Result<serde_json::Value, String> {
    value_to_json_depth(v, 0)
}

/// A container can contain itself (`push(xs, xs)`), so serialising without a
/// depth cap would overflow the host stack and abort the VM. Past the cap we
/// error, rather than emit invalid/endless JSON.
/// shortcut: a fixed depth cap, not true cycle detection; a legitimate
/// structure nested deeper than 128 also errors. Track visited `Rc`s if real
/// deep data ever needs serialising.
fn value_to_json_depth(v: &Value, depth: usize) -> Result<serde_json::Value, String> {
    use serde_json::Value as J;
    const MAX_DEPTH: usize = 128;
    if depth > MAX_DEPTH {
        return Err("json_stringify: value nested too deep (a cycle?)".into());
    }
    let d = depth + 1;
    Ok(match v {
        Value::Unit => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Int(n) => J::from(*n),
        Value::Float(x) => serde_json::Number::from_f64(*x)
            .map(J::Number)
            .unwrap_or(J::Null),
        Value::Char(c) => J::String(c.to_string()),
        Value::Str(s) => J::String((**s).clone()),
        Value::List(xs) => J::Array(
            xs.borrow()
                .iter()
                .map(|e| value_to_json_depth(e, d))
                .collect::<Result<_, _>>()?,
        ),
        Value::Map(m) => {
            let mut obj = serde_json::Map::new();
            for (k, val) in m.borrow().iter() {
                let key = match k {
                    Value::Str(s) => (**s).clone(),
                    other => other.to_string(),
                };
                obj.insert(key, value_to_json_depth(val, d)?);
            }
            J::Object(obj)
        }
        Value::Struct(s) => {
            let mut obj = serde_json::Map::new();
            for (k, val) in &s.fields {
                obj.insert(k.clone(), value_to_json_depth(val, d)?);
            }
            J::Object(obj)
        }
        Value::Enum(_) | Value::Func(_) | Value::Closure(_) => {
            return Err("json_stringify: value has no JSON representation".into())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(v: &Value) -> Vec<i64> {
        match v {
            Value::List(xs) => xs
                .borrow()
                .iter()
                .map(|e| match e {
                    Value::Int(n) => *n,
                    _ => panic!("non-int in color"),
                })
                .collect(),
            _ => panic!("not a list"),
        }
    }

    #[test]
    fn clamp_confines_ints_and_floats() {
        // below, inside, above the range
        assert_eq!(
            native_clamp(&[Value::Int(-5), Value::Int(0), Value::Int(10)]).unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            native_clamp(&[Value::Int(5), Value::Int(0), Value::Int(10)]).unwrap(),
            Value::Int(5)
        );
        assert_eq!(
            native_clamp(&[Value::Int(42), Value::Int(0), Value::Int(10)]).unwrap(),
            Value::Int(10)
        );
        assert_eq!(
            native_clamp(&[Value::Float(1.5), Value::Float(0.0), Value::Float(1.0)]).unwrap(),
            Value::Float(1.0)
        );
        // mixed kinds / wrong arity are rejected
        assert!(native_clamp(&[Value::Int(1), Value::Float(0.0), Value::Int(2)]).is_err());
        assert!(native_clamp(&[Value::Int(1), Value::Int(0)]).is_err());
    }

    #[test]
    fn int_natives_report_overflow_instead_of_panicking() {
        // abs(i64::MIN) has no i64 result — `i64::abs()` panics in debug; the
        // native must return a clean error instead (matches VM checked arith).
        let a = native_abs(&[Value::Int(i64::MIN)]);
        assert!(
            matches!(&a, Err(m) if m.contains("overflow")),
            "abs(i64::MIN) should error, got {a:?}"
        );
        assert_eq!(native_abs(&[Value::Int(-5)]).unwrap(), Value::Int(5));
        // pow overflow (`i64::pow` panics in debug) and an exponent past u32.
        let p = native_pow(&[Value::Int(2), Value::Int(100)]);
        assert!(
            matches!(&p, Err(m) if m.contains("overflow")),
            "pow(2, 100) should error, got {p:?}"
        );
        let big_e = native_pow(&[Value::Int(2), Value::Int(i64::MAX)]);
        assert!(
            matches!(&big_e, Err(m) if m.contains("too large")),
            "a huge exponent should error, got {big_e:?}"
        );
        assert_eq!(
            native_pow(&[Value::Int(2), Value::Int(10)]).unwrap(),
            Value::Int(1024)
        );
    }

    #[test]
    fn json_stringify_rejects_a_self_referential_value() {
        // `push(xs, xs)` makes a list contain itself; serialising it used to
        // recurse forever and abort the VM. It must now return a clean error.
        use std::cell::RefCell;
        use std::rc::Rc;
        let inner = Rc::new(RefCell::new(vec![Value::Int(1)]));
        let cyclic = Value::List(inner.clone());
        inner.borrow_mut().push(cyclic.clone());
        let r = native_json_stringify(&[cyclic]); // must not stack-overflow
        assert!(
            matches!(&r, Err(m) if m.contains("too deep")),
            "cyclic value should error, got {r:?}"
        );
        // ordinary nested value still serialises
        assert_eq!(
            native_json_stringify(&[Value::list(vec![Value::Int(1), Value::Int(2)])]).unwrap(),
            Value::str("[1,2]")
        );
    }

    #[test]
    fn float_to_int_natives_reject_non_finite_and_out_of_range() {
        // `x as i64` silently saturates (NaN->0, +Inf/1e300->i64::MAX); the
        // float->Int natives must error instead, like VM checked arithmetic.
        for who in [native_to_int, native_floor, native_ceil, native_round] {
            assert!(
                matches!(who(&[Value::Float(f64::NAN)]), Err(m) if m.contains("no Int value")),
                "NaN should error"
            );
            assert!(
                matches!(who(&[Value::Float(f64::INFINITY)]), Err(m) if m.contains("no Int value")),
                "+Inf should error"
            );
            assert!(
                matches!(who(&[Value::Float(1e300)]), Err(m) if m.contains("no Int value")),
                "1e300 should error"
            );
        }
        // normal values still convert as before
        assert_eq!(native_to_int(&[Value::Float(3.9)]).unwrap(), Value::Int(3)); // toward zero
        assert_eq!(
            native_to_int(&[Value::Float(-3.9)]).unwrap(),
            Value::Int(-3)
        );
        assert_eq!(native_floor(&[Value::Float(2.7)]).unwrap(), Value::Int(2));
        assert_eq!(native_ceil(&[Value::Float(2.1)]).unwrap(), Value::Int(3));
        assert_eq!(native_round(&[Value::Float(2.5)]).unwrap(), Value::Int(3));
    }

    #[test]
    fn index_of_finds_in_lists_and_strings() {
        let list = Value::List(std::rc::Rc::new(std::cell::RefCell::new(vec![
            Value::Int(10),
            Value::Int(20),
            Value::Int(30),
        ])));
        // found element → Some(index)
        assert_eq!(
            native_index_of(&[list.clone(), Value::Int(20)]).unwrap(),
            Value::some(Value::Int(1))
        );
        // missing element → None
        assert_eq!(
            native_index_of(&[list, Value::Int(99)]).unwrap(),
            Value::none()
        );
        // substring char index (not byte offset)
        assert_eq!(
            native_index_of(&[Value::str("heällo"), Value::str("llo")]).unwrap(),
            Value::some(Value::Int(3))
        );
        assert_eq!(
            native_index_of(&[Value::str("abc"), Value::str("z")]).unwrap(),
            Value::none()
        );
        // wrong first-arg kind is rejected
        assert!(native_index_of(&[Value::Int(1), Value::Int(1)]).is_err());
    }

    #[test]
    fn pointer_route_threads_hover_state_and_emits_enter_leave() {
        // root row (20×20) with one 10×10 child box at the origin.
        let child = Value::map(vec![
            (Value::str("type"), Value::str("col")),
            (Value::str("w"), Value::Int(10)),
            (Value::str("h"), Value::Int(10)),
        ]);
        let scene = Value::map(vec![
            (Value::str("type"), Value::str("row")),
            (Value::str("w"), Value::Int(20)),
            (Value::str("h"), Value::Int(20)),
            (Value::str("children"), Value::list(vec![child])),
        ]);

        // reads the list of event `kind`s out of a route result's "events"
        fn kinds(result: &Value) -> Vec<String> {
            match map_field(result, "events") {
                Some(Value::List(xs)) => xs
                    .borrow()
                    .iter()
                    .filter_map(|e| match map_field(e, "kind") {
                        Some(Value::Str(s)) => Some((*s).clone()),
                        _ => None,
                    })
                    .collect(),
                _ => panic!("no events list"),
            }
        }

        // first move: no prior hover → enters the child at [0]
        let empty = Value::map(Vec::new());
        let m1 =
            native_pointer_route(&[empty, scene.clone(), Value::Int(2), Value::Int(2)]).unwrap();
        let state1 = map_field(&m1, "state").unwrap();
        assert_eq!(
            map_field(&state1, "hover").unwrap(),
            Value::some(Value::list(vec![Value::Int(0)])),
            "hover should be the child path [0]"
        );
        assert!(
            kinds(&m1).iter().any(|k| k == "enter"),
            "first move should enter"
        );

        // feed the state back; move outside → leaves, hover cleared to None
        let m2 = native_pointer_route(&[state1, scene, Value::Int(50), Value::Int(50)]).unwrap();
        let state2 = map_field(&m2, "state").unwrap();
        assert_eq!(
            map_field(&state2, "hover").unwrap(),
            Value::none(),
            "moving outside clears hover"
        );
        assert!(
            kinds(&m2).iter().any(|k| k == "leave"),
            "moving out should leave"
        );
    }

    #[test]
    fn pointer_press_captures_then_release_resyncs() {
        let child = Value::map(vec![
            (Value::str("type"), Value::str("col")),
            (Value::str("w"), Value::Int(10)),
            (Value::str("h"), Value::Int(10)),
        ]);
        let scene = Value::map(vec![
            (Value::str("type"), Value::str("row")),
            (Value::str("w"), Value::Int(20)),
            (Value::str("h"), Value::Int(20)),
            (Value::str("children"), Value::list(vec![child])),
        ]);
        let some0 = Value::some(Value::list(vec![Value::Int(0)]));

        fn kinds(result: &Value) -> Vec<String> {
            match map_field(result, "events") {
                Some(Value::List(xs)) => xs
                    .borrow()
                    .iter()
                    .filter_map(|e| match map_field(e, "kind") {
                        Some(Value::Str(s)) => Some((*s).clone()),
                        _ => None,
                    })
                    .collect(),
                _ => panic!("no events list"),
            }
        }

        // press on the child → it becomes focus + capture, and is the hit
        let empty = Value::map(Vec::new());
        let pressed =
            native_pointer_press(&[empty, scene.clone(), Value::Int(2), Value::Int(2)]).unwrap();
        assert_eq!(map_field(&pressed, "hit").unwrap(), some0);
        let st = map_field(&pressed, "state").unwrap();
        assert_eq!(map_field(&st, "focus").unwrap(), some0, "press sets focus");
        assert_eq!(map_field(&st, "captured").unwrap(), some0, "press captures");

        // move far outside while captured → a single `move` (drag), still captured
        let dragged =
            native_pointer_route(&[st, scene.clone(), Value::Int(50), Value::Int(50)]).unwrap();
        assert_eq!(
            kinds(&dragged),
            vec!["move".to_string()],
            "drag keeps target"
        );
        let st = map_field(&dragged, "state").unwrap();
        assert_eq!(map_field(&st, "captured").unwrap(), some0, "still captured");

        // release outside → capture cleared, hover re-synced to None
        let released =
            native_pointer_release(&[st, scene, Value::Int(50), Value::Int(50)]).unwrap();
        let st = map_field(&released, "state").unwrap();
        assert_eq!(
            map_field(&st, "captured").unwrap(),
            Value::none(),
            "release drops capture"
        );
        // focus survives a release (keyboard target stays)
        assert_eq!(
            map_field(&st, "focus").unwrap(),
            some0,
            "focus survives release"
        );
    }

    #[test]
    fn pointer_key_routes_to_focus() {
        let child = Value::map(vec![
            (Value::str("type"), Value::str("col")),
            (Value::str("w"), Value::Int(10)),
            (Value::str("h"), Value::Int(10)),
        ]);
        let scene = Value::map(vec![
            (Value::str("type"), Value::str("row")),
            (Value::str("w"), Value::Int(20)),
            (Value::str("h"), Value::Int(20)),
            (Value::str("children"), Value::list(vec![child])),
        ]);

        // no focus yet → no key target
        let empty = Value::map(Vec::new());
        assert_eq!(
            native_pointer_key(std::slice::from_ref(&empty)).unwrap(),
            Value::none()
        );

        // after a press focuses [0], keys route there
        let pressed = native_pointer_press(&[empty, scene, Value::Int(2), Value::Int(2)]).unwrap();
        let st = map_field(&pressed, "state").unwrap();
        assert_eq!(
            native_pointer_key(&[st]).unwrap(),
            Value::some(Value::list(vec![Value::Int(0)]))
        );
    }

    #[test]
    fn pad_start_and_end_fill_to_width() {
        // left pad with zeros
        assert_eq!(
            native_pad_start(&[Value::str("42"), Value::Int(5), Value::str("0")]).unwrap(),
            Value::str("00042")
        );
        // right pad with spaces
        assert_eq!(
            native_pad_end(&[Value::str("hi"), Value::Int(4), Value::str(" ")]).unwrap(),
            Value::str("hi  ")
        );
        // already wide enough → unchanged (char-based width)
        assert_eq!(
            native_pad_start(&[Value::str("héllo"), Value::Int(3), Value::str(".")]).unwrap(),
            Value::str("héllo")
        );
        // fill must be exactly one char; bad arity/types rejected
        assert!(native_pad_start(&[Value::str("x"), Value::Int(3), Value::str("ab")]).is_err());
        assert!(native_pad_end(&[Value::str("x"), Value::Int(-1), Value::str("-")]).is_err());
    }

    #[test]
    fn native_names_stay_in_sync_with_the_compiler_resolver() {
        // The compiler's `NATIVE_NAMES` is its call resolver: it must know every
        // name that is callable without a user `fn`. That set is the stateless
        // natives vela-std registers PLUS the forms the VM handles intrinsically
        // (reactivity + cooperative tasks — matched by name in velavm, not
        // registered here). So the invariant is NOT list equality:
        //   1. every registered vela-std native is resolver-known, and
        //   2. the compiler's extra names are exactly the known VM intrinsics
        //      (a stray/typo'd compiler entry — neither a native nor an
        //      intrinsic — is a bug).
        use std::collections::BTreeSet;
        // velavm's intrinsic call forms (see the `match name` arms in velavm):
        let vm_intrinsics: BTreeSet<&str> = [
            "spawn", "wait", "signal", "read", "write", "effect", "computed", "filter", "fold",
        ]
        .into_iter()
        .collect();

        let std_set: BTreeSet<&str> = NATIVE_NAMES.iter().copied().collect();
        let comp_set: BTreeSet<&str> = vela_compiler::NATIVE_NAMES.iter().copied().collect();
        assert_eq!(
            std_set.len(),
            NATIVE_NAMES.len(),
            "duplicate in vela-std list"
        );
        assert_eq!(
            comp_set.len(),
            vela_compiler::NATIVE_NAMES.len(),
            "duplicate in vela-compiler list"
        );

        // 1. no registered native is unknown to the resolver
        let missing: Vec<_> = std_set.difference(&comp_set).collect();
        assert!(
            missing.is_empty(),
            "vela-std natives the compiler resolver doesn't know: {missing:?}"
        );
        // 2. the resolver's non-native names are exactly the VM intrinsics
        let compiler_only: BTreeSet<&str> = comp_set.difference(&std_set).copied().collect();
        assert_eq!(
            compiler_only, vm_intrinsics,
            "compiler-only names must be exactly the velavm intrinsics"
        );
    }

    #[test]
    fn every_native_is_documented_in_the_stdlib_reference() {
        // `docs/language/07-stdlib.md` claims to list every native. Enforce it:
        // each NATIVE_NAMES entry must appear backtick-wrapped in the doc, so a
        // new native can't ship without a reference row. (Repo-relative read —
        // a monorepo dev-time guard.) docs/ is gitignored, so skip the guard
        // when the file is absent (a fresh clone still compiles and passes).
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/language/07-stdlib.md"
        );
        let Ok(doc) = std::fs::read_to_string(path) else {
            return;
        };
        let missing: Vec<&str> = NATIVE_NAMES
            .iter()
            .copied()
            .filter(|n| !doc.contains(&format!("`{n}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "natives missing from docs/language/07-stdlib.md: {missing:?}"
        );
    }

    #[test]
    fn every_vm_intrinsic_is_documented_in_the_reactivity_reference() {
        // The 9 VM intrinsics aren't natives, so the stdlib-reference guard
        // above can't see them. `docs/language/09-reactivity-and-tasks.md` is
        // their reference — each must appear backtick-wrapped there, so one
        // can't change in velavm without the doc following.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/language/09-reactivity-and-tasks.md"
        );
        let Ok(doc) = std::fs::read_to_string(path) else {
            return;
        };
        let intrinsics = [
            "spawn", "wait", "signal", "read", "write", "effect", "computed", "filter", "fold",
        ];
        let missing: Vec<&str> = intrinsics
            .iter()
            .copied()
            .filter(|n| !doc.contains(&format!("`{n}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "VM intrinsics missing from docs/language/09-reactivity-and-tasks.md: {missing:?}"
        );
    }

    #[test]
    fn hex_color_parses_each_form() {
        assert_eq!(
            rgba(&native_hex_color(&[Value::str("#9aa0ff")]).unwrap()),
            vec![154, 160, 255, 255]
        );
        // no '#', uppercase
        assert_eq!(
            rgba(&native_hex_color(&[Value::str("1C1E2A")]).unwrap()),
            vec![28, 30, 42, 255]
        );
        // #rgb shorthand: each nibble doubled
        assert_eq!(
            rgba(&native_hex_color(&[Value::str("#f0a")]).unwrap()),
            vec![255, 0, 170, 255]
        );
        // #rrggbbaa carries alpha
        assert_eq!(
            rgba(&native_hex_color(&[Value::str("#00112233")]).unwrap()),
            vec![0, 17, 34, 51]
        );
    }

    #[test]
    fn hex_color_rejects_bad_input() {
        assert!(native_hex_color(&[Value::str("#xyz")]).is_err());
        assert!(native_hex_color(&[Value::str("#12345")]).is_err()); // bad length
        assert!(native_hex_color(&[Value::Int(1)]).is_err()); // not a Str
    }

    #[test]
    fn trig_natives_compute_and_accept_ints() {
        let f = |v: &Value| match v {
            Value::Float(x) => *x,
            _ => panic!("expected Float, got {v:?}"),
        };
        assert!(f(&native_sin(&[Value::Float(0.0)]).unwrap()).abs() < 1e-9);
        assert!((f(&native_cos(&[Value::Float(0.0)]).unwrap()) - 1.0).abs() < 1e-9);
        assert!((f(&native_pi(&[]).unwrap()) - std::f64::consts::PI).abs() < 1e-12);
        // sin(pi/2) == 1
        let half_pi = Value::Float(std::f64::consts::FRAC_PI_2);
        assert!((f(&native_sin(&[half_pi]).unwrap()) - 1.0).abs() < 1e-9);
        // atan2(1,1) == pi/4
        assert!(
            (f(&native_atan2(&[Value::Float(1.0), Value::Float(1.0)]).unwrap())
                - std::f64::consts::FRAC_PI_4)
                .abs()
                < 1e-9
        );
        // Int args are accepted (coerced to f64)
        assert!(f(&native_sin(&[Value::Int(0)]).unwrap()).abs() < 1e-9);
        assert!((f(&native_cos(&[Value::Int(0)]).unwrap()) - 1.0).abs() < 1e-9);
        // arity / type errors
        assert!(native_sin(&[Value::str("x")]).is_err());
        assert!(native_atan2(&[Value::Float(1.0)]).is_err());
    }

    #[test]
    fn type_of_names_each_runtime_type() {
        let s = |v: Value| match native_type_of(&[v]).unwrap() {
            Value::Str(s) => (*s).clone(),
            other => panic!("expected Str, got {other:?}"),
        };
        assert_eq!(s(Value::Int(1)), "int");
        assert_eq!(s(Value::Float(1.0)), "float");
        assert_eq!(s(Value::Bool(true)), "bool");
        assert_eq!(s(Value::str("x")), "str");
        assert_eq!(s(Value::Unit), "unit");
        assert_eq!(s(Value::list(vec![Value::Int(1)])), "list");
        // map value
        let m = Value::Map(std::rc::Rc::new(std::cell::RefCell::new(vec![(
            Value::str("a"),
            Value::Int(1),
        )])));
        assert_eq!(s(m), "map");
        // no argument is an error
        assert!(native_type_of(&[]).is_err());
    }
}
