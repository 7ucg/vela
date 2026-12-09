//! `vela lint` reports unused `let` bindings; `--deny` turns them into a
//! non-zero exit (CI gate). A clean file passes.

use std::process::Command;

fn vela(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(args)
        .output()
        .expect("failed to run vela")
}

#[test]
fn lint_reports_unused_let_and_deny_fails() {
    let path = std::env::temp_dir().join(format!("vela-lint-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn main() {\n  let keep = 1\n  let dead = 2\n  print(keep)\n}\n",
    )
    .unwrap();

    // default: warns but still succeeds
    let warn = vela(&["lint", p]);
    assert!(warn.status.success());
    assert!(String::from_utf8_lossy(&warn.stderr).contains("`dead`"));

    // --deny: a lint makes it fail
    assert!(!vela(&["lint", "--deny", p]).status.success());

    // a clean file: no lints, success even with --deny
    std::fs::write(&path, "fn main() {\n  let keep = 1\n  print(keep)\n}\n").unwrap();
    assert!(vela(&["lint", "--deny", p]).status.success());

    let _ = std::fs::remove_file(&path);
}

/// Lints report an accurate `path:line:col: warning:` location. A self-binding
/// `let x = x` sits on line 3, column 3 (two-space indent).
#[test]
fn lint_reports_line_and_column() {
    let path = std::env::temp_dir().join(format!("vela-lint-col-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();

    let out = vela(&["lint", p]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("{p}:3:3: warning[self-binding]: self-binding")),
        "expected a line:col warning tagged with the rule name, got:\n{err}"
    );

    let _ = std::fs::remove_file(&path);
}

/// `--allow <rule>` suppresses that rule: the self-binding warning disappears
/// and the file passes even under `--deny`.
#[test]
fn lint_allow_suppresses_a_rule() {
    let path = std::env::temp_dir().join(format!("vela-lint-allow-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();

    // baseline: the self-binding is reported
    assert!(String::from_utf8_lossy(&vela(&["lint", p]).stderr).contains("self-binding"));

    // --allow self-binding: no warning, and success even with --deny
    let allowed = vela(&["lint", "--allow", "self-binding", p]);
    assert!(allowed.status.success());
    assert!(!String::from_utf8_lossy(&allowed.stderr).contains("self-binding"));
    assert!(vela(&["lint", "--deny", "--allow", "self-binding", p])
        .status
        .success());

    let _ = std::fs::remove_file(&path);
}

/// `--deny-rule <rule>` makes only the named rule an error; an unrelated rule
/// name still warns but passes.
#[test]
fn lint_deny_rule_targets_one_rule() {
    let path = std::env::temp_dir().join(format!("vela-lint-denyrule-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();

    // deny exactly the self-binding rule -> failure
    assert!(!vela(&["lint", "--deny-rule", "self-binding", p])
        .status
        .success());
    // deny a different rule -> the self-binding still warns, but it passes
    let other = vela(&["lint", "--deny-rule", "unused-let", p]);
    assert!(other.status.success());
    assert!(String::from_utf8_lossy(&other.stderr).contains("self-binding"));

    let _ = std::fs::remove_file(&path);
}

/// `--list-rules` prints the known rule slugs and needs no file.
#[test]
fn lint_list_rules() {
    let out = vela(&["lint", "--list-rules"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    for rule in [
        "unused-let",
        "self-binding",
        "empty-block",
        "constant-condition",
    ] {
        assert!(stdout.contains(rule), "missing `{rule}` in:\n{stdout}");
    }
}

/// `--explain <rule>` prints a one-line description; an unknown rule fails.
#[test]
fn lint_explain_describes_a_rule() {
    let out = vela(&["lint", "--explain", "shadowed-let"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with("shadowed-let:") && stdout.contains("enclosing scope"),
        "got: {stdout}"
    );
    // unknown rule → failure
    assert!(!vela(&["lint", "--explain", "no-such-rule"])
        .status
        .success());
    // missing argument → failure
    assert!(!vela(&["lint", "--explain"]).status.success());
}

/// `--json` emits machine-readable LSP-style diagnostics to stdout (for an
/// editor/LSP): 0-based line/character ranges, a severity, and the rule slug.
#[test]
fn lint_json_emits_lsp_diagnostics() {
    let path = std::env::temp_dir().join(format!("vela-lint-json-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();

    let out = vela(&["lint", "--json", p]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    // a JSON array with a self-binding warning; line 2 (0-based) is `let x = x`
    assert!(
        stdout.trim_start().starts_with('['),
        "json array, got: {stdout}"
    );
    assert!(stdout.contains("\"severity\":\"warning\""), "got: {stdout}");
    assert!(
        stdout.contains("\"rule\":\"self-binding\""),
        "got: {stdout}"
    );
    assert!(
        stdout.contains("\"start\":{\"line\":2,\"character\":2}"),
        "0-based range, got: {stdout}"
    );

    // a parse error comes out as a severity:error diagnostic with rule:null
    std::fs::write(&path, "fn main() {\n  let y = 1 +\n}\n").unwrap();
    let err_out = vela(&["lint", "--json", p]);
    let s = String::from_utf8_lossy(&err_out.stdout);
    assert!(
        s.contains("\"severity\":\"error\"") && s.contains("\"rule\":null"),
        "got: {s}"
    );

    let _ = std::fs::remove_file(&path);
}

/// `shadowed-let` reports a `let` in an inner scope that hides an outer one.
#[test]
fn lint_reports_shadowed_let() {
    let path = std::env::temp_dir().join(format!("vela-lint-shadow-{}.vl", std::process::id()));
    let p = path.to_str().unwrap();
    std::fs::write(
        &path,
        "fn f(cond) {\n  let x = 1\n  if cond {\n    let x = 2\n    x\n  } else {\n    x\n  }\n}\n",
    )
    .unwrap();

    let out = vela(&["lint", p]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("warning[shadowed-let]:") && err.contains("shadows an outer `x`"),
        "expected a shadowed-let warning, got:\n{err}"
    );
    // it's a real, denyable rule
    assert!(!vela(&["lint", "--deny-rule", "shadowed-let", p])
        .status
        .success());

    let _ = std::fs::remove_file(&path);
}

/// A `.velalint` next to the file suppresses a rule (`allow <rule>`). Isolated
/// in its own temp dir so the config doesn't leak into other tests' targets.
#[test]
fn lint_reads_velalint_config() {
    let dir = std::env::temp_dir().join(format!("vela-velalint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let vl = dir.join("m.vl");
    std::fs::write(
        &vl,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();
    let v = vl.to_str().unwrap();

    // without config: the self-binding is reported
    assert!(String::from_utf8_lossy(&vela(&["lint", v]).stderr).contains("self-binding"));

    // `.velalint` allowing it: suppressed, and passes even under --deny
    std::fs::write(
        dir.join(".velalint"),
        "# project lint config\nallow self-binding\n",
    )
    .unwrap();
    let out = vela(&["lint", v]);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("self-binding"));
    assert!(vela(&["lint", "--deny", v]).status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Per-rule severity: `.velalint` can set a rule to `error` (fails + prints
/// `error[rule]`), `--warn <rule>` downgrades it back to a warning, and an
/// `--allow <rule>` flag turns it off entirely.
#[test]
fn lint_per_rule_severity() {
    let dir = std::env::temp_dir().join(format!("vela-lint-sev-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let vl = dir.join("m.vl");
    std::fs::write(
        &vl,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();
    let v = vl.to_str().unwrap();

    // `error self-binding` in config → an error, non-zero exit, `error[...]` label
    std::fs::write(dir.join(".velalint"), "error self-binding\n").unwrap();
    let out = vela(&["lint", v]);
    assert!(!out.status.success(), "error severity should fail");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("error[self-binding]:"),
        "expected an error label, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // `--warn` downgrades the configured error back to a warning (exit 0)
    let warned = vela(&["lint", "--warn", "self-binding", v]);
    assert!(
        warned.status.success(),
        "--warn should downgrade to a warning"
    );
    assert!(String::from_utf8_lossy(&warned.stderr).contains("warning[self-binding]:"));

    // `--allow` turns it off even when config set it to error
    assert!(vela(&["lint", "--allow", "self-binding", v])
        .status
        .success());

    let _ = std::fs::remove_dir_all(&dir);
}

/// The config is walked up from the file: a repo-root `.velalint` applies in a
/// subdirectory, and a nearer `.velalint` overrides it.
#[test]
fn lint_config_walks_up_and_nearer_wins() {
    let root = std::env::temp_dir().join(format!("vela-lint-walk-{}", std::process::id()));
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let vl = sub.join("m.vl");
    std::fs::write(
        &vl,
        "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n",
    )
    .unwrap();
    let v = vl.to_str().unwrap();

    // root config makes self-binding an error — it reaches the file in sub/
    std::fs::write(root.join(".velalint"), "error self-binding\n").unwrap();
    assert!(
        !vela(&["lint", v]).status.success(),
        "a root .velalint should apply in a subdirectory"
    );

    // a nearer config in sub/ downgrades it to a warning (nearer wins → exit 0)
    std::fs::write(sub.join(".velalint"), "warn self-binding\n").unwrap();
    assert!(
        vela(&["lint", v]).status.success(),
        "a nearer .velalint should override the farther one"
    );

    let _ = std::fs::remove_dir_all(&root);
}
