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
