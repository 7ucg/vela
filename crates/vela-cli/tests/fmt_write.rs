//! `vela fmt -w` rewrites a file in place, canonically and idempotently.

use std::process::Command;

fn vela(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .output()
        .expect("failed to run vela")
}

#[test]
fn fmt_write_is_canonical_and_idempotent() {
    let path = std::env::temp_dir().join(format!("vela-fmt-{}.vl", std::process::id()));
    let messy = "fn main(){let  x=1+2*3\nprint(  x )}\n";
    std::fs::write(&path, messy).unwrap();
    let p = path.to_str().unwrap();

    assert!(vela(&["fmt", "-w", p]).status.success());
    let once = std::fs::read_to_string(&path).unwrap();
    assert_ne!(
        once, messy,
        "formatting should have changed the messy input"
    );

    // Running again must leave the file byte-for-byte identical (idempotent),
    // and print nothing (no "formatted ..." line) since there's no change.
    let second = vela(&["fmt", "-w", p]);
    assert!(second.status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), once);
    assert!(
        String::from_utf8_lossy(&second.stdout).is_empty(),
        "a no-op fmt -w should print nothing"
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
fn fmt_write_recurses_directories() {
    let dir = std::env::temp_dir().join(format!("vela-fmtdir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.vl"), "fn main(){print( 1 )}\n").unwrap();
    std::fs::write(dir.join("sub/b.vl"), "fn f(){let  y=2+2\ny}\n").unwrap();
    // a non-.vl file must be left untouched
    std::fs::write(dir.join("notes.txt"), "fn main(){}\n").unwrap();

    assert!(vela(&["fmt", "-w", dir.to_str().unwrap()]).status.success());

    // both .vl files are now canonical → --check passes
    assert!(vela(&["fmt", "--check", dir.to_str().unwrap()])
        .status
        .success());
    // the .txt was ignored, bytes unchanged
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "fn main(){}\n"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_check_fails_on_unformatted_and_passes_when_clean() {
    let path = std::env::temp_dir().join(format!("vela-check-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();

    // Messy but valid → --check must fail (exit non-zero) and not modify the file.
    let messy = "fn main(){print( 1 )}\n";
    std::fs::write(&path, messy).unwrap();
    assert!(!vela(&["fmt", "--check", p]).status.success());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        messy,
        "--check must not write"
    );

    // Canonicalize it, then --check must pass.
    assert!(vela(&["fmt", "-w", p]).status.success());
    assert!(vela(&["fmt", "--check", p]).status.success());

    let _ = std::fs::remove_file(&path);
}
