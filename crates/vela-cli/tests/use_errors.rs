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
