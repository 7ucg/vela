//! `vela build --target bin` produces a standalone executable with the program's
//! bytecode embedded; running it needs no `vela` install and no source, and its
//! output matches `vela run` on the original.

#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn build_target_bin_runs_standalone() {
    let root = repo_root();
    let src = root.join("examples/modules.vl");
    let out = std::env::temp_dir().join(format!("vela-bin-{}", std::process::id()));
    let _ = std::fs::remove_file(&out);

    // native output, the reference
    let native = Command::new(env!("CARGO_BIN_EXE_vela"))
        .arg("run")
        .arg(&src)
        .output()
        .expect("run");
    assert!(native.status.success());

    // build the standalone
    let status = Command::new(env!("CARGO_BIN_EXE_vela"))
        .current_dir(&root)
        .args(["build", "--target", "bin"])
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .status()
        .expect("build");
    assert!(status.success(), "build --target bin failed");

    // run it directly — no `vela`, no source file
    let standalone = Command::new(&out).output().expect("standalone");
    assert!(standalone.status.success(), "standalone exited non-zero");
    assert_eq!(
        standalone.stdout, native.stdout,
        "standalone output must match `vela run`"
    );

    let _ = std::fs::remove_file(&out);
}
