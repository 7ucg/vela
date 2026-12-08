//! Vela on the web (M3). The language core compiled to `wasm32-unknown-unknown`
//! with a minimal, no-bindgen ABI:
//!
//!   * `vela_alloc(len) -> ptr` / `vela_free(ptr, len)` — hand the module a
//!     buffer, write your UTF-8 source into it.
//!   * `vela_run(ptr, len) -> i32` — parse, compile and run that source.
//!     Returns 0 ok, 1 parse error, 2 compile error, 3 runtime error.
//!
//! The host-independent stdlib (`vela_std::register_pure`) runs here too:
//! `to_str len range` + strings, numbers, lists, maps, `layout`/`hit_test`.
//! Only the host-only natives (fs/env/clock/http) are cfg'd out on wasm.
//! The one host import, `vela_host_print(ptr, len)`, is how `print(...)` reaches
//! the page (wire it to `console.log` / the DOM in the JS loader). A DOM/fetch
//! bridge is the next M3 step.

use velavm::{Value, Vm};

#[link(wasm_import_module = "env")]
extern "C" {
    /// Host-provided sink for `print` output (e.g. `console.log`). Imported
    /// from the `env` module — the JS loader supplies it at instantiation.
    fn vela_host_print(ptr: *const u8, len: usize);
    /// Host-provided frame counter for the reactive entry point. The JS loader
    /// backs it with a value it bumps each `requestAnimationFrame` — the web
    /// mirror of the desktop host's `frame()` native.
    fn vela_host_frame() -> i64;
    /// Pointer state for `mouse()` — the JS loader backs these with the canvas
    /// pointer position (CSS px) and button/touch state (0/1).
    fn vela_host_mouse_x() -> i64;
    fn vela_host_mouse_y() -> i64;
    fn vela_host_mouse_down() -> i64;
    /// Drain one queued key for `keys()`: a Unicode codepoint (> 0), or a
    /// special key (-8 backspace, -13 enter), or 0 when the queue is empty.
    fn vela_host_key_next() -> i64;
    /// Drain accumulated wheel/scroll delta (CSS px) since the last call for
    /// `scroll()`; positive is a downward scroll. The JS loader sums wheel
    /// events and returns the total, resetting to 0.
    fn vela_host_scroll_dy() -> i64;
    /// Sink for a rendered scene: the draw commands as a JSON array. The JS
    /// loader paints them onto a canvas (vs `vela_host_print`, which is text).
    fn vela_host_render(ptr: *const u8, len: usize);
}

fn host_render(s: &str) {
    unsafe { vela_host_render(s.as_ptr(), s.len()) }
}

thread_local! {
    /// Cross-frame store behind `recall`/`remember` in the reactive web loop —
    /// the program re-runs each frame, so its state lives here, not in locals.
    static STORE: std::cell::RefCell<std::collections::HashMap<String, Value>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn host_print(s: &str) {
    unsafe { vela_host_print(s.as_ptr(), s.len()) }
}

/// Allocate `len` bytes for the host to write source into; returns the pointer.
#[no_mangle]
pub extern "C" fn vela_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Free a buffer previously handed out by `vela_alloc`.
///
/// # Safety
/// `ptr`/`len` must come from a prior `vela_alloc(len)` and not be used after.
#[no_mangle]
pub unsafe extern "C" fn vela_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// Run a Vela program given as UTF-8 at `ptr..ptr+len`.
///
/// # Safety
/// `ptr`/`len` must describe a valid, initialized UTF-8 buffer.
#[no_mangle]
pub unsafe extern "C" fn vela_run(ptr: *const u8, len: usize) -> i32 {
    let src = match std::str::from_utf8(std::slice::from_raw_parts(ptr, len)) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let ast = match vela_parser::parse(src) {
        Ok(a) => a,
        Err(_) => return 1,
    };
    let prog = match vela_compiler::compile(&ast) {
        Ok(p) => p,
        Err(_) => return 2,
    };
    run_program(prog)
}

/// Run a pre-compiled `.vlb` bytecode artifact given at `ptr..ptr+len`. This is
/// what `vela build --target web` ships — the module resolution / compilation
/// already happened on the host, so multi-file programs (`use`) work here too.
/// Returns 0 ok, 2 bad artifact, 3 runtime error.
///
/// # Safety
/// `ptr`/`len` must describe a valid buffer holding a `.vlb` blob.
#[no_mangle]
pub unsafe extern "C" fn vela_run_vlb(ptr: *const u8, len: usize) -> i32 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    match vela_bytecode::Program::from_vlb(bytes) {
        Ok(prog) => run_program(prog),
        Err(_) => 2,
    }
}

/// Reactive entry: run a program that may call `frame()`, backed by the
/// `vela_host_frame` import. The JS loader bumps that counter each
/// `requestAnimationFrame` and calls this again, so the scene animates — the
/// web mirror of the desktop host's per-frame redraw.
///
/// shortcut: recompiles the source every frame (dead simple, stateless ABI).
/// upgrade: a persistent VM handle (leak a `Box<Vm>`, return its ptr) so parse
/// + compile happen once, when a real app's per-frame cost matters.
///
/// # Safety
/// `ptr`/`len` must describe a valid, initialized UTF-8 buffer.
#[no_mangle]
pub unsafe extern "C" fn vela_run_reactive(ptr: *const u8, len: usize) -> i32 {
    let src = match std::str::from_utf8(std::slice::from_raw_parts(ptr, len)) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let ast = match vela_parser::parse(src) {
        Ok(a) => a,
        Err(_) => return 1,
    };
    let prog = match vela_compiler::compile_with_natives(&ast, &["frame"]) {
        Ok(p) => p,
        Err(_) => return 2,
    };
    let mut vm = setup_vm(prog);
    vm.register(
        "frame",
        Box::new(|_: &[Value]| Ok(Value::Int(unsafe { vela_host_frame() }))),
    );
    match vm.run() {
        Ok(_) => 0,
        Err(_) => 3,
    }
}

/// A VM with the browser stdlib: the host-independent natives plus the `print`
/// host bridge (the one capability `register_pure` leaves to each target).
fn setup_vm(prog: vela_bytecode::Program) -> Vm {
    let mut vm = Vm::new(prog);
    // the host-independent stdlib (to_str/len/range/strings/lists/map/math/…)
    vela_std::register_pure(&mut vm);
    vm.register(
        "print",
        Box::new(|args: &[Value]| {
            let line = args
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(" ");
            host_print(&line);
            Ok(Value::Unit)
        }),
    );
    vm
}

/// Set up a VM with the browser stdlib and run `prog`. Returns 0 on success,
/// 3 on a runtime error.
fn run_program(prog: vela_bytecode::Program) -> i32 {
    match setup_vm(prog).run() {
        Ok(_) => 0,
        Err(_) => 3,
    }
}

/// Register the reactive host natives — `frame()`, `mouse()`, `recall`/`remember`
/// — the web mirror of the desktop host (backed by JS imports and `STORE`).
fn register_reactive(vm: &mut Vm) {
    vm.register(
        "frame",
        Box::new(|_: &[Value]| Ok(Value::Int(unsafe { vela_host_frame() }))),
    );
    vm.register(
        "mouse",
        Box::new(|_: &[Value]| {
            let down = unsafe { vela_host_mouse_down() } != 0;
            Ok(Value::map(vec![
                (Value::str("x"), Value::Int(unsafe { vela_host_mouse_x() })),
                (Value::str("y"), Value::Int(unsafe { vela_host_mouse_y() })),
                (Value::str("down"), Value::Bool(down)),
            ]))
        }),
    );
    vm.register(
        "keys",
        Box::new(|_: &[Value]| {
            let mut chars = Vec::new();
            let mut back = 0i64;
            let mut enter = false;
            loop {
                let code = unsafe { vela_host_key_next() };
                if code == 0 {
                    break;
                } else if code == -8 {
                    back += 1;
                } else if code == -13 {
                    enter = true;
                } else if code > 0 {
                    if let Some(c) = char::from_u32(code as u32) {
                        chars.push(Value::str(c.to_string()));
                    }
                }
            }
            Ok(Value::map(vec![
                (Value::str("chars"), Value::list(chars)),
                (Value::str("back"), Value::Int(back)),
                (Value::str("enter"), Value::Bool(enter)),
            ]))
        }),
    );
    vm.register(
        "scroll",
        Box::new(|_: &[Value]| {
            let dy = unsafe { vela_host_scroll_dy() };
            Ok(Value::map(vec![(Value::str("dy"), Value::Int(dy))]))
        }),
    );
    vm.register(
        "recall",
        Box::new(|a: &[Value]| match a {
            [Value::Str(k), d] => Ok(STORE
                .with(|s| s.borrow().get(k.as_str()).cloned())
                .unwrap_or_else(|| d.clone())),
            _ => Err("recall(key, default): key must be a string".into()),
        }),
    );
    vm.register(
        "remember",
        Box::new(|a: &[Value]| match a {
            [Value::Str(k), v] => {
                STORE.with(|s| s.borrow_mut().insert(k.to_string(), v.clone()));
                Ok(v.clone())
            }
            _ => Err("remember(key, value): key must be a string".into()),
        }),
    );
}

/// Render entry for the web build: run a `.vlb` whose `main()` returns a scene,
/// lay it out, and hand the draw commands (JSON) to the canvas painter via
/// `vela_host_render`. Reactive — the loader calls this each `requestAnimationFrame`,
/// so `frame()`/`mouse()`/`recall`/`remember` animate and react. Returns 0 if a
/// scene was rendered, 4 if `main()` ran but returned a non-scene (its `print()`
/// output already reached the host), 2 bad artifact, 3 runtime error.
///
/// # Safety
/// `ptr`/`len` must describe a valid buffer holding a `.vlb` blob.
#[no_mangle]
pub unsafe extern "C" fn vela_render_vlb(ptr: *const u8, len: usize) -> i32 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let prog = match vela_bytecode::Program::from_vlb(bytes) {
        Ok(p) => p,
        Err(_) => return 2,
    };
    let mut vm = setup_vm(prog);
    register_reactive(&mut vm);
    let scene = match vm.run() {
        Ok(s) => s,
        Err(e) => {
            host_print(&format!("RUNTIME ERROR: {}", e));
            return 3;
        }
    };
    match vela_std::layout_json(&scene) {
        Ok(json) => {
            host_render(&json);
            0
        }
        Err(_) => 4, // ran, but main() didn't return a scene — it printed instead
    }
}
