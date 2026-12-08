//! `vela tree <file>` runs a program whose `main` returns a scene Map and
//! prints its indented node tree; a program that returns no scene fails.

use std::path::PathBuf;
use std::process::Command;

fn vela_tree(example: &str) -> std::process::Output {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(example);
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .arg("tree")
        .arg(file)
        .output()
        .expect("failed to run vela")
}

#[test]
fn tree_dumps_the_returned_scene() {
    let out = vela_tree("tree_main.vl");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "col 160×60\n  text 140×18 \"Title\"\n  text 140×14 \"Body\"\n"
    );
}

#[test]
fn tree_rejects_a_non_scene_main() {
    // fizzbuzz's `main` returns Unit, not a scene Map
    let out = vela_tree("fizzbuzz.vl");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("must return a scene Map"));
}
