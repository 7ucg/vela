//! `vela help` lists every subcommand. Guards against adding a command to the
//! dispatch but forgetting it in USAGE (and in the CLI reference doc).

use std::process::Command;

fn vela(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .output()
        .expect("failed to run vela")
}

#[test]
fn help_lists_every_subcommand() {
    let out = vela(&["help"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for cmd in [
        "run", "repl", "build", "check", "watch", "fmt", "lint", "tree", "new", "lsp", "version",
        "help",
    ] {
        assert!(
            text.contains(cmd),
            "`{cmd}` missing from `vela help`:\n{text}"
        );
    }
    // no command at all also prints usage (defaults to help)
    assert!(String::from_utf8_lossy(&vela(&[]).stdout).contains("USAGE:"));
}
