//! Golden tests: run each `examples/*.vl` through the real `vela` binary and
//! check its stdout. These are the end-to-end proof that the M1 pipeline
//! (parse → compile → VM) runs actual programs.

use std::path::PathBuf;
use std::process::Command;

fn examples_dir() -> PathBuf {
    // crates/vela-cli/tests -> repo root -> examples
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .canonicalize()
        .unwrap()
}

fn run(example: &str) -> String {
    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join(example);
    let out = Command::new(bin)
        .arg("run")
        .arg(&file)
        .output()
        .expect("failed to run vela");
    assert!(
        out.status.success(),
        "`{example}` exited with failure:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Drift guard: EVERY `examples/*.vl` must at least parse. The golden tests
/// below run named examples, but a new or edited example — or a pure module
/// file like `greet.vl` that no golden test runs standalone — could carry
/// invalid syntax unnoticed (this is exactly how a doc/example could drift
/// from the real grammar). Parsing needs no `main`, so it covers modules too.
#[test]
fn every_example_parses() {
    let dir = examples_dir();
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("read examples dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("vl") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if let Err(e) = vela_parser::parse(&src) {
            panic!("example `{name}` must parse, got: {e:?}");
        }
        checked += 1;
    }
    assert!(
        checked >= 40,
        "expected to scan all examples, only saw {checked}"
    );
}

#[test]
fn fizzbuzz() {
    assert_eq!(
        run("fizzbuzz.vl"),
        "1\n2\nFizz\n4\nBuzz\nFizz\n7\n8\nFizz\nBuzz\n11\nFizz\n13\n14\nFizzBuzz\n"
    );
}

#[test]
fn shapes() {
    assert_eq!(run("shapes.vl"), "point 3 4\narea 300\narea 20\narea 0\n");
}

#[test]
fn closures() {
    assert_eq!(
        run("closures.vl"),
        "scaled [10, 20, 30, 40, 50, 60]\nevens [2, 4, 6]\nsum 21\n"
    );
}

#[test]
fn result_and_option() {
    assert_eq!(
        run("result.vl"),
        "ratio ok Ok(10)\nratio err Err(division by zero)\nhead xs 7\nhead empty 0\n"
    );
}

#[test]
fn stdlib() {
    assert_eq!(
        run("stdlib.vl"),
        "VELA vela\nparts [a, b, c] 3\njoined a-b-c\ncontains true\n\
         parse ok 42\nparse bad -1\nabs 7\nmin max 3 9\nsqrt 4\n"
    );
}

#[test]
fn maps() {
    assert_eq!(
        run("maps.vl"),
        "size 3\ntwo 22\nmissing -1\nhas three true\n\
         keys [one, two, three]\nvalues [1, 22, 3]\n"
    );
}

#[test]
fn indexing() {
    assert_eq!(
        run("indexing.vl"),
        "first 10\nlast 30\nafter set [10, 99, 30]\na 11\nb 2\nsize 2\n"
    );
}

#[test]
fn map_literals() {
    assert_eq!(
        run("map_literals.vl"),
        "ada 95\nsize 3\ndup x 2\nblock 21\ncomputed 89\n"
    );
}

/// The REPL evaluates one expression per line and prints non-Unit results to
/// stdout (prompts go to stderr).
#[test]
fn repl_evaluates_lines() {
    use std::io::Write;
    use std::process::Stdio;

    let bin = env!("CARGO_BIN_EXE_vela");
    let mut child = Command::new(bin)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn repl");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"1 + 2\nupper(\"hi\")\nlen([7, 8, 9])\n:q\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "3\nHI\n3\n");
}

/// Functional list ops map/filter/fold with closures.
#[test]
fn higher_order() {
    assert_eq!(
        run("higher_order.vl"),
        "doubled [2, 4, 6, 8, 10]\nevens [2, 4]\ntotal 15\nsumsq odds 35\n"
    );
}

/// The ADR 0004 north-star: the Velora todo app runs headless end-to-end.
#[test]
fn velora_todo() {
    assert_eq!(
        run("velora_todo.vl"),
        "TODOS:\n\n---\n\
         TODOS:\n[ ] write vela\n---\n\
         TODOS:\n[ ] write vela\n[ ] build velora\n---\n\
         TODOS:\n[x] write vela\n[ ] build velora\n---\n"
    );
}

/// Vela builds a scene, the engine lays it out, draw commands come back.
#[test]
fn velora_layout() {
    assert_eq!(
        run("velora_layout.vl"),
        "fill 0 0 72 24\ntext 1 1 Counter\ntext 1 13 7\n"
    );
}

/// Headless Velora: a widget tree re-rendered reactively on state change.
#[test]
fn velora_counter() {
    assert_eq!(
        run("velora_counter.vl"),
        "== Counter ==\nvalue: | 0\n---\n\
         == Counter ==\nvalue: | 1\n---\n\
         == Counter ==\nvalue: | 2\n---\n"
    );
}

/// A runtime error carries a call-stack trace (innermost frame first).
#[test]
fn error_trace() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join("error_trace.vl");
    let out = Command::new(bin)
        .arg("run")
        .arg(&file)
        .output()
        .expect("failed to run vela");
    assert!(!out.status.success(), "error_trace.vl should fail");
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        err,
        "vela: runtime error: integer division by zero\n  in inner\n  in outer\n  in main\n"
    );
}

/// Velora reactive core: signal/computed/effect, one fire per change (no glitch).
#[test]
fn reactive() {
    assert_eq!(
        run("reactive.vl"),
        "count 0 -> doubled 0\ncount 5 -> doubled 10\ncount 10 -> doubled 20\nfinal 20\n"
    );
}

/// End-to-end: JSON in, concurrent scoring, JSON report out.
#[test]
fn showcase() {
    assert_eq!(
        run("showcase.vl"),
        "scores [30, 50, 50]\ntotal 130\n\
         report {\"items\":[\"ada\",\"grace\",\"linus\"],\"total\":130}\n"
    );
}

/// Cooperative tasks: spawn/join, capturing closures, re-join of a done task.
#[test]
fn async_tasks() {
    assert_eq!(
        run("async_tasks.vl"),
        "a 36\nb 49\nsum 85\ncaptured 300\nd twice 30\n"
    );
}

/// Non-blocking sleep: overlapping sleeps wake in deadline order (b/c/a), not
/// spawn order (a/b/c) — proves `sleep_ms` yields to the scheduler.
#[test]
fn async_sleep() {
    assert_eq!(
        run("async_sleep.vl"),
        "b woke after 10\nc woke after 20\na woke after 30\nall done\n"
    );
}

/// Deep recursion runs on the VM's explicit frame stack (no Rust-stack limit).
#[test]
fn deep_recursion() {
    assert_eq!(run("deep_recursion.vl"), "depth 100000\n");
}

#[test]
fn lists() {
    assert_eq!(
        run("lists.vl"),
        "reverse [2, 1, 3]\nsort [1, 2, 3]\nsum 6\nslice [20, 30]\n\
         first 3\nlast 2\nempty first -1\nsort strs [apple, fig, pear]\n"
    );
}

#[test]
fn strings_math() {
    assert_eq!(
        run("strings_math.vl"),
        "trim hi\nreplace a+b+c\nstarts true\nends true\nrepeat ababab\n\
         floor 3\nceil 4\nround 3\npow i 1024\npow f 1.4142135623730951\n\
         to_int 9\nto_float 2\n"
    );
}

#[test]
fn time() {
    assert_eq!(run("time.vl"), "positive true\nmonotonic true\n");
}

/// http_get against a local one-shot server (no network dependency).
#[test]
fn http_roundtrip() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf); // consume the request line/headers
            let body = "hello vela";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });

    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join("http.vl");
    let out = Command::new(bin)
        .arg("run")
        .arg(&file)
        .env("VELA_HTTP_URL", format!("http://127.0.0.1:{port}/"))
        .output()
        .expect("failed to run vela");
    server.join().unwrap();
    assert!(
        out.status.success(),
        "http.vl failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "body hello vela\n");
}

#[test]
fn json() {
    assert_eq!(
        run("json.vl"),
        "json {\"name\":\"vela\",\"tags\":[1,2,3],\"version\":1}\n\
         name vela\nv+1 2\ntag1 2\nbad <parse error>\n"
    );
}

/// fs + env: write a temp file via an env-provided path, read it back, and
/// confirm a missing file yields the `Err` fallback.
#[test]
fn fs_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join("fs.vl");
    let tmp = std::env::temp_dir().join("vela_fs_roundtrip_demo.txt");
    let _ = std::fs::remove_file(&tmp);

    let out = Command::new(bin)
        .arg("run")
        .arg(&file)
        .env("VELA_FS_DEMO", &tmp)
        .output()
        .expect("failed to run vela");
    assert!(
        out.status.success(),
        "fs.vl failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "exists true\ncontent hello vela\nmissing <err>\n"
    );
    assert_eq!(std::fs::read_to_string(&tmp).unwrap(), "hello vela");
    let _ = std::fs::remove_file(&tmp);
}

/// command-line arguments: `args()` returns everything after the file, and an
/// empty list when none are passed.
#[test]
fn args_passthrough() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join("args.vl");

    let with = Command::new(bin)
        .arg("run")
        .arg(&file)
        .args(["alpha", "beta", "gamma"])
        .output()
        .expect("failed to run vela");
    assert!(with.status.success());
    assert_eq!(
        String::from_utf8(with.stdout).unwrap(),
        "count 3\nall [alpha, beta, gamma]\nfirst alpha\n"
    );

    let without = Command::new(bin).arg("run").arg(&file).output().unwrap();
    assert!(without.status.success());
    assert_eq!(
        String::from_utf8(without.stdout).unwrap(),
        "count 0\nall []\nfirst <none>\n"
    );

    // A single argument that itself contains a newline must stay ONE argument
    // (the VELA_ARGV bridge escapes it), not split into two.
    let newline_arg = Command::new(bin)
        .arg("run")
        .arg(&file)
        .arg("line1\nline2")
        .output()
        .unwrap();
    assert!(newline_arg.status.success());
    let out = String::from_utf8(newline_arg.stdout).unwrap();
    assert!(
        out.starts_with("count 1\n"),
        "a newline-containing arg must not split; got:\n{out}"
    );
    assert!(
        out.contains("first line1\nline2"),
        "the embedded newline must survive intact; got:\n{out}"
    );
}

/// storage capability: a keyed store persisted as JSON via write_file, re-read
/// by a fresh `load` in the same run (env-provided path, no network/global dep).
#[test]
fn storage_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let file = examples_dir().join("storage.vl");
    let tmp = std::env::temp_dir().join("vela_storage_roundtrip.json");
    let _ = std::fs::remove_file(&tmp);

    let out = Command::new(bin)
        .arg("run")
        .arg(&file)
        .env("VELA_STORAGE_DEMO", &tmp)
        .output()
        .expect("failed to run vela");
    assert!(
        out.status.success(),
        "storage.vl failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "saved [user, count]\nuser ada\ncount 3\nmissing <none>\n"
    );
    // the store really was persisted as JSON (json_stringify sorts keys, so
    // the on-disk order is alphabetical even though the Map kept insertion
    // order for `keys` above).
    assert_eq!(
        std::fs::read_to_string(&tmp).unwrap(),
        "{\"count\":3,\"user\":\"ada\"}"
    );
    let _ = std::fs::remove_file(&tmp);
}

/// `vela fmt` is idempotent and preserves behavior: format fizzbuzz, run the
/// formatted source, and the output is identical to the original's.
#[test]
fn fmt_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let src = examples_dir().join("fizzbuzz.vl");

    let f1 = Command::new(bin).arg("fmt").arg(&src).output().unwrap();
    assert!(f1.status.success());
    let formatted = String::from_utf8(f1.stdout).unwrap();

    // idempotent: formatting the formatted source changes nothing
    let tmp = std::env::temp_dir().join("vela_fmt_roundtrip.vl");
    std::fs::write(&tmp, &formatted).unwrap();
    let f2 = Command::new(bin).arg("fmt").arg(&tmp).output().unwrap();
    assert!(f2.status.success());
    assert_eq!(String::from_utf8(f2.stdout).unwrap(), formatted);

    // behavior-preserving: the formatted file runs to the same output
    let r = Command::new(bin).arg("run").arg(&tmp).output().unwrap();
    assert!(r.status.success());
    assert_eq!(
        String::from_utf8(r.stdout).unwrap(),
        "1\n2\nFizz\n4\nBuzz\nFizz\n7\n8\nFizz\nBuzz\n11\nFizz\n13\n14\nFizzBuzz\n"
    );
    let _ = std::fs::remove_file(&tmp);
}

/// Pointer routing: `hit_test` maps clicks to the node under them.
#[test]
fn pointer() {
    assert_eq!(run("pointer.vl"), "0\n1\nmiss\nroot\n");
}

/// Multi-file: `use greet` + `use mathlib.trig` merge into one program.
#[test]
fn modules() {
    assert_eq!(run("modules.vl"), "hello vela\n81\n");
}

/// Selective import `use a.{x}`: only the named def is in scope.
#[test]
fn modules_select() {
    assert_eq!(run("modules_select.vl"), "42\n");
}

/// Qualified module access `greet.greet(…)` / `trig.square(…)` desugars to the
/// flat-merged bare definitions, and bare calls still resolve to the same ones.
#[test]
fn modules_qualified_access() {
    assert_eq!(
        run("modules_qualified.vl"),
        "hello vela\n81\nhello bare\n16\n"
    );
}

/// `text_width` measures text in the renderer's monospace metric: one line,
/// the widest of a multi-line string, and a label sized to text + padding.
/// Exactly-representable results (to_int'd) so no f32→f64 float drift shows.
/// `text_wrap` then greedily wraps a longer label into two lines at a 60px box.
#[test]
fn text_measure() {
    assert_eq!(
        run("text_measure.vl"),
        "48\n30\n83\n2\nthe quick|brown fox\n"
    );
}

/// Collision isolation: two imported modules both define `greet`. Each is
/// isolated to its namespace, so `en.greet` and `de.greet` coexist and resolve
/// to their own module's definition (previously a duplicate-definition error).
#[test]
fn modules_collision_isolated_by_namespace() {
    assert_eq!(run("modules_collision.vl"), "hello vela\nhallo vela\n");
}

/// A sibling def not listed in `use a.{x}` stays unbound — referencing it is a
/// clean compile error, not a panic. Built in a throwaway dir so it neither
/// touches `examples/` nor trips the `every_example_parses` guard.
#[test]
fn modules_select_hides_unlisted() {
    let dir = std::env::temp_dir().join(format!("vela_sel_neg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.vl"),
        "pub fn shown() { 1 }\npub fn hidden() { 2 }\n",
    )
    .unwrap();
    let main = dir.join("main.vl");
    std::fs::write(
        &main,
        "use a.{shown}\n\nfn main() {\n    print(to_str(hidden()))\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(!out.status.success(), "unlisted name must not resolve");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("undefined name `hidden`"),
        "expected clean undefined-name error, got: {stderr}"
    );
}

/// Collision isolation respects internal sibling calls and local shadowing.
/// Two modules both define `label` and `make`; `make` calls its own `label`
/// internally (must stay within its module), and one `make` has a local `label`
/// that must shadow the function. Built in a throwaway dir.
#[test]
fn modules_collision_internal_refs_and_shadowing() {
    let dir = std::env::temp_dir().join(format!("vela_collide_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // a: make() calls sibling label() → should print "A-x"
    std::fs::write(
        dir.join("a.vl"),
        "pub fn label() { \"A\" }\npub fn make() { join([label(), \"x\"], \"-\") }\n",
    )
    .unwrap();
    // b: make() has a LOCAL `label` shadowing the fn (used as a value), plus
    // other() which calls the unshadowed fn → "local" and "B".
    std::fs::write(
        dir.join("b.vl"),
        "pub fn label() { \"B\" }\npub fn make() { let label = \"local\"  label }\npub fn other() { label() }\n",
    )
    .unwrap();
    let main = dir.join("main.vl");
    std::fs::write(
        &main,
        "use a\nuse b\n\nfn main() {\n  print(a.make())\n  print(b.make())\n  print(b.other())\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_vela"))
        .args(["run", main.to_str().unwrap()])
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        out.status.success(),
        "collision program should run: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        // a.make → sibling label() = "A" → "A-x";
        // b.make → local `label` shadows the fn → "local";
        // b.other → unshadowed label() → "B"
        "A-x\nlocal\nB\n"
    );
}

/// `vela build` → `.vlb`, then `vela run` on the artifact gives identical output.
#[test]
fn build_then_run_artifact() {
    let bin = env!("CARGO_BIN_EXE_vela");
    let src = examples_dir().join("fizzbuzz.vl");
    let out = std::env::temp_dir().join("vela_test_fizzbuzz.vlb");

    let b = Command::new(bin)
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("build failed to spawn");
    assert!(
        b.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&b.stderr)
    );

    let r = Command::new(bin)
        .arg("run")
        .arg(&out)
        .output()
        .expect("run failed to spawn");
    assert!(
        r.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert_eq!(
        String::from_utf8(r.stdout).unwrap(),
        "1\n2\nFizz\n4\nBuzz\nFizz\n7\n8\nFizz\nBuzz\n11\nFizz\n13\n14\nFizzBuzz\n"
    );
    let _ = std::fs::remove_file(&out);
}

#[test]
fn sdk_theme_tokens() {
    assert_eq!(
        run("theme.vl"),
        "bg #0b0b0f\naccent #9aa0ff\nspace-3 12\nradius-md 8\nh1 28\n"
    );
}

#[test]
fn sdk_components_build_scene() {
    assert_eq!(
        run("components.vl"),
        "cmds 4\nfirst rounded_fill\nthird rounded_fill\n"
    );
}

#[test]
fn sdk_router_navigates() {
    // routes resolve to views; a guarded route redirects; an unknown name 404s;
    // a parametrized "user/:id" route extracts its id (and 404s when it doesn't
    // match); then a history stack navigates forward and `back` returns to the
    // previous route.
    assert_eq!(
        run("router.vl"),
        "Home view\nAbout view\nredirect: login\n404: missing\nUser 42\n404: ghost/7\n\
         at settings\nback to about\nview: About view\n\
         Home view\nProfile view\nTheme view\n404: no missing\n"
    );
}

#[test]
fn sdk_row_lays_children_horizontally() {
    // `row` is the horizontal counterpart to `stack`: children advance in x at
    // the same y (a vertical `stack` would share x and advance y instead).
    assert_eq!(run("row.vl"), "cmds 4\na-x 0\nb-x 104\nsame-y true\n");
}

#[test]
fn sdk_tabs_highlight_active() {
    assert_eq!(
        run("tabs.vl"),
        "cmds 6\nfirst rounded_fill\nactive 154 160 255\n"
    );
}

#[test]
fn sdk_list_renders_items_in_card() {
    assert_eq!(run("list.vl"), "cmds 4\ncard rounded_fill\nitems 3\n");
}

#[test]
fn sdk_theme_propagates_into_tree() {
    assert_eq!(
        run("themed.vl"),
        "cmds 4\nsurface 28 30 42\naccent 154 160 255\n"
    );
}

#[test]
fn sdk_form_rows_label_and_input() {
    assert_eq!(run("form.vl"), "cmds 6\nc0 text\nc1 border\n");
}

#[test]
fn sdk_slider_thumb_positioned_by_percent() {
    assert_eq!(
        run("slider.vl"),
        "cmds 2\ntrack rounded_fill 100\nthumb rounded_fill 22\n"
    );
}

#[test]
fn sdk_switch_toggles_color_and_thumb() {
    assert_eq!(run("switch.vl"), "off 58 0\non 154 20\n");
}

#[test]
fn sdk_dialog_centers_over_backdrop() {
    assert_eq!(
        run("dialog.vl"),
        "cmds 3\nbackdrop fill 128\ndialog rounded_fill 50 30\n"
    );
}

#[test]
fn sdk_progress_fill_scales_with_percent() {
    assert_eq!(run("progress.vl"), "cmds 2\ntrack 100\nfill 60\n");
}

#[test]
fn sdk_badge_is_rounded_chip_with_label() {
    assert_eq!(run("badge.vl"), "cmds 2\nchip rounded_fill\nlabel text\n");
}

#[test]
fn devtools_scene_tree_dumps_indented_nodes() {
    assert_eq!(
        run("tree.vl"),
        "col 160×80\n  text 140×18 \"Title\"\n  row 140×40\n    text 120×14 \"Body\"\n\n"
    );
}

#[test]
fn sdk_tooltip_floats_a_bubble_above_the_anchor() {
    assert_eq!(
        run("tooltip.vl"),
        "cmds 3\nbubble rounded_fill\ntip text\nanchor text\ntip_y -18\n"
    );
}

#[test]
fn sdk_avatar_is_a_circle_with_initials() {
    assert_eq!(
        run("avatar.vl"),
        "cmds 2\ncircle rounded_fill\ninitials text\n"
    );
}

#[test]
fn sdk_divider_is_a_thin_rule() {
    assert_eq!(run("divider.vl"), "cmds 1\nrule fill 120 1\n");
}

#[test]
fn sdk_card_header_divider_body() {
    assert_eq!(
        run("card.vl"),
        "cmds 4\nc0 rounded_fill\nc1 text\nc2 fill\nc3 text\n"
    );
}

#[test]
fn sdk_pointer_events_enter_leave() {
    assert_eq!(
        run("pointer_events.vl"),
        "--- enter A ---\nenter []\nenter [0]\n\
         --- A to B ---\nleave [0]\nenter [1]\n\
         --- leave ---\nleave [1]\nleave []\n"
    );
}

#[test]
fn sdk_remember_recall_thread_implicit_context() {
    assert_eq!(
        run("theme_context.vl"),
        "default accent #5a7cff\nafter light #3a5cff\nafter dark #5a7cff\n\
         inline kept\nrecalled kept\n"
    );
}

#[test]
fn sdk_theme_context_restyles_without_threading() {
    assert_eq!(
        run("themed_context.vl"),
        "dark surface 28 30 42\ndark accent 154 160 255\n\
         light surface 232 235 246\nlight accent 58 92 255\n"
    );
}
