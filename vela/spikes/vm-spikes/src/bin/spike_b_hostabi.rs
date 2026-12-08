//! Spike B (ADR 0003) — the host/capability ABI, end to end.
//!
//! Proves the ONE calling convention works for both a sync and an async host
//! function, with real suspend/resume, in a cooperative single-threaded loop
//! (the ADR 0002 VM model). No tokio, no threads — a virtual clock drives timers,
//! exactly where a real VM would plug in the OS executor.
//!
//! What it demonstrates:
//!   - sync host call (`print`)        → Outcome::Return, task continues inline
//!   - async host call (`sleep`)       → Outcome::Pending(token), task parks & resumes
//!   - failing host call (`open`)      → Outcome::Fail, task takes the error path
//!   - two tasks interleave by the scheduler, ordered by wake time
//!
//! Run with: cargo run --release --bin spike_b_hostabi

use std::collections::HashMap;

// ---- VM value (tiny) -------------------------------------------------------
#[derive(Clone, Debug)]
enum Value {
    Unit,
    Int(i64),
    Str(String),
}

// ---- The ABI (ADR 0003) ----------------------------------------------------
/// Every host function returns one of these. This is the whole contract.
enum Outcome {
    Return(Value), // completed synchronously
    Fail(Value),   // produced a Vela `err(...)`
    Pending(u64),  // async: VM suspends the task; host resolves the token later
}

/// What a host function can touch during one call: build values + the async side
/// (create a token, register a timer). In a real VM this is the capability's view.
struct HostCtx<'a> {
    clock: u64,
    next_token: &'a mut u64,
    timers: &'a mut Vec<(u64, u64)>, // (wake_time, token)
}
impl<'a> HostCtx<'a> {
    fn async_after(&mut self, ms: u64) -> u64 {
        let token = *self.next_token;
        *self.next_token += 1;
        self.timers.push((self.clock + ms, token));
        token
    }
}

/// The single dispatch point. One signature for every capability.
fn host_call(name: &str, args: &[Value], cx: &mut HostCtx) -> Outcome {
    match name {
        "print" => {
            if let Some(Value::Str(s)) = args.first() {
                println!("    [t={:>3}] {}", cx.clock, s);
            }
            Outcome::Return(Value::Unit)
        }
        "sleep" => {
            let ms = if let Some(Value::Int(n)) = args.first() {
                *n as u64
            } else {
                0
            };
            Outcome::Pending(cx.async_after(ms)) // suspend
        }
        "open" => Outcome::Fail(Value::Str("ENOENT: no such file".into())),
        _ => Outcome::Fail(Value::Str(format!("unknown capability `{name}`"))),
    }
}

// ---- A task = a resumable state machine (stands in for VM bytecode) ---------
struct Task {
    id: u64,
    name: String,
    pc: usize,
    nap: u64,              // demo param: how long this task sleeps
    will_fail: bool,       // demo param: take the Fail path?
    resume: Option<Value>, // value delivered when a Pending resolves
    done: bool,
}

impl Task {
    /// Run until the next async suspension (or completion). Sync host calls
    /// happen inline; an async one returns Pending and we stop here.
    fn step(&mut self, cx: &mut HostCtx) -> Outcome {
        loop {
            match self.pc {
                0 => {
                    host_call("print", &[Value::Str(format!("{}: start", self.name))], cx);
                    self.pc = 1;
                }
                1 => {
                    if self.will_fail {
                        self.pc = 10; // jump to error handling
                        match host_call("open", &[Value::Str("/nope".into())], cx) {
                            Outcome::Fail(e) => {
                                self.resume = Some(e);
                            }
                            _ => {}
                        }
                        // fall through to pc=10 next loop
                    } else {
                        self.pc = 2;
                        // async: suspend here, resume at pc=2
                        return host_call("sleep", &[Value::Int(self.nap as i64)], cx);
                    }
                }
                2 => {
                    let woke = self.resume.take().unwrap_or(Value::Unit);
                    host_call(
                        "print",
                        &[Value::Str(format!(
                            "{}: woke (token delivered {:?})",
                            self.name, woke
                        ))],
                        cx,
                    );
                    self.pc = 99;
                }
                10 => {
                    let e = self.resume.take().unwrap_or(Value::Unit);
                    host_call(
                        "print",
                        &[Value::Str(format!("{}: error -> {:?}", self.name, e))],
                        cx,
                    );
                    self.pc = 99;
                }
                _ => {
                    self.done = true;
                    return Outcome::Return(Value::Unit);
                }
            }
        }
    }
}

// ---- The cooperative scheduler (one thread, virtual clock) ------------------
fn main() {
    println!("Spike B — host ABI suspend/resume (cooperative loop)\n");

    let mut tasks = vec![
        Task {
            id: 1,
            name: "fetch-A".into(),
            pc: 0,
            nap: 50,
            will_fail: false,
            resume: None,
            done: false,
        },
        Task {
            id: 2,
            name: "fetch-B".into(),
            pc: 0,
            nap: 20,
            will_fail: false,
            resume: None,
            done: false,
        },
        Task {
            id: 3,
            name: "read-cfg".into(),
            pc: 0,
            nap: 0,
            will_fail: true,
            resume: None,
            done: false,
        },
    ];

    let mut clock: u64 = 0;
    let mut next_token: u64 = 1;
    let mut timers: Vec<(u64, u64)> = Vec::new();
    let mut parked: HashMap<u64, usize> = HashMap::new(); // token -> task index
    let mut runnable: Vec<usize> = (0..tasks.len()).collect();

    loop {
        // drain all currently-runnable tasks
        while let Some(idx) = runnable.pop() {
            let mut cx = HostCtx {
                clock,
                next_token: &mut next_token,
                timers: &mut timers,
            };
            match tasks[idx].step(&mut cx) {
                Outcome::Return(_) => {}
                Outcome::Fail(e) => {
                    println!(
                        "    [t={:>3}] scheduler: task {} failed: {:?}",
                        clock, tasks[idx].id, e
                    );
                }
                Outcome::Pending(token) => {
                    parked.insert(token, idx);
                }
            }
        }

        // all runnable drained → advance virtual clock to the nearest timer
        if timers.is_empty() {
            break;
        }
        // pop the earliest timer
        let (i, &(wake, token)) = timers
            .iter()
            .enumerate()
            .min_by_key(|(_, (w, _))| *w)
            .unwrap();
        timers.remove(i);
        clock = clock.max(wake);

        if let Some(idx) = parked.remove(&token) {
            // deliver the wake time as the resumed value, make it runnable again
            tasks[idx].resume = Some(Value::Int(clock as i64));
            runnable.push(idx);
        }
    }

    let all_done = tasks.iter().all(|t| t.done || t.pc == 99);
    println!("\nAll tasks finished: {all_done}  (virtual clock ended at t={clock})");
    println!("Interleaving check: fetch-B (nap 20) should wake before fetch-A (nap 50).");
}
