//! Compile-time errors point at the source: `path:line:col: error: <msg>` with
//! the offending line and a `^` caret. Covers a parse error, an undefined name
//! (compile), and an arity mismatch (type check) — all three reach a span.

use std::process::Command;

fn run_src(tag: &str, src: &str) -> std::process::Output {
    let path = std::env::temp_dir().join(format!("vela-diag-{}-{tag}.vl", std::process::id()));
    std::fs::write(&path, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(["run", path.to_str().unwrap()])
        .output()
        .expect("failed to run vela");
    let _ = std::fs::remove_file(&path);
    out
}

/// A parse error reports the line:col where the parser gave up, with a caret.
#[test]
fn parse_error_has_span_and_caret() {
    let out = run_src("parse", "fn main() {\n  let x = 1 +\n}\n");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(":3:1: error: ") && err.contains("\n  }\n  ^"),
        "expected a line:col parse diagnostic with a caret, got:\n{err}"
    );
}

/// An undefined name is a compile error carrying the name's span; the caret
/// sits under the name (`nope` at column 9).
#[test]
fn undefined_name_points_at_the_name() {
    let out = run_src("undef", "fn main() {\n  print(nope)\n}\n");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(":2:9: error: undefined name `nope`") && err.contains("\n          ^"),
        "expected the caret under `nope`, got:\n{err}"
    );
}

/// An undefined name near a known one gets a `help: did you mean` note under
/// the caret (`cout` → the local `count`, edit distance 1).
#[test]
fn undefined_name_suggests_nearest() {
    let out = run_src("hint", "fn main() {\n  let count = 1\n  print(cout)\n}\n");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("error: undefined name `cout`")
            && err.contains("\n  help: did you mean `count`?\n"),
        "expected a `did you mean` hint after the caret, got:\n{err}"
    );
}

/// An arity mismatch is a type-check error with the call's span.
#[test]
fn arity_mismatch_points_at_the_call() {
    let out = run_src(
        "arity",
        "fn main() {\n  let y = add(1)\n}\nfn add(a, b) { a + b }\n",
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(":2:11: error: `add` takes 2 argument(s), but 1 were given")
            && err.contains("\n  help: `add` is defined as `add(a, b)`\n"),
        "expected an arity diagnostic with the signature hint, got:\n{err}"
    );
}
