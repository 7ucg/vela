//! vela-host library: compile + run a `.vl` program and turn the scene its
//! `main()` returns into a Velora node. The `vela-host` binary renders it in a
//! window; this split keeps the language→scene pipeline testable without a GPU.
//!
//! shortcut: single source, no `use` imports (the host loads one file). upgrade:
//! reuse vela-cli's module loader once it's exposed as a library.

use velavm::{Value, Vm};
use velora_engine::Node;

/// Parse and compile `src`, returning a VM with the standard library registered
/// and ready to [`Vm::run`]. The host registers its own extra natives (e.g.
/// `frame`) on the returned VM before running it, and may run it repeatedly —
/// each `run()` restarts from `main`, so re-running drives a per-frame redraw.
pub fn compile_src(src: &str) -> Result<Vm, String> {
    let ast = vela_parser::parse(src).map_err(|errs| {
        let msg = errs.first().map(|e| e.msg.clone()).unwrap_or_default();
        format!("parse error: {msg}")
    })?;
    // Host-provided natives, declared so name resolution accepts them; `main.rs`
    // registers them on the returned VM: `frame` (the frame counter), `mouse`
    // (pointer x/y/down), and `recall`/`remember` (cross-frame state).
    let prog = vela_compiler::compile_with_natives(&ast, &["frame", "mouse", "recall", "remember"])
        .map_err(|e| format!("compile error: {}", e.msg))?;
    let mut vm = Vm::new(prog);
    vela_std::register_std(&mut vm);
    Ok(vm)
}

/// Convert a scene value (a `.vl` `main()` return) into a node.
pub fn scene_of(scene: &Value) -> Result<Node, String> {
    vela_std::scene_to_node(scene).map_err(|e| format!("main() must return a scene map: {e}"))
}

/// One-shot: compile, run once, and build the scene. For a static render or a
/// test; the reactive host uses [`compile_src`] + repeated [`Vm::run`] instead.
pub fn build_scene(src: &str) -> Result<Node, String> {
    let vm = compile_src(src)?;
    let scene = vm.run().map_err(|e| format!("runtime error: {e}"))?;
    scene_of(&scene)
}
