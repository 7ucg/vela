//! velavm — the Vela virtual machine (stack-based, M1).
//!
//! Values use reference counting (ADR 0002). Host functions (natives) follow a
//! simplified ADR 0003 ABI: `fn(&[Value]) -> Result<Value, String>` where `Ok`
//! is a return and `Err` is a Vela error/panic. Async (`Pending`) is deferred.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vela_bytecode::{Const, Op, Program};

#[derive(Clone, Debug)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    // shortcut: assoc-list map (O(n) lookup, order-sensitive ==); swap for a
    // hash map when maps get heavy use.
    Map(Rc<RefCell<Vec<(Value, Value)>>>),
    Struct(Rc<StructObj>),
    Enum(Rc<EnumObj>),
    Func(usize),
    Closure(Rc<ClosureObj>),
}

// Hand-written to match the old `derive(PartialEq)` exactly, but depth-guarded:
// a value can contain itself (`push(xs, xs)`), and a bare recursive `==` would
// overflow the host stack and abort the VM from safe Vela code. Identical `Rc`s
// short-circuit to equal (so `xs == xs` stays true even for a cycle); past the
// depth cap two values compare unequal rather than recurse forever.
// shortcut: a fixed depth cap, not true cycle detection; two *distinct* values
// nested deeper than 128 compare unequal. Track visited `Rc`s if that matters.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        values_eq(self, other, 0)
    }
}

fn values_eq(a: &Value, b: &Value, depth: usize) -> bool {
    use Value::*;
    const MAX_DEPTH: usize = 128;
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth + 1;
    match (a, b) {
        (Unit, Unit) => true,
        (Int(x), Int(y)) => x == y,
        (Float(x), Float(y)) => x == y, // keeps IEEE: NaN != NaN
        (Bool(x), Bool(y)) => x == y,
        (Char(x), Char(y)) => x == y,
        (Str(x), Str(y)) => x == y,
        (List(x), List(y)) => {
            Rc::ptr_eq(x, y) || {
                let (x, y) = (x.borrow(), y.borrow());
                x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_eq(a, b, d))
            }
        }
        (Map(x), Map(y)) => {
            Rc::ptr_eq(x, y) || {
                let (x, y) = (x.borrow(), y.borrow());
                x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|((ak, av), (bk, bv))| values_eq(ak, bk, d) && values_eq(av, bv, d))
            }
        }
        (Struct(x), Struct(y)) => {
            Rc::ptr_eq(x, y) || {
                x.name == y.name
                    && x.fields.len() == y.fields.len()
                    && x.fields
                        .iter()
                        .zip(y.fields.iter())
                        .all(|((ak, av), (bk, bv))| ak == bk && values_eq(av, bv, d))
            }
        }
        (Enum(x), Enum(y)) => {
            Rc::ptr_eq(x, y) || {
                x.enum_name == y.enum_name
                    && x.tag == y.tag
                    && x.variant == y.variant
                    && x.payload.len() == y.payload.len()
                    && x.payload
                        .iter()
                        .zip(y.payload.iter())
                        .all(|(a, b)| values_eq(a, b, d))
            }
        }
        (Func(x), Func(y)) => x == y,
        (Closure(x), Closure(y)) => {
            Rc::ptr_eq(x, y) || {
                x.func == y.func
                    && x.upvals.len() == y.upvals.len()
                    && x.upvals
                        .iter()
                        .zip(y.upvals.iter())
                        .all(|(a, b)| values_eq(a, b, d))
            }
        }
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructObj {
    pub name: String,
    pub fields: Vec<(String, Value)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumObj {
    pub enum_name: String,
    pub tag: u32,
    pub variant: String,
    pub payload: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClosureObj {
    pub func: usize,
    pub upvals: Vec<Value>,
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(Rc::new(s.into()))
    }
    pub fn list(xs: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(xs)))
    }
    pub fn map(entries: Vec<(Value, Value)>) -> Value {
        Value::Map(Rc::new(RefCell::new(entries)))
    }

    // Built-in Option / Result constructors (same layout the compiler emits:
    // Option None=0 Some=1, Result Ok=0 Err=1).
    pub fn some(v: Value) -> Value {
        Value::Enum(Rc::new(EnumObj {
            enum_name: "Option".into(),
            tag: 1,
            variant: "Some".into(),
            payload: vec![v],
        }))
    }
    pub fn none() -> Value {
        Value::Enum(Rc::new(EnumObj {
            enum_name: "Option".into(),
            tag: 0,
            variant: "None".into(),
            payload: vec![],
        }))
    }
    pub fn ok(v: Value) -> Value {
        Value::Enum(Rc::new(EnumObj {
            enum_name: "Result".into(),
            tag: 0,
            variant: "Ok".into(),
            payload: vec![v],
        }))
    }
    pub fn err(v: Value) -> Value {
        Value::Enum(Rc::new(EnumObj {
            enum_name: "Result".into(),
            tag: 1,
            variant: "Err".into(),
            payload: vec![v],
        }))
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_value(self, f, 0)
    }
}

/// Depth-guarded value formatting. A container can be made to contain itself
/// (`push(xs, xs)`), so unbounded recursion here would overflow the host stack
/// and abort the whole VM from safe Vela code. Past the cap we print `...` and
/// stop — the value is still broken, but printing it no longer crashes.
/// shortcut: a fixed depth cap, not true cycle detection; a legitimate
/// structure nested deeper than 128 also truncates. Raise the cap or track
/// visited `Rc`s if real deep data ever needs full printing.
fn fmt_value(v: &Value, f: &mut fmt::Formatter<'_>, depth: usize) -> fmt::Result {
    const MAX_DEPTH: usize = 128;
    if depth > MAX_DEPTH {
        return write!(f, "...");
    }
    let d = depth + 1;
    match v {
        Value::Unit => write!(f, "()"),
        Value::Int(n) => write!(f, "{n}"),
        Value::Float(x) => write!(f, "{x}"),
        Value::Bool(b) => write!(f, "{b}"),
        Value::Char(c) => write!(f, "{c}"),
        Value::Str(s) => write!(f, "{s}"),
        Value::List(xs) => {
            write!(f, "[")?;
            for (i, v) in xs.borrow().iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                fmt_value(v, f, d)?;
            }
            write!(f, "]")
        }
        Value::Map(m) => {
            write!(f, "{{")?;
            for (i, (k, v)) in m.borrow().iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                fmt_value(k, f, d)?;
                write!(f, ": ")?;
                fmt_value(v, f, d)?;
            }
            write!(f, "}}")
        }
        Value::Struct(s) => {
            write!(f, "{} {{ ", s.name)?;
            for (i, (k, v)) in s.fields.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{k}: ")?;
                fmt_value(v, f, d)?;
            }
            write!(f, " }}")
        }
        Value::Enum(e) => {
            write!(f, "{}", e.variant)?;
            if !e.payload.is_empty() {
                write!(f, "(")?;
                for (i, v) in e.payload.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    fmt_value(v, f, d)?;
                }
                write!(f, ")")?;
            }
            Ok(())
        }
        Value::Func(_) | Value::Closure(_) => write!(f, "<fn>"),
    }
}

pub type Native = Box<dyn Fn(&[Value]) -> Result<Value, String>>;

pub struct Vm {
    prog: Program,
    natives: HashMap<String, Native>,
    reactive: RefCell<Reactive>,
}

/// Velora's reactive core state (signals + effects + the running-effect stack).
/// Single-threaded, so interior mutability via `RefCell` is enough.
#[derive(Default)]
struct Reactive {
    signals: Vec<SignalCell>,
    effects: Vec<EffectCell>,
    current: Vec<usize>, // stack of effect ids currently executing (for dep tracking)
    pending: VecDeque<usize>, // effects queued to re-run in the current write batch
    batching: bool,      // true while the outermost write is draining `pending`
}

struct SignalCell {
    value: Value,
    subs: Vec<usize>, // effect ids that read this signal
}

struct EffectCell {
    callee: Value,
    writes_to: Option<usize>, // a `computed` effect writes its result into this signal
}

type R<T> = Result<T, String>;

impl Vm {
    pub fn new(prog: Program) -> Self {
        Vm {
            prog,
            natives: HashMap::new(),
            reactive: RefCell::new(Reactive::default()),
        }
    }

    pub fn register(&mut self, name: &str, f: Native) {
        self.natives.insert(name.to_string(), f);
    }

    pub fn has_native(&self, name: &str) -> bool {
        self.natives.contains_key(name)
    }

    /// Run `main` on a cooperative scheduler. A program is one task to start;
    /// `spawn(f)` adds a task and `join(h)` waits for one. Single-threaded and
    /// cooperative because `Value` uses `Rc` (not `Send`) per ADR 0002/0005;
    /// tasks interleave only at `join` points. Execution is suspendable thanks
    /// to the explicit frame stack (no Rust recursion per Vela call).
    pub fn run(&self) -> R<Value> {
        let mut tasks: Vec<Task> = vec![Task {
            frames: vec![self.make_frame(self.prog.entry, vec![], Vec::new())],
            status: Status::Ready,
        }];
        let mut ready: VecDeque<usize> = VecDeque::from([0]);
        self.drive(&mut tasks, &mut ready)?;
        match &tasks[0].status {
            Status::Done(v) => Ok(v.clone()),
            _ => Err("deadlock: no runnable tasks but main did not finish".into()),
        }
    }

    /// The scheduler loop: run ready tasks until the ready queue drains. When it
    /// drains but tasks are parked in `sleep_ms`, the scheduler sleeps the thread
    /// once until the nearest wake deadline and re-queues the due tasks — so N
    /// concurrent sleepers cost ~max(delays), not the sum (a cooperative timer
    /// reactor, single real sleep for the whole set).
    fn drive(&self, tasks: &mut Vec<Task>, ready: &mut VecDeque<usize>) -> R<()> {
        loop {
            let tid = match ready.pop_front() {
                Some(tid) => tid,
                None => {
                    // nothing ready: advance to the earliest sleeper, or stop
                    let next = tasks
                        .iter()
                        .filter_map(|t| match t.status {
                            Status::Sleeping(d) => Some(d),
                            _ => None,
                        })
                        .min();
                    match next {
                        None => break, // no ready tasks, no sleepers → done
                        Some(deadline) => {
                            let now = Instant::now();
                            if deadline > now {
                                std::thread::sleep(deadline - now);
                            }
                            let now = Instant::now();
                            for (i, t) in tasks.iter_mut().enumerate() {
                                if matches!(t.status, Status::Sleeping(d) if d <= now) {
                                    t.status = Status::Ready;
                                    ready.push_back(i);
                                }
                            }
                            continue;
                        }
                    }
                }
            };
            if matches!(tasks[tid].status, Status::Done(_)) {
                continue;
            }
            let mut frames = std::mem::take(&mut tasks[tid].frames);
            let step = match self.step(&mut frames, tasks, ready) {
                Ok(s) => s,
                // attach a call-stack trace (innermost first); a nested run may
                // have already traced, so don't trace twice.
                Err(msg) => {
                    if msg.contains("\n  in ") {
                        return Err(msg);
                    }
                    let mut trace = msg;
                    for fr in frames.iter().rev() {
                        trace.push_str(&format!("\n  in {}", self.prog.funcs[fr.func].name));
                    }
                    return Err(trace);
                }
            };
            match step {
                Step::Done(v) => {
                    tasks[tid].status = Status::Done(v);
                    // wake every task that was waiting on this one
                    for (i, t) in tasks.iter_mut().enumerate() {
                        if matches!(t.status, Status::Waiting(w) if w == tid) {
                            t.status = Status::Ready;
                            ready.push_back(i);
                        }
                    }
                }
                Step::Suspended(on) => {
                    tasks[tid].frames = frames;
                    tasks[tid].status = Status::Waiting(on);
                }
                Step::Sleep(ms) => {
                    tasks[tid].frames = frames;
                    tasks[tid].status =
                        Status::Sleeping(Instant::now() + Duration::from_millis(ms));
                }
            }
        }
        Ok(())
    }

    /// Run a function/closure to completion on its own scheduler and return its
    /// value. Used to invoke reactive effects synchronously. (Reactive cascades
    /// recurse here; depth = effect-chain length, which is shallow in practice.)
    fn run_callable(&self, callee: Value, args: Vec<Value>) -> R<Value> {
        let frame = self.make_callee(callee, args)?;
        let mut tasks = vec![Task {
            frames: vec![frame],
            status: Status::Ready,
        }];
        let mut ready = VecDeque::from([0]);
        self.drive(&mut tasks, &mut ready)?;
        match &tasks[0].status {
            Status::Done(v) => Ok(v.clone()),
            _ => Err("deadlock in a nested run (effect/computed)".into()),
        }
    }

    /// A call frame for invoking `callee` with `args`.
    fn make_callee(&self, callee: Value, args: Vec<Value>) -> R<Frame> {
        match callee {
            Value::Func(i) => Ok(self.make_frame(i, args, Vec::new())),
            Value::Closure(c) => Ok(self.make_frame(c.func, args, c.upvals.clone())),
            other => Err(format!("`{other}` is not callable")),
        }
    }

    /// Set a signal's value and queue its subscriber effects. Re-runs are
    /// batched: the outermost write drains the queue once, so an effect that
    /// depends on a signal both directly and via a `computed` fires once (no
    /// glitch), and effects mid-run are skipped (breaks self-trigger cycles).
    fn write_signal(&self, sid: usize, v: Value) -> R<()> {
        {
            let mut r = self.reactive.borrow_mut();
            if sid >= r.signals.len() {
                return Err("write: unknown signal".into());
            }
            r.signals[sid].value = v;
            let subs = r.signals[sid].subs.clone();
            for eid in subs {
                if !r.current.contains(&eid) && !r.pending.contains(&eid) {
                    r.pending.push_back(eid);
                }
            }
        }
        // only the outermost write drains the batch
        if self.reactive.borrow().batching {
            return Ok(());
        }
        self.reactive.borrow_mut().batching = true;
        loop {
            let next = self.reactive.borrow_mut().pending.pop_front();
            match next {
                Some(eid) => self.run_effect(eid)?,
                None => break,
            }
        }
        self.reactive.borrow_mut().batching = false;
        Ok(())
    }

    /// Run effect `eid` with dependency tracking active; a `computed` effect
    /// then writes its result into its backing signal.
    fn run_effect(&self, eid: usize) -> R<()> {
        let (callee, writes_to) = {
            let r = self.reactive.borrow();
            (r.effects[eid].callee.clone(), r.effects[eid].writes_to)
        };
        self.reactive.borrow_mut().current.push(eid);
        let res = self.run_callable(callee, vec![]);
        self.reactive.borrow_mut().current.pop();
        let val = res?;
        if let Some(sid) = writes_to {
            self.write_signal(sid, val)?;
        }
        Ok(())
    }

    /// Run one task's frame stack until it returns (`Step::Done`) or blocks on
    /// `join` of an unfinished task (`Step::Suspended`).
    fn step(
        &self,
        frames: &mut Vec<Frame>,
        tasks: &mut Vec<Task>,
        ready: &mut VecDeque<usize>,
    ) -> R<Step> {
        loop {
            let fi = frames.len() - 1;
            let func = &self.prog.funcs[frames[fi].func];

            // fell off the end of the body → return the top of stack (or Unit)
            if frames[fi].ip >= func.code.len() {
                let ret = frames[fi].stack.pop().unwrap_or(Value::Unit);
                frames.pop();
                match frames.last_mut() {
                    Some(caller) => {
                        caller.stack.push(ret);
                        continue;
                    }
                    None => return Ok(Step::Done(ret)),
                }
            }

            macro_rules! pop {
                () => {
                    frames[fi]
                        .stack
                        .pop()
                        .ok_or_else(|| "stack underflow".to_string())?
                };
            }

            let op = &func.code[frames[fi].ip];
            match op {
                Op::Const(i) => {
                    let v = match &func.consts[*i as usize] {
                        Const::Int(n) => Value::Int(*n),
                        Const::Float(x) => Value::Float(*x),
                        Const::Str(s) => Value::str(s.clone()),
                    };
                    frames[fi].stack.push(v);
                }
                Op::True => frames[fi].stack.push(Value::Bool(true)),
                Op::False => frames[fi].stack.push(Value::Bool(false)),
                Op::Unit => frames[fi].stack.push(Value::Unit),
                Op::Pop => {
                    pop!();
                }
                Op::LoadLocal(s) => {
                    let v = frames[fi].locals[*s as usize].clone();
                    frames[fi].stack.push(v);
                }
                Op::StoreLocal(s) => {
                    let v = pop!();
                    frames[fi].locals[*s as usize] = v;
                }
                Op::LoadUpval(u) => {
                    let v = frames[fi].upvals[*u as usize].clone();
                    frames[fi].stack.push(v);
                }
                Op::LoadFunc(i) => frames[fi].stack.push(Value::Func(*i as usize)),
                Op::Neg => {
                    let v = pop!();
                    let r = match v {
                        // checked, like the rest of Int arithmetic: -i64::MIN
                        // has no i64 result — an error, not a debug panic.
                        Value::Int(n) => Value::Int(n.checked_neg().ok_or("integer overflow")?),
                        Value::Float(x) => Value::Float(-x),
                        _ => return Err("`-` expects a number".into()),
                    };
                    frames[fi].stack.push(r);
                }
                Op::Not => {
                    let v = pop!();
                    match v {
                        Value::Bool(b) => frames[fi].stack.push(Value::Bool(!b)),
                        _ => return Err("`!` expects a Bool".into()),
                    }
                }
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => {
                    let b = pop!();
                    let a = pop!();
                    let r = arith(op, a, b)?;
                    frames[fi].stack.push(r);
                }
                Op::Eq => {
                    let b = pop!();
                    let a = pop!();
                    frames[fi].stack.push(Value::Bool(a == b));
                }
                Op::Ne => {
                    let b = pop!();
                    let a = pop!();
                    frames[fi].stack.push(Value::Bool(a != b));
                }
                Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    let b = pop!();
                    let a = pop!();
                    let r = compare(op, a, b)?;
                    frames[fi].stack.push(r);
                }
                Op::Jump(d) => {
                    frames[fi].ip = (frames[fi].ip as i32 + d) as usize;
                    continue;
                }
                Op::JumpIfFalse(d) => {
                    let c = pop!();
                    match c {
                        Value::Bool(false) => {
                            frames[fi].ip = (frames[fi].ip as i32 + d) as usize;
                            continue;
                        }
                        Value::Bool(true) => {}
                        _ => return Err("condition must be a Bool".into()),
                    }
                }
                Op::Call(argc) => {
                    let n = *argc as usize;
                    let at = frames[fi].stack.len() - n;
                    let args: Vec<Value> = frames[fi].stack.split_off(at);
                    let callee = pop!();
                    frames[fi].ip += 1; // resume the caller after the Call
                    match callee {
                        Value::Func(i) => frames.push(self.make_frame(i, args, Vec::new())),
                        Value::Closure(c) => {
                            frames.push(self.make_frame(c.func, args, c.upvals.clone()))
                        }
                        other => return Err(format!("`{other}` is not callable")),
                    }
                    continue;
                }
                Op::CallNative(name_idx, argc) => {
                    let name = match &func.consts[*name_idx as usize] {
                        Const::Str(s) => s.as_str(),
                        _ => return Err("native name must be a string".into()),
                    };
                    match name {
                        // VM builtins: cooperative tasks (not in the natives map).
                        "spawn" => {
                            let callee =
                                frames[fi].stack.pop().ok_or("spawn expects a function")?;
                            let tframe = self.task_frame(callee)?;
                            tasks.push(Task {
                                frames: vec![tframe],
                                status: Status::Ready,
                            });
                            let id = tasks.len() - 1;
                            ready.push_back(id);
                            frames[fi].stack.push(Value::Int(id as i64));
                        }
                        "wait" => {
                            let handle = match frames[fi].stack.last() {
                                Some(Value::Int(id)) if *id >= 0 => *id as usize,
                                _ => return Err("wait expects a task handle".into()),
                            };
                            match tasks.get(handle) {
                                None => return Err("wait: unknown task handle".into()),
                                Some(t) => match &t.status {
                                    Status::Done(v) => {
                                        let v = v.clone();
                                        frames[fi].stack.pop(); // the handle
                                        frames[fi].stack.push(v);
                                    }
                                    // not finished → suspend; retried on resume
                                    _ => return Ok(Step::Suspended(handle)),
                                },
                            }
                        }
                        // Non-blocking sleep: park this task and let the scheduler
                        // run others, then wake it after `ms`. Intercepted here
                        // (not via the `sleep_ms` native, which cannot yield) so N
                        // concurrent sleeps overlap. Unlike `wait`, this does not
                        // retry — push Unit and step past the call before parking.
                        "sleep_ms" => {
                            let ms = match frames[fi].stack.pop() {
                                Some(Value::Int(n)) if n >= 0 => n as u64,
                                _ => return Err("sleep_ms expects a non-negative Int".into()),
                            };
                            frames[fi].stack.push(Value::Unit);
                            frames[fi].ip += 1;
                            return Ok(Step::Sleep(ms));
                        }
                        // --- Velora reactive core (VM builtins) ---
                        "signal" => {
                            let init = frames[fi]
                                .stack
                                .pop()
                                .ok_or("signal expects an initial value")?;
                            let mut r = self.reactive.borrow_mut();
                            r.signals.push(SignalCell {
                                value: init,
                                subs: Vec::new(),
                            });
                            let id = r.signals.len() - 1;
                            drop(r);
                            frames[fi].stack.push(Value::Int(id as i64));
                        }
                        "read" => {
                            let id = match frames[fi].stack.pop() {
                                Some(Value::Int(i)) if i >= 0 => i as usize,
                                _ => return Err("read expects a signal handle".into()),
                            };
                            let mut r = self.reactive.borrow_mut();
                            if id >= r.signals.len() {
                                return Err("read: unknown signal".into());
                            }
                            // reading inside an effect subscribes that effect
                            if let Some(&eid) = r.current.last() {
                                if !r.signals[id].subs.contains(&eid) {
                                    r.signals[id].subs.push(eid);
                                }
                            }
                            let v = r.signals[id].value.clone();
                            drop(r);
                            frames[fi].stack.push(v);
                        }
                        "write" => {
                            let v = frames[fi]
                                .stack
                                .pop()
                                .ok_or("write expects (signal, value)")?;
                            let id = match frames[fi].stack.pop() {
                                Some(Value::Int(i)) if i >= 0 => i as usize,
                                _ => return Err("write expects a signal handle".into()),
                            };
                            self.write_signal(id, v)?;
                            frames[fi].stack.push(Value::Unit);
                        }
                        "effect" => {
                            let callee =
                                frames[fi].stack.pop().ok_or("effect expects a function")?;
                            let eid = {
                                let mut r = self.reactive.borrow_mut();
                                r.effects.push(EffectCell {
                                    callee,
                                    writes_to: None,
                                });
                                r.effects.len() - 1
                            };
                            self.run_effect(eid)?;
                            frames[fi].stack.push(Value::Unit);
                        }
                        "computed" => {
                            let callee = frames[fi]
                                .stack
                                .pop()
                                .ok_or("computed expects a function")?;
                            let eid = {
                                let mut r = self.reactive.borrow_mut();
                                r.signals.push(SignalCell {
                                    value: Value::Unit,
                                    subs: Vec::new(),
                                });
                                let sid = r.signals.len() - 1;
                                r.effects.push(EffectCell {
                                    callee,
                                    writes_to: Some(sid),
                                });
                                r.effects.len() - 1
                            };
                            self.run_effect(eid)?;
                            // the backing signal id == the effect's writes_to
                            let sid = self.reactive.borrow().effects[eid].writes_to.unwrap();
                            frames[fi].stack.push(Value::Int(sid as i64));
                        }
                        // --- higher-order list ops (call the closure per item) ---
                        // `map` with 2 args is functional map; `map()` (0 args)
                        // stays the empty-Map constructor via the native fallback.
                        "map" if *argc == 2 => {
                            let f = frames[fi].stack.pop().ok_or("map expects (list, fn)")?;
                            let xs = match frames[fi].stack.pop() {
                                Some(Value::List(xs)) => xs,
                                _ => return Err("map expects a List first".into()),
                            };
                            let items: Vec<Value> = xs.borrow().clone();
                            let mut out = Vec::with_capacity(items.len());
                            for it in items {
                                out.push(self.run_callable(f.clone(), vec![it])?);
                            }
                            frames[fi].stack.push(Value::list(out));
                        }
                        "filter" => {
                            let f = frames[fi].stack.pop().ok_or("filter expects (list, fn)")?;
                            let xs = match frames[fi].stack.pop() {
                                Some(Value::List(xs)) => xs,
                                _ => return Err("filter expects a List first".into()),
                            };
                            let items: Vec<Value> = xs.borrow().clone();
                            let mut out = Vec::new();
                            for it in items {
                                match self.run_callable(f.clone(), vec![it.clone()])? {
                                    Value::Bool(true) => out.push(it),
                                    Value::Bool(false) => {}
                                    _ => return Err("filter predicate must return a Bool".into()),
                                }
                            }
                            frames[fi].stack.push(Value::list(out));
                        }
                        "fold" => {
                            let f = frames[fi]
                                .stack
                                .pop()
                                .ok_or("fold expects (list, init, fn)")?;
                            let init = frames[fi]
                                .stack
                                .pop()
                                .ok_or("fold expects (list, init, fn)")?;
                            let xs = match frames[fi].stack.pop() {
                                Some(Value::List(xs)) => xs,
                                _ => return Err("fold expects a List first".into()),
                            };
                            let items: Vec<Value> = xs.borrow().clone();
                            let mut acc = init;
                            for it in items {
                                acc = self.run_callable(f.clone(), vec![acc, it])?;
                            }
                            frames[fi].stack.push(acc);
                        }
                        _ => {
                            let n = *argc as usize;
                            let at = frames[fi].stack.len() - n;
                            let args: Vec<Value> = frames[fi].stack.split_off(at);
                            let native = self
                                .natives
                                .get(name)
                                .ok_or_else(|| format!("unknown capability `{name}`"))?;
                            let r = native(&args)?;
                            frames[fi].stack.push(r);
                        }
                    }
                }
                Op::Return => {
                    let ret = frames[fi].stack.pop().unwrap_or(Value::Unit);
                    frames.pop();
                    match frames.last_mut() {
                        Some(caller) => caller.stack.push(ret),
                        None => return Ok(Step::Done(ret)),
                    }
                    continue;
                }
                Op::MakeList(n) => {
                    let n = *n as usize;
                    let at = frames[fi].stack.len() - n;
                    let items = frames[fi].stack.split_off(at);
                    frames[fi].stack.push(Value::list(items));
                }
                Op::MakeMap(n) => {
                    let n = *n as usize;
                    let at = frames[fi].stack.len() - n * 2;
                    let flat = frames[fi].stack.split_off(at); // [k0, v0, k1, v1, ...]
                    let mut entries: Vec<(Value, Value)> = Vec::with_capacity(n);
                    let mut it = flat.into_iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        match entries.iter_mut().find(|(ek, _)| *ek == k) {
                            Some(slot) => slot.1 = v,
                            None => entries.push((k, v)),
                        }
                    }
                    frames[fi].stack.push(Value::map(entries));
                }
                Op::Index => {
                    let idx = pop!();
                    let base = pop!();
                    match (base, idx) {
                        (Value::List(xs), Value::Int(i)) => {
                            let xs = xs.borrow();
                            let i = if i < 0 { i + xs.len() as i64 } else { i };
                            match xs.get(i as usize) {
                                Some(v) => frames[fi].stack.push(v.clone()),
                                None => return Err(format!("list index {i} out of bounds")),
                            }
                        }
                        (Value::Map(m), k) => {
                            let found = m
                                .borrow()
                                .iter()
                                .find(|(ek, _)| *ek == k)
                                .map(|(_, v)| v.clone());
                            match found {
                                Some(v) => frames[fi].stack.push(v),
                                None => return Err(format!("map has no key {k}")),
                            }
                        }
                        (Value::Str(_), _) => {
                            return Err(
                                "strings aren't indexable; use `split(s, \"\")` to get characters"
                                    .into(),
                            )
                        }
                        (Value::List(_), _) => return Err("list index must be an Int".into()),
                        _ => return Err("indexing expects a list[Int] or map[key]".into()),
                    }
                }
                Op::SetIndex => {
                    let v = pop!();
                    let idx = pop!();
                    let base = pop!();
                    match (base, idx) {
                        (Value::List(xs), Value::Int(i)) => {
                            let mut xs = xs.borrow_mut();
                            let n = xs.len() as i64;
                            let i = if i < 0 { i + n } else { i };
                            if i < 0 || i >= n {
                                return Err(format!("list index {i} out of bounds"));
                            }
                            xs[i as usize] = v;
                        }
                        (Value::Map(m), k) => {
                            let mut m = m.borrow_mut();
                            match m.iter_mut().find(|(ek, _)| *ek == k) {
                                Some(slot) => slot.1 = v,
                                None => m.push((k, v)),
                            }
                        }
                        (Value::Str(_), _) => {
                            return Err("strings aren't indexable; they're immutable".into())
                        }
                        (Value::List(_), _) => return Err("list index must be an Int".into()),
                        _ => return Err("index-assign expects a list[Int] or map[key]".into()),
                    }
                    frames[fi].stack.push(Value::Unit);
                }
                Op::MakeStruct(name_idx, n) => {
                    let name = const_str(&func.consts[*name_idx as usize])?;
                    let n = *n as usize;
                    let at = frames[fi].stack.len() - n * 2;
                    let flat = frames[fi].stack.split_off(at); // [k0, v0, k1, v1, ...]
                    let mut fields = Vec::with_capacity(n);
                    let mut it = flat.into_iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        let key = match k {
                            Value::Str(s) => (*s).clone(),
                            _ => return Err("struct field name must be a string".into()),
                        };
                        fields.push((key, v));
                    }
                    frames[fi]
                        .stack
                        .push(Value::Struct(Rc::new(StructObj { name, fields })));
                }
                Op::GetField(name_idx) => {
                    let name = const_str(&func.consts[*name_idx as usize])?;
                    let base = pop!();
                    match base {
                        Value::Struct(s) => match s.fields.iter().find(|(k, _)| *k == name) {
                            Some((_, v)) => frames[fi].stack.push(v.clone()),
                            None => return Err(format!("no field `{name}`")),
                        },
                        _ => return Err(format!("`.{name}` on a non-struct value")),
                    }
                }
                Op::MakeEnum(name_idx, tag, n) => {
                    let enum_name = const_str(&func.consts[*name_idx as usize])?;
                    let n = *n as usize;
                    let at = frames[fi].stack.len() - n;
                    let payload = frames[fi].stack.split_off(at);
                    // the compiler stores "Enum::Variant" so we split it here.
                    let (en, variant) = match enum_name.split_once("::") {
                        Some((e, v)) => (e.to_string(), v.to_string()),
                        None => (enum_name.clone(), enum_name.clone()),
                    };
                    frames[fi].stack.push(Value::Enum(Rc::new(EnumObj {
                        enum_name: en,
                        tag: *tag,
                        variant,
                        payload,
                    })));
                }
                Op::GetTag => {
                    let v = pop!();
                    match v {
                        Value::Enum(e) => frames[fi].stack.push(Value::Int(e.tag as i64)),
                        _ => return Err("match scrutinee is not an enum value".into()),
                    }
                }
                Op::GetVariantName(name_idx) => {
                    let name = const_str(&func.consts[*name_idx as usize])?;
                    let v = pop!();
                    match v {
                        Value::Enum(e) => frames[fi].stack.push(Value::Bool(e.variant == name)),
                        _ => frames[fi].stack.push(Value::Bool(false)),
                    }
                }
                Op::GetPayload(i) => {
                    let v = pop!();
                    match v {
                        Value::Enum(e) => {
                            let item = e
                                .payload
                                .get(*i as usize)
                                .cloned()
                                .ok_or("payload index out of range")?;
                            frames[fi].stack.push(item);
                        }
                        _ => return Err("payload access on non-enum".into()),
                    }
                }
                Op::MakeClosure(fidx, ncap) => {
                    let n = *ncap as usize;
                    let at = frames[fi].stack.len() - n;
                    let upvals = frames[fi].stack.split_off(at);
                    frames[fi].stack.push(Value::Closure(Rc::new(ClosureObj {
                        func: *fidx as usize,
                        upvals,
                    })));
                }
            }
            frames[fi].ip += 1;
        }
    }

    /// Build a fresh call frame: locals sized to the function, args in the low
    /// slots, an empty operand stack.
    fn make_frame(&self, idx: usize, args: Vec<Value>, upvals: Vec<Value>) -> Frame {
        let func = &self.prog.funcs[idx];
        let mut locals: Vec<Value> = vec![Value::Unit; func.n_locals as usize];
        for (i, a) in args.into_iter().enumerate() {
            locals[i] = a;
        }
        Frame {
            func: idx,
            ip: 0,
            locals,
            stack: Vec::new(),
            upvals,
        }
    }

    /// The initial frame for a `spawn`ed function/closure (called with no args).
    fn task_frame(&self, callee: Value) -> R<Frame> {
        match callee {
            Value::Func(i) => Ok(self.make_frame(i, vec![], Vec::new())),
            Value::Closure(c) => Ok(self.make_frame(c.func, vec![], c.upvals.clone())),
            other => Err(format!("spawn expects a function, got `{other}`")),
        }
    }
}

/// One Vela call in flight on a task's explicit frame stack.
struct Frame {
    func: usize,
    ip: usize,
    locals: Vec<Value>,
    stack: Vec<Value>,
    upvals: Vec<Value>,
}

/// A cooperative task: its own frame stack plus scheduling state.
struct Task {
    frames: Vec<Frame>,
    status: Status,
}

enum Status {
    Ready,
    Waiting(usize),    // blocked in `join`, waiting for task N to finish
    Sleeping(Instant), // parked in `sleep_ms`, ready again at this instant
    Done(Value),
}

/// Result of stepping one task.
enum Step {
    Done(Value),
    Suspended(usize), // blocked on `join` of task N
    Sleep(u64),       // parked in `sleep_ms` for this many milliseconds
}

fn const_str(c: &Const) -> R<String> {
    match c {
        Const::Str(s) => Ok(s.clone()),
        _ => Err("expected a string constant".into()),
    }
}

fn arith(op: &Op, a: Value, b: Value) -> R<Value> {
    use Value::*;
    Ok(match (op, a, b) {
        (Op::Add, Int(x), Int(y)) => Int(x.checked_add(y).ok_or("integer overflow")?),
        (Op::Sub, Int(x), Int(y)) => Int(x.checked_sub(y).ok_or("integer overflow")?),
        (Op::Mul, Int(x), Int(y)) => Int(x.checked_mul(y).ok_or("integer overflow")?),
        (Op::Div, Int(_), Int(0)) => return Err("integer division by zero".into()),
        (Op::Div, Int(x), Int(y)) => Int(x / y),
        (Op::Mod, Int(_), Int(0)) => return Err("integer modulo by zero".into()),
        (Op::Mod, Int(x), Int(y)) => Int(x % y),
        (Op::Add, Float(x), Float(y)) => Float(x + y),
        (Op::Sub, Float(x), Float(y)) => Float(x - y),
        (Op::Mul, Float(x), Float(y)) => Float(x * y),
        (Op::Div, Float(x), Float(y)) => Float(x / y),
        (Op::Add, Str(x), Str(y)) => Value::str(format!("{x}{y}")),
        (op, a, b) => return Err(format!("`{}` on incompatible types ({a}, {b})", op_sym(op))),
    })
}

fn compare(op: &Op, a: Value, b: Value) -> R<Value> {
    use std::cmp::Ordering;
    use Value::*;
    let ord = match (&a, &b) {
        (Int(x), Int(y)) => Some(x.cmp(y)),
        (Float(x), Float(y)) => x.partial_cmp(y), // None when either is NaN
        (Str(x), Str(y)) => Some(x.cmp(y)),
        (Char(x), Char(y)) => Some(x.cmp(y)),
        _ => return Err(format!("cannot compare {a} and {b}")),
    };
    // IEEE: a NaN is unordered, so `<`/`<=`/`>`/`>=` are all false against it —
    // not "equal" (the old `unwrap_or(Equal)` wrongly made `nan <= x` true).
    Ok(Value::Bool(match ord {
        None => false,
        Some(ord) => match op {
            Op::Lt => ord == Ordering::Less,
            Op::Le => ord != Ordering::Greater,
            Op::Gt => ord == Ordering::Greater,
            Op::Ge => ord != Ordering::Less,
            _ => unreachable!(),
        },
    }))
}

fn op_sym(op: &Op) -> &'static str {
    match op {
        Op::Add => "+",
        Op::Sub => "-",
        Op::Mul => "*",
        Op::Div => "/",
        Op::Mod => "%",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_result(src: &str) -> R<Value> {
        let ast = vela_parser::parse(src).expect("parse");
        let prog = match vela_compiler::compile(&ast) {
            Ok(p) => p,
            Err(e) => panic!("compile: {}", e.msg),
        };
        Vm::new(prog).run()
    }

    fn run_src(src: &str) -> Value {
        run_result(src).expect("run")
    }

    #[test]
    fn list_index_out_of_bounds_is_a_runtime_error() {
        // read past the end
        let read = run_result("fn main() {\n  let xs = [1, 2]\n  xs[5]\n}");
        assert!(
            matches!(&read, Err(m) if m.contains("out of bounds")),
            "read OOB should error, got {read:?}"
        );
        // index-assign past the end
        let write = run_result("fn main() {\n  let xs = [1, 2]\n  xs[5] = 9\n}");
        assert!(
            matches!(&write, Err(m) if m.contains("out of bounds")),
            "index-assign OOB should error, got {write:?}"
        );
    }

    #[test]
    fn indexing_the_wrong_type_gives_a_pointed_error() {
        // A Str isn't indexable (no char type; split(s, "") is the way) — the
        // error must say so, not the generic "list[Int] or map[key]".
        let str_idx = run_result("fn main() {\n  let s = \"hi\"\n  s[0]\n}");
        assert!(
            matches!(&str_idx, Err(m) if m.contains("strings aren't indexable")),
            "indexing a Str should point at split, got {str_idx:?}"
        );
        // A List with a non-Int index names the real problem.
        let bad_idx = run_result("fn main() {\n  let xs = [1, 2]\n  xs[\"a\"]\n}");
        assert!(
            matches!(&bad_idx, Err(m) if m.contains("index must be an Int")),
            "list index must be an Int, got {bad_idx:?}"
        );
    }

    #[test]
    fn displaying_a_self_referential_value_terminates() {
        // `push(xs, xs)` makes a list contain itself; formatting it used to
        // recurse forever and abort the VM. It must now terminate with `...`.
        use std::cell::RefCell;
        use std::rc::Rc;
        let inner = Rc::new(RefCell::new(vec![Value::Int(1)]));
        let cyclic = Value::List(inner.clone());
        inner.borrow_mut().push(cyclic.clone());
        let s = format!("{cyclic}"); // must not stack-overflow
        assert!(
            s.contains("..."),
            "deep/cyclic value should truncate, got {s:?}"
        );
        assert!(s.starts_with("[1, ["), "got {s:?}");
        // `==` on the cycle must also not overflow: identical Rcs short-circuit
        // to equal, and ordinary equality still works.
        assert!(cyclic == cyclic.clone(), "a value equals itself");
        assert_eq!(
            Value::list(vec![Value::Int(1), Value::Int(2)]),
            Value::list(vec![Value::Int(1), Value::Int(2)])
        );
        assert_ne!(
            Value::list(vec![Value::Int(1)]),
            Value::list(vec![Value::Int(2)])
        );
    }

    #[test]
    fn nan_comparisons_follow_ieee_all_false() {
        // NaN is unordered: `<`, `<=`, `>`, `>=` against it are all false (the
        // old `unwrap_or(Equal)` wrongly made `nan <= x` and `nan >= x` true).
        // NaN comes from 0.0/0.0 through bindings so it isn't const-folded.
        let cmp = |expr: &str| {
            run_src(&format!(
                "fn main() {{\n  let z = 0.0\n  let nan = z / z\n  let one = 1.0\n  {expr}\n}}"
            ))
        };
        for expr in [
            "nan < one",
            "nan <= one",
            "nan > one",
            "nan >= one",
            "nan <= nan",
        ] {
            assert_eq!(cmp(expr), Value::Bool(false), "{expr} should be false");
        }
        // sanity controls: ordinary float comparison still works
        assert_eq!(cmp("one < nan"), Value::Bool(false)); // unordered either way
        assert_eq!(
            run_src("fn main() {\n  let a = 1.0\n  let b = 2.0\n  a < b\n}"),
            Value::Bool(true)
        );
        assert_eq!(
            run_src("fn main() {\n  let a = 1.0\n  let b = 2.0\n  a >= b\n}"),
            Value::Bool(false)
        );
    }

    #[test]
    fn arithmetic_runtime_errors_do_not_panic() {
        // The zero comes through a binding so it isn't folded at compile time.
        let div0 = run_result("fn main() {\n  let z = 0\n  1 / z\n}");
        assert!(
            matches!(&div0, Err(m) if m.contains("division by zero")),
            "1/0 should be a runtime error, got {div0:?}"
        );
        let mod0 = run_result("fn main() {\n  let z = 0\n  7 % z\n}");
        assert!(
            matches!(&mod0, Err(m) if m.contains("modulo by zero")),
            "7%0 should be a runtime error, got {mod0:?}"
        );
        // Mixing Int and Float is a runtime type error (docs: mixing kinds is
        // an error), not a panic — it falls through to the incompatible-types
        // arm of `binop`.
        let mixed = run_result("fn main() {\n  let a = 1\n  let b = 2.0\n  a + b\n}");
        assert!(
            matches!(&mixed, Err(m) if m.contains("incompatible types")),
            "Int + Float should be a runtime error, got {mixed:?}"
        );
        // Integer overflow is a runtime error, not a silent wraparound — same
        // "no silent corruption" stance as div-by-zero above. Bindings keep the
        // compiler from const-folding (and evaluating) the overflowing op.
        let over = run_result("fn main() {\n  let m = 9223372036854775807\n  m + 1\n}");
        assert!(
            matches!(&over, Err(m) if m.contains("overflow")),
            "i64::MAX + 1 should be a runtime error, got {over:?}"
        );
        // Negating i64::MIN also overflows (`-i64::MIN` has no i64 value). Build
        // i64::MIN as `-MAX - 1` (both steps in range) so the Neg is the first
        // overflowing op.
        let neg =
            run_result("fn main() {\n  let m = -9223372036854775807 - 1\n  let r = -m\n  r\n}");
        assert!(
            matches!(&neg, Err(m) if m.contains("overflow")),
            "-i64::MIN should be a runtime error, got {neg:?}"
        );
    }

    #[test]
    fn match_selects_arm_and_binds_payload() {
        // Pattern matching on enum variants was only exercised through golden
        // examples. Lock the runtime: the right arm is chosen, single- and
        // multi-field payloads bind, a nullary variant matches, and `_` is the
        // catch-all.
        const SHAPE: &str = "enum Shape { Circle(Int), Rect(Int, Int), Dot }\n\
             fn area(s) {\n  match s {\n    Circle(r) => 3 * r * r,\n    Rect(w, h) => w * h,\n    Dot => 0,\n  }\n}\n";
        assert_eq!(
            run_src(&format!("{SHAPE}fn main() {{ area(Circle(10)) }}")),
            Value::Int(300) // single-field bind: 3 * 10 * 10
        );
        assert_eq!(
            run_src(&format!("{SHAPE}fn main() {{ area(Rect(4, 5)) }}")),
            Value::Int(20) // two-field bind: 4 * 5
        );
        assert_eq!(
            run_src(&format!("{SHAPE}fn main() {{ area(Dot) }}")),
            Value::Int(0) // nullary variant
        );
        // `_` catches everything the explicit arms didn't.
        const PICK: &str =
            "enum E { A, B, C }\nfn pick(e) {\n  match e {\n    A => 1,\n    _ => 99,\n  }\n}\n";
        assert_eq!(
            run_src(&format!("{PICK}fn main() {{ pick(A) }}")),
            Value::Int(1)
        );
        assert_eq!(
            run_src(&format!("{PICK}fn main() {{ pick(C) }}")),
            Value::Int(99)
        );
    }

    #[test]
    fn try_and_coalesce_runtime_paths() {
        // `?` and `??` were only exercised through the golden result.vl. Lock
        // the four runtime outcomes on a bare Vm.
        //
        // `?` on Ok unwraps the value.
        assert_eq!(
            run_src("fn g() { Ok(42) }\nfn main() { g()? }"),
            Value::Int(42)
        );
        // `?` on Err early-returns the Err from the enclosing fn — observed via
        // `??` (if `?` did NOT early-return, `via` wouldn't yield the Err and
        // the coalesce wouldn't pick the default).
        assert_eq!(
            run_src(
                "fn g() { Err(\"x\") }\nfn via() { let r = g()?\n  r }\nfn main() { via() ?? -1 }"
            ),
            Value::Int(-1)
        );
        // `??` returns the inner value on Some and the default on None.
        assert_eq!(run_src("fn main() { Some(7) ?? 0 }"), Value::Int(7));
        assert_eq!(run_src("fn main() { None ?? 0 }"), Value::Int(0));
    }

    #[test]
    fn filter_and_fold_run_the_closure_per_item() {
        // The higher-order list intrinsics were only exercised through the
        // golden example. Lock them on a bare Vm.
        assert_eq!(
            run_src("fn main() {\n  filter([1, 2, 3, 4], |x| x % 2 == 0)\n}"),
            Value::list(vec![Value::Int(2), Value::Int(4)])
        );
        assert_eq!(
            run_src("fn main() {\n  fold([1, 2, 3, 4], 0, |acc, x| acc + x)\n}"),
            Value::Int(10)
        );
        // a filter predicate that returns a non-Bool is a runtime error, not a
        // panic or a silent pass.
        let bad = run_result("fn main() {\n  filter([1, 2], |x| x)\n}");
        assert!(
            matches!(&bad, Err(m) if m.contains("must return a Bool")),
            "non-Bool predicate should error, got {bad:?}"
        );
    }

    #[test]
    fn spawn_and_wait_roundtrip_and_chain() {
        // The cooperative scheduler (spawn/wait, Step::Done/Suspended,
        // Status::Waiting→Ready resume) was only exercised through the golden
        // example. Lock it on a bare Vm.
        //
        // basic roundtrip: a spawned task's value is returned by wait.
        assert_eq!(
            run_src("fn main() {\n  let h = spawn(|| 1 + 2)\n  wait(h)\n}"),
            Value::Int(3)
        );
        // chained wait: task `b` waits on task `a`. For this to terminate with
        // the right value, `b` must suspend when `a` isn't done yet and be
        // resumed once it is (Status::Waiting → Ready). If suspend/resume were
        // broken this would hang, error, or return a stale value.
        assert_eq!(
            run_src(
                "fn main() {\n  let a = spawn(|| 21 * 2)\n  let b = spawn(|| wait(a) + 1)\n  wait(b)\n}"
            ),
            Value::Int(43)
        );
    }

    #[test]
    fn concurrent_sleeps_wake_in_deadline_order_not_spawn_order() {
        // sleep_ms is a non-blocking VM builtin: parking a task lets the others
        // run, and the scheduler's timer re-queues them in deadline order. Three
        // tasks sleep 6/2/4 ms and append their delay digit to a shared signal
        // accumulator (signal/read/write are VM intrinsics, available on a bare
        // Vm). Overlapping sleeps wake in deadline order → 2, then 4, then 6 →
        // 246; a blocking sleep would run them in spawn order → 624. The result
        // discriminates the two.
        let src = "fn main() {\n  \
            let log = signal(0)\n  \
            let a = spawn(|| { sleep_ms(6)  write(log, read(log) * 10 + 6) })\n  \
            let b = spawn(|| { sleep_ms(2)  write(log, read(log) * 10 + 2) })\n  \
            let c = spawn(|| { sleep_ms(4)  write(log, read(log) * 10 + 4) })\n  \
            wait(a)  wait(b)  wait(c)\n  \
            read(log)\n}";
        assert_eq!(
            run_src(src),
            Value::Int(246),
            "sleepers should wake in deadline order (concurrent), not spawn order"
        );
    }

    #[test]
    fn reactive_signals_rerun_dependents_on_write() {
        // The reactive core (signal/read/write/effect/computed) was only
        // exercised through the golden-text example. Lock the core contract on
        // a bare Vm: a `write` re-runs whatever read the signal.
        //
        // computed: a derived signal re-computes when its dependency changes.
        // If `doubled` did NOT re-run, read(doubled) would still be 2.
        assert_eq!(
            run_src(
                "fn main() {\n  let count = signal(1)\n  let doubled = computed(|| read(count) * 2)\n  write(count, 5)\n  read(doubled)\n}"
            ),
            Value::Int(10)
        );
        // effect: re-runs on dependency write. The effect reads `count` (so it
        // subscribes to it) and writes `log`; it does NOT read `log`, so there
        // is no feedback loop. Initial run sets log=101, the write re-runs it.
        assert_eq!(
            run_src(
                "fn main() {\n  let count = signal(1)\n  let log = signal(0)\n  effect(|| write(log, read(count) + 100))\n  write(count, 5)\n  read(log)\n}"
            ),
            Value::Int(105)
        );
    }

    #[test]
    fn closures_capture_upvalues_by_value() {
        // `f` captures `x` (= 1) at creation; mutating `x` afterward must NOT
        // change the already-built closure (ADR 0006: capture by value).
        assert_eq!(
            run_src("fn main() {\n  let x = 1\n  let f = || x\n  x = 2\n  f()\n}"),
            Value::Int(1)
        );
        // control: the mutation did happen — `x` itself is now 2, so the test
        // above proves by-value capture, not that assignment is a no-op.
        assert_eq!(
            run_src("fn main() {\n  let x = 1\n  let f = || x\n  x = 2\n  x\n}"),
            Value::Int(2)
        );
    }
}
