//! vela-host library: compile + run a `.vl` program and turn the scene its
//! `main()` returns into a Velora node. The `vela-host` binary renders it in a
//! window; this split keeps the language→scene pipeline testable without a GPU.
//!
//! shortcut: single source, no `use` imports (the host loads one file). upgrade:
//! reuse vela-cli's module loader once it's exposed as a library.

use velora_engine::Node;

/// Parse, compile and run `src`, then convert the scene its `main()` returns
/// into a [`Node`]. The error string names which stage failed.
pub fn build_scene(src: &str) -> Result<Node, String> {
    let ast = vela_parser::parse(src).map_err(|errs| {
        let msg = errs.first().map(|e| e.msg.clone()).unwrap_or_default();
        format!("parse error: {msg}")
    })?;
    let prog = vela_compiler::compile(&ast).map_err(|e| format!("compile error: {}", e.msg))?;
    let mut vm = velavm::Vm::new(prog);
    vela_std::register_std(&mut vm);
    let scene = vm.run().map_err(|e| format!("runtime error: {e}"))?;
    vela_std::scene_to_node(&scene).map_err(|e| format!("main() must return a scene map: {e}"))
}
