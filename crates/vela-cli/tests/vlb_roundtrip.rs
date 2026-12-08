//! `vela build file.vl` writes a `.vlb` bytecode artifact; `vela run file.vlb`
//! runs it directly (no recompile) and prints exactly what `vela run file.vl`
//! does. This is the default (no `--target`) build path.

use std::path::PathBuf;
use std::process::Command;

fn vela(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .output()
        .expect("failed to run vela")
}

#[test]
fn build_then_run_vlb_matches_run_source() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/fizzbuzz.vl")
        .canonicalize()
        .unwrap();
    let src = src.to_str().unwrap();
    let vlb = std::env::temp_dir().join(format!("vela-rt-{}.vlb", std::process::id()));
    let vlb = vlb.to_str().unwrap();

    // reference: run the source directly
    let from_source = vela(&["run", src]);
    assert!(from_source.status.success());

    // build the .vlb (default target), then run the artifact
    let built = vela(&["build", src, "-o", vlb]);
    assert!(
        built.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let from_vlb = vela(&["run", vlb]);
    assert!(
        from_vlb.status.success(),
        "running the .vlb failed: {}",
        String::from_utf8_lossy(&from_vlb.stderr)
    );

    assert_eq!(
        from_vlb.stdout, from_source.stdout,
        "`.vlb` output must match running the source"
    );

    let _ = std::fs::remove_file(vlb);
}

#[test]
fn run_rejects_a_corrupt_vlb() {
    let bad = std::env::temp_dir().join(format!("vela-bad-{}.vlb", std::process::id()));
    std::fs::write(&bad, b"not a real vlb file").unwrap();
    let out = vela(&["run", bad.to_str().unwrap()]);
    assert!(!out.status.success(), "a bad .vlb must not run");
    let _ = std::fs::remove_file(&bad);
}
