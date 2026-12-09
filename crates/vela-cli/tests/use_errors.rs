//! A `use` that points at a file that doesn't exist fails with a clean
//! `cannot read` diagnostic and a non-zero exit — never a panic.

use std::process::Command;

fn vela(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .output()
        .expect("failed to run vela")
}

#[test]
fn use_of_a_missing_module_errors_cleanly() {
    let dir = std::env::temp_dir().join(format!("vela-use-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("root.vl");
    // `use missingmod` resolves to `missingmod.vl` next to this file — which we
    // never create.
    std::fs::write(&root, "use missingmod\nfn main() {\n  print(\"hi\")\n}\n").unwrap();

    let out = vela(&["run", root.to_str().unwrap()]);
    assert!(!out.status.success(), "a missing import should fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("cannot read"),
        "want a read error, got:\n{err}"
    );
    assert!(
        err.contains("missingmod.vl"),
        "should name the missing file:\n{err}"
    );
    // the failure is a clean diagnostic, not a Rust panic
    assert!(!err.contains("panicked"), "must not panic:\n{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn error_in_an_imported_module_points_at_that_module() {
    // A type error (wrong arity) inside an imported module must be reported
    // against that module's path + line, not the root file. Merged multi-file
    // spans are shifted to global offsets and mapped back per module, so a
    // diagnostic lands in the file it actually came from.
    let dir = std::env::temp_dir().join(format!("vela-modspan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // helper.vl: the bad call `add(1)` is on line 4, column 16.
    std::fs::write(
        dir.join("helper.vl"),
        "// helper\npub fn add(a, b) { a + b }\n\npub fn bad() { add(1) }\n",
    )
    .unwrap();
    let root = dir.join("root.vl");
    std::fs::write(&root, "use helper\n\nfn main() { print(bad()) }\n").unwrap();

    let out = vela(&["run", root.to_str().unwrap()]);
    assert!(!out.status.success(), "the arity error should fail the run");
    let err = String::from_utf8_lossy(&out.stderr);
    // reported against helper.vl at the real line (4), never root.vl
    assert!(
        err.contains("helper.vl:4:"),
        "error must point at helper.vl line 4, got:\n{err}"
    );
    assert!(
        !err.contains("root.vl:"),
        "error must not be mis-attributed to root.vl:\n{err}"
    );
    // the caret line shows the imported module's actual source, not garbage
    assert!(
        err.contains("pub fn bad() { add(1) }"),
        "the shown source line must be helper.vl's, got:\n{err}"
    );
    assert!(!err.contains("panicked"), "must not panic:\n{err}");

    let _ = std::fs::remove_dir_all(&dir);
}
