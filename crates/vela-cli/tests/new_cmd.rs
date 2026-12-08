//! `vela new <name>` scaffolds a runnable project: a `vela.toml` manifest and
//! `src/main.vl`. The generated program actually runs. Refuses an existing dir.

use std::process::Command;

fn vela(args: &[&str], cwd: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to run vela")
}

#[test]
fn new_scaffolds_a_runnable_project() {
    let work = std::env::temp_dir().join(format!("vela-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();

    // scaffold `demo` inside the work dir
    let out = vela(&["new", "demo"], &work);
    assert!(out.status.success(), "vela new failed: {out:?}");

    let proj = work.join("demo");
    let manifest = std::fs::read_to_string(proj.join("vela.toml")).unwrap();
    assert!(manifest.contains("name = \"demo\""), "got: {manifest}");
    assert!(manifest.contains("[dependencies]"), "got: {manifest}");
    assert!(proj.join("src/main.vl").exists());

    // the generated program runs and prints the greeting
    let run = vela(&["run", "src/main.vl"], &proj);
    assert!(
        run.status.success(),
        "generated project didn't run: {run:?}"
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(stdout.contains("hello from demo"), "got: {stdout}");

    // a second `new demo` refuses the existing directory
    assert!(!vela(&["new", "demo"], &work).status.success());

    let _ = std::fs::remove_dir_all(&work);
}
