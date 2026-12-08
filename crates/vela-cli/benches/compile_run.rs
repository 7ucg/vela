//! A tiny timing harness (no criterion, no nightly `#[bench]`): compile and run
//! a representative program many times and print average per-phase timings.
//! Run with `cargo bench -p vela-cli`. It self-checks the program's result, so
//! a regression that breaks correctness fails the bench, not just slows it.
//! shortcut: wall-clock averages, single workload — upgrade to criterion +
//! more workloads when perf becomes a real tracked metric.

use std::time::Instant;

const SOURCE: &str = "\
fn sum_to(n) {
  let mut acc = 0
  for i in range(0, n) {
    acc = acc + i
  }
  acc
}
fn main() {
  sum_to(1000)
}
";

fn compile(src: &str) -> vela_bytecode::Program {
    let ast = vela_parser::parse(src).unwrap_or_else(|_| panic!("parse failed"));
    if vela_types::check(&ast).is_err() {
        panic!("type check failed");
    }
    vela_compiler::compile(&ast).unwrap_or_else(|e| panic!("compile failed: {}", e.msg))
}

fn run(program: vela_bytecode::Program) -> velavm::Value {
    let mut vm = velavm::Vm::new(program);
    vela_std::register_std(&mut vm);
    vm.run().unwrap_or_else(|e| panic!("run failed: {e}"))
}

fn main() {
    let iters: u32 = 500;

    // Correctness self-check: 0 + 1 + … + 999 = 499500.
    let program = compile(SOURCE);
    let result = run(program.clone());
    assert_eq!(
        result,
        velavm::Value::Int(499_500),
        "workload result changed"
    );

    let t = Instant::now();
    for _ in 0..iters {
        let _ = compile(SOURCE);
    }
    let compile_avg = t.elapsed() / iters;

    let t = Instant::now();
    for _ in 0..iters {
        let _ = run(program.clone());
    }
    let run_avg = t.elapsed() / iters;

    println!("vela bench — workload `sum_to(1000)`, {iters} iters");
    println!("  compile (parse+check+codegen): {compile_avg:?} avg");
    println!("  run (vm):                      {run_avg:?} avg");
}
