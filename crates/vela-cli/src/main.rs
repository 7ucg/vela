//! The `vela` CLI. Subcommands land as their milestones do (prompt 01..).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vela_ast::{Item, Span, Stmt};

const USAGE: &str = "\
vela — the Vela toolchain

USAGE:
    vela <command> [args]

COMMANDS:
    run <file>       run a .vl source file or a compiled .vlb
    repl             interactive shell
    build <file.vl>  compile to a .vlb bytecode artifact
                     (`--target web [-o dir]` emits a runnable web bundle;
                      `--target bin [-o name]` emits a standalone executable)
    check <file.vl>  parse + compile, don't run
    watch <file.vl>  run, then re-run on every change to the file
    fmt <path...>    format .vl files/dirs (stdout; `-w` rewrites, `--check` gate)
    lint <file.vl>   report style/quality lints (prints `warning[rule]:`)
                     (per-rule severity: `--allow`/`--warn`/`--error <rule>` set
                      off/warn/error; `--deny-rule <rule>` = `--error`; `--deny`
                      makes every rule an error; a `.velalint` walked up from the
                      file sets the same with `allow|warn|deny|error <rule>` lines
                      (nearer wins), flags overriding it; `--list-rules` lists
                      them; `--explain <rule>` describes one; `--json` emits
                      LSP-style diagnostics for editors)
    tree <file.vl>   run a program whose `main` returns a scene Map, print its
                     node tree (devtools; type, pinned w×h, text content)
    new <name>       scaffold a new project: <name>/vela.toml + src/main.vl
    lsp              run a Language Server over stdio (JSON-RPC); publishes
                     lint diagnostics on open/change
    version          print version
    help             show this help
";

/// Footer magic for a `--target bin` standalone: the executable ends with the
/// program's `.vlb`, then `EMBED_MAGIC` (8 bytes), then the vlb length (u64 LE).
const EMBED_MAGIC: &[u8; 8] = b"VELABIN1";

/// Encode the program's arguments for the `VELA_ARGV` env-var bridge that
/// `vela_std`'s `args()` reads. Env values can't carry a NUL, so arguments are
/// newline-joined; a newline *inside* an argument is escaped (`\` → `\\`,
/// newline → `\n`) so it round-trips instead of splitting the argument. The
/// decoder in `vela_std::native_args` must mirror this exactly.
fn encode_argv(args: &[String]) -> String {
    args.iter()
        .map(|a| a.replace('\\', "\\\\").replace('\n', "\\n"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn main() -> ExitCode {
    // A standalone built with `vela build --target bin` is this runner with a
    // `.vlb` appended — detect our own payload and run it instead of the CLI.
    if let Some(program) = embedded_program() {
        // a standalone's own CLI args are the program's args (argv[1..]).
        let argv: Vec<String> = std::env::args().skip(1).collect();
        std::env::set_var("VELA_ARGV", encode_argv(&argv));
        return execute_program(program);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");

    match cmd {
        "version" | "--version" | "-V" => {
            println!("vela {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        "run" => {
            // everything after the file is passed to the program's `args()`.
            std::env::set_var("VELA_ARGV", encode_argv(args.get(2..).unwrap_or(&[])));
            run(args.get(1), true)
        }
        "check" => run(args.get(1), false),
        "watch" => watch(args.get(1)),
        "build" => build(&args),
        "repl" => repl(),
        "fmt" => fmt(&args),
        "lint" => lint(&args),
        "tree" => tree(args.get(1)),
        "new" => new_project(args.get(1)),
        "lsp" => lsp(),
        other => {
            eprintln!("vela: unknown command `{other}`\n");
            print!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: Option<&String>, execute: bool) -> ExitCode {
    let Some(path) = path else {
        eprintln!("vela: expected a file, e.g. `vela run main.vl`");
        return ExitCode::FAILURE;
    };

    // A compiled .vlb artifact runs directly, no recompile.
    if path.ends_with(".vlb") {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("vela: cannot read `{path}`: {e}");
                return ExitCode::FAILURE;
            }
        };
        let program = match vela_bytecode::Program::from_vlb(&bytes) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("vela: {e}");
                return ExitCode::FAILURE;
            }
        };
        return execute_program(program);
    }

    let program = match compile_file(path, &[]) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if !execute {
        println!("ok ({} functions)", program.funcs.len());
        return ExitCode::SUCCESS;
    }
    execute_program(program)
}

/// `watch <file>`: run the program once, then re-run it whenever the file
/// changes on disk. Change detection is an `mtime` poll — no extra dependency
/// and no OS-specific watcher. This is the headless half of the hot-reload
/// loop; a running GPU app's state-preserving swap is still TODO.
fn watch(path: Option<&String>) -> ExitCode {
    let Some(path) = path else {
        eprintln!("vela: expected a file, e.g. `vela watch main.vl`");
        return ExitCode::FAILURE;
    };
    let mut last = mtime(path);
    let _ = run(Some(path), true);
    eprintln!("vela: watching {path} (Ctrl-C to stop)");
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let now = mtime(path);
        if changed(last, now) {
            last = now;
            eprintln!("vela: {path} changed, re-running");
            let _ = run(Some(path), true);
        }
    }
}

/// The file's modification time, or `None` if it can't be read right now.
fn mtime(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Has the watched file changed since `last`? True when we can read a new
/// mtime that differs from the last seen one (a first appearance counts;
/// a file that vanished — `now` is `None` — does not, so we keep waiting).
fn changed(last: Option<std::time::SystemTime>, now: Option<std::time::SystemTime>) -> bool {
    now.is_some() && now != last
}

/// Format `.vl` files. Default: print each canonical to stdout. `-w`/`--write`
/// rewrites each in place (only when it changed). `--check` writes nothing and
/// exits non-zero if any file isn't already formatted (CI gate), naming them.
/// A directory argument is walked recursively for `*.vl` files.
/// shortcut: no `use` expansion — it formats exactly the files given/found.
fn fmt(args: &[String]) -> ExitCode {
    let write = args.iter().any(|a| a == "-w" || a == "--write");
    let check = args.iter().any(|a| a == "--check");
    let roots: Vec<&String> = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .collect();
    if roots.is_empty() {
        eprintln!(
            "vela: expected a file or directory, e.g. `vela fmt src` (`-w` writes, `--check` CI gate)"
        );
        return ExitCode::FAILURE;
    }

    // Expand each argument: a file as-is, a directory walked for *.vl.
    let mut ok = true;
    let mut files = Vec::new();
    for root in &roots {
        let p = Path::new(root);
        if p.is_dir() {
            collect_vl(p, &mut files);
        } else {
            files.push(p.to_path_buf());
        }
    }
    files.sort();

    for path in &files {
        let name = path.display().to_string();
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("vela: cannot read `{name}`: {e}");
                ok = false;
                continue;
            }
        };
        match vela_parser::parse(&src) {
            Ok(ast) => {
                let formatted = vela_ast::format_program(&ast);
                if check {
                    if formatted != src {
                        eprintln!("{name}: not formatted");
                        ok = false;
                    }
                } else if write {
                    if formatted != src {
                        if let Err(e) = std::fs::write(path, &formatted) {
                            eprintln!("vela: cannot write `{name}`: {e}");
                            ok = false;
                            continue;
                        }
                        println!("formatted {name}");
                    }
                } else {
                    print!("{formatted}");
                }
            }
            Err(errs) => {
                for e in &errs {
                    diagnostic(&name, &src, e.span, &e.msg);
                }
                ok = false;
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A per-rule lint severity. `Off` suppresses the rule, `Warn` reports it (exit
/// 0), `Error` reports it and fails the run (exit non-zero). The default for an
/// unconfigured rule is `Warn`.
#[derive(Clone, Copy, PartialEq)]
enum Severity {
    Off,
    Warn,
    Error,
}

/// Parse a `.velalint`/flag keyword into a severity. `allow`/`off` → Off,
/// `warn` → Warn, `deny`/`error` → Error.
fn parse_severity(kind: &str) -> Option<Severity> {
    match kind {
        "allow" | "off" => Some(Severity::Off),
        "warn" => Some(Severity::Warn),
        "deny" | "error" => Some(Severity::Error),
        _ => None,
    }
}

/// Merge every `.velalint` from `target`'s directory up to the filesystem root
/// into `sev`, applied farthest-first so a nearer file (closer to the target)
/// overrides a farther one — a repo-root `.velalint` sets project-wide severities
/// that a subdirectory can refine. Each non-blank, non-`#` line is
/// `allow|off|warn|deny|error <rule>`.
fn read_lint_config(target: &str, sev: &mut HashMap<String, Severity>) {
    let start = Path::new(target).parent().unwrap_or_else(|| Path::new("."));
    let abs = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    // ancestors() is nearest-first; reverse so the root applies first and nearer
    // directories overwrite it.
    let mut dirs: Vec<PathBuf> = abs.ancestors().map(|p| p.to_path_buf()).collect();
    dirs.reverse();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(".velalint")) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut it = line.split_whitespace();
            if let (Some(kind), Some(rule)) = (it.next(), it.next()) {
                if let Some(s) = parse_severity(kind) {
                    sev.insert(rule.to_string(), s);
                }
            }
        }
    }
}

/// Report lints for one file. Prints `path:line:col: warning[rule]: …` to
/// stderr. `--deny` makes any lint a non-zero exit (CI gate); `--deny-rule
/// <rule>` fails only on the named rule(s); `--allow <rule>` suppresses a rule.
/// shortcut: single file, no `use` expansion — lints exactly the file given.
fn lint(args: &[String]) -> ExitCode {
    // `--list-rules` prints the known rule slugs and exits (no file needed).
    if args.iter().any(|a| a == "--list-rules") {
        for r in vela_types::RULES {
            println!("{r}");
        }
        return ExitCode::SUCCESS;
    }
    // `--explain <rule>` prints a one-line description of a rule and exits.
    if let Some(i) = args.iter().position(|a| a == "--explain") {
        let Some(rule) = args.get(i + 1) else {
            eprintln!("vela: `--explain` needs a rule, e.g. `vela lint --explain shadowed-let`");
            return ExitCode::FAILURE;
        };
        return match vela_types::explain(rule) {
            Some(desc) => {
                println!("{rule}: {desc}");
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("vela: unknown rule `{rule}` (see `vela lint --list-rules`)");
                ExitCode::FAILURE
            }
        };
    }
    let Some(path) = positional_file(args) else {
        eprintln!("vela: expected a file, e.g. `vela lint main.vl`");
        return ExitCode::FAILURE;
    };
    // Per-rule severity (default Warn). `--deny` promotes every non-Off rule to
    // Error (CI gate); `--deny-rule`/`--error <r>` → Error, `--warn <r>` → Warn,
    // `--allow <r>` → Off. All repeat and accept the `=rule` form; a `.velalint`
    // walked up from the file sets the same severities, with flags winning.
    let deny_all = args.iter().any(|a| a == "--deny");
    // `--json` emits machine-readable LSP-style diagnostics (for editors) to
    // stdout instead of the human caret output.
    let json = args.iter().any(|a| a == "--json");
    let mut sev: HashMap<String, Severity> = HashMap::new();
    // Config first (ancestors), so command-line flags below override it.
    read_lint_config(path, &mut sev);
    let flag_sev = |flag: &str| -> Option<Severity> {
        match flag {
            "--allow" => Some(Severity::Off),
            "--warn" => Some(Severity::Warn),
            "--deny-rule" | "--error" => Some(Severity::Error),
            _ => None,
        }
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(s) = flag_sev(a) {
            if let Some(v) = args.get(i + 1) {
                sev.insert(v.clone(), s);
            }
            i += 2;
            continue;
        }
        if let Some((flag, rule)) = a.split_once('=') {
            if let Some(s) = flag_sev(flag) {
                sev.insert(rule.to_string(), s);
            }
        }
        i += 1;
    }
    // Resolve a rule's effective severity: an explicit Off always wins (even
    // under `--deny`), otherwise `--deny` forces Error.
    let resolve = |rule: &str| -> Severity {
        match sev.get(rule).copied().unwrap_or(Severity::Warn) {
            Severity::Off => Severity::Off,
            _ if deny_all => Severity::Error,
            other => other,
        }
    };
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("vela: cannot read `{path}`: {e}");
            return ExitCode::FAILURE;
        }
    };
    let ast = match vela_parser::parse(&src) {
        Ok(a) => a,
        Err(errs) => {
            if json {
                let items: Vec<String> = errs
                    .iter()
                    .map(|e| json_diag(&src, e.span, "error", None, &e.msg))
                    .collect();
                println!("[{}]", items.join(","));
            } else {
                for e in &errs {
                    diagnostic(path, &src, e.span, &e.msg);
                }
            }
            return ExitCode::FAILURE;
        }
    };
    // Each surviving lint carries its resolved severity; Off ones are dropped.
    let ls: Vec<(vela_types::Lint, Severity)> = vela_types::lints(&ast)
        .into_iter()
        .map(|l| {
            let s = resolve(l.rule);
            (l, s)
        })
        .filter(|(_, s)| *s != Severity::Off)
        .collect();
    let any_error = ls.iter().any(|(_, s)| *s == Severity::Error);
    if json {
        let items: Vec<String> = ls
            .iter()
            .map(|(l, s)| {
                let label = if *s == Severity::Error {
                    "error"
                } else {
                    "warning"
                };
                json_diag(&src, l.span, label, Some(l.rule), &l.msg)
            })
            .collect();
        println!("[{}]", items.join(","));
        return if any_error {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    for (l, s) in &ls {
        let label = if *s == Severity::Error {
            "error"
        } else {
            "warning"
        };
        let (line, col, text) = locate(&src, l.span.start as usize);
        eprintln!(
            "{path}:{line}:{col}: {label}[{}]: {}\n  {text}\n  {}^",
            l.rule,
            l.msg,
            " ".repeat(col.saturating_sub(1))
        );
    }
    if ls.is_empty() {
        println!("no lints in {path}");
        ExitCode::SUCCESS
    } else {
        eprintln!("{} lint(s) in {path}", ls.len());
        if any_error {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

/// Recursively collect `*.vl` files under `dir` into `out`.
fn collect_vl(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_vl(&path, out);
        } else if path.extension().is_some_and(|e| e == "vl") {
            out.push(path);
        }
    }
}

fn build(args: &[String]) -> ExitCode {
    match flag_value(args, "--target").as_deref() {
        Some("web") => return build_web(args),
        Some("bin") => return build_bin(args),
        Some(other) => {
            eprintln!("vela: unknown --target `{other}` (expected `web` or `bin`)");
            return ExitCode::FAILURE;
        }
        None => {}
    }
    let Some(path) = positional_file(args) else {
        eprintln!("vela: expected a file, e.g. `vela build main.vl`");
        return ExitCode::FAILURE;
    };
    let out = flag_value(args, "-o")
        .or_else(|| flag_value(args, "--out"))
        .unwrap_or_else(|| path.trim_end_matches(".vl").to_string() + ".vlb");

    let program = match compile_file(path, &[]) {
        Ok(p) => p,
        Err(code) => return code,
    };
    match std::fs::write(&out, program.to_vlb()) {
        Ok(()) => {
            println!("wrote {out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("vela: cannot write `{out}`: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `vela build --target web <file.vl> [-o dir]` → a runnable web bundle:
/// `index.html` + `vela.mjs` loader + the `vela_wasm.wasm` runtime + the
/// program compiled to `app.vlb`. The wasm compiles nothing in the browser — it
/// runs the pre-built bytecode, so multi-file (`use`) programs work on web too.
fn build_web(args: &[String]) -> ExitCode {
    let Some(path) = positional_file(args) else {
        eprintln!("vela: expected a file, e.g. `vela build --target web app.vl`");
        return ExitCode::FAILURE;
    };
    let out = flag_value(args, "-o")
        .or_else(|| flag_value(args, "--out"))
        .unwrap_or_else(|| "web".to_string());

    let Some(wasm) = locate_wasm() else {
        eprintln!(
            "vela: cannot find vela_wasm.wasm — build the web runtime first:\n  \
             cargo build -p vela-wasm --manifest-path crates/vela-wasm/Cargo.toml \\\n    \
             --target wasm32-unknown-unknown --release\n\
             or point VELA_WASM at the built module."
        );
        return ExitCode::FAILURE;
    };

    // Compile (resolving `use`) on the host, ship the bytecode. Allow the
    // reactive host natives (frame/mouse/recall/remember) — the web runtime
    // registers them, so a scene program can animate and react in the browser.
    let program = match compile_file(
        path,
        &["frame", "mouse", "recall", "remember", "keys", "scroll"],
    ) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let dir = Path::new(&out);
    let write = |name: &str, bytes: &[u8]| -> Result<(), ExitCode> {
        std::fs::write(dir.join(name), bytes).map_err(|e| {
            eprintln!("vela: cannot write `{out}/{name}`: {e}");
            ExitCode::FAILURE
        })
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("vela: cannot create `{out}`: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(code) = write("app.vlb", &program.to_vlb()) {
        return code;
    }
    if let Err(e) = std::fs::copy(&wasm, dir.join("vela_wasm.wasm")) {
        eprintln!("vela: cannot copy wasm into `{out}`: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(code) = write("vela.mjs", VELA_MJS.as_bytes()) {
        return code;
    }
    if let Err(code) = write("index.html", INDEX_HTML.as_bytes()) {
        return code;
    }

    println!("wrote {out}/ (index.html, vela.mjs, vela_wasm.wasm, app.vlb)");
    println!("serve it:  (cd {out} && python3 -m http.server) then open http://localhost:8000");
    ExitCode::SUCCESS
}

/// `vela build --target bin <file.vl> [-o name]` → a standalone executable: this
/// `vela` runner with the compiled program appended. Running it needs no `vela`
/// install and no source — `main` detects the embedded payload and runs it.
fn build_bin(args: &[String]) -> ExitCode {
    let Some(path) = positional_file(args) else {
        eprintln!("vela: expected a file, e.g. `vela build --target bin app.vl`");
        return ExitCode::FAILURE;
    };
    let out = flag_value(args, "-o")
        .or_else(|| flag_value(args, "--out"))
        .unwrap_or_else(|| {
            // default: the source's file stem (app.vl -> app)
            Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("app")
                .to_string()
        });

    let program = match compile_file(path, &[]) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let stub = match std::env::current_exe().and_then(std::fs::read) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("vela: cannot read the vela runner to embed into: {e}");
            return ExitCode::FAILURE;
        }
    };

    let vlb = program.to_vlb();
    let mut bytes = stub;
    bytes.extend_from_slice(&vlb);
    bytes.extend_from_slice(EMBED_MAGIC);
    bytes.extend_from_slice(&(vlb.len() as u64).to_le_bytes());

    if let Err(e) = std::fs::write(&out, &bytes) {
        eprintln!("vela: cannot write `{out}`: {e}");
        return ExitCode::FAILURE;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755));
    }
    println!("wrote {out} (standalone, {} KB)", bytes.len() / 1024);
    ExitCode::SUCCESS
}

/// If this executable carries an embedded `.vlb` payload (a `--target bin`
/// build), return its program. Reads only the file's tail, so normal CLI
/// startup pays a 16-byte seek, not a full self-read.
fn embedded_program() -> Option<vela_bytecode::Program> {
    use std::io::{Read, Seek, SeekFrom};
    let exe = std::env::current_exe().ok()?;
    let mut f = std::fs::File::open(exe).ok()?;
    let total = f.seek(SeekFrom::End(0)).ok()?;
    if total < 16 {
        return None;
    }
    f.seek(SeekFrom::End(-16)).ok()?;
    let mut footer = [0u8; 16];
    f.read_exact(&mut footer).ok()?;
    if &footer[..8] != EMBED_MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(footer[8..16].try_into().ok()?);
    if len == 0 || len + 16 > total {
        return None;
    }
    f.seek(SeekFrom::End(-(16 + len as i64))).ok()?;
    let mut vlb = vec![0u8; len as usize];
    f.read_exact(&mut vlb).ok()?;
    vela_bytecode::Program::from_vlb(&vlb).ok()
}

/// The prebuilt wasm runtime: `$VELA_WASM`, else the usual build output paths.
fn locate_wasm() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("VELA_WASM") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    [
        "crates/vela-wasm/target/wasm32-unknown-unknown/release/vela_wasm.wasm",
        "target/wasm32-unknown-unknown/release/vela_wasm.wasm",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

/// First positional (non-flag) arg after the subcommand, skipping `-flag value`
/// pairs for the value-taking flags.
fn positional_file(args: &[String]) -> Option<&String> {
    let value_flags = [
        "-o",
        "--out",
        "--target",
        "--allow",
        "--deny-rule",
        "--warn",
        "--error",
    ];
    let mut i = 1; // skip the subcommand itself
    while i < args.len() {
        let a = &args[i];
        if value_flags.contains(&a.as_str()) {
            i += 2;
        } else if a.starts_with('-') {
            i += 1;
        } else {
            return Some(a);
        }
    }
    None
}

/// Value of `--name value` or `--name=value`, if present.
fn flag_value(args: &[String], name: &str) -> Option<String> {
    let eq = format!("{name}=");
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            return args.get(i + 1).cloned();
        }
        if let Some(v) = args[i].strip_prefix(&eq) {
            return Some(v.to_string());
        }
        i += 1;
    }
    None
}

/// ESM loader shipped into the bundle. `startVela` loads the wasm + the `.vlb`
/// and, each animation frame, runs the program: if `main()` returns a scene it
/// paints the draw commands onto the canvas (reactive — `frame()`/`mouse()`
/// animate and react); if it returns a non-scene, it falls back to printing.
const VELA_MJS: &str = r#"// vela.mjs — load the Vela wasm runtime, run a .vlb, render its scene.
// startVela({ wasmUrl, vlbUrl, canvas, onPrint, onStatus }) drives a frame each
// requestAnimationFrame. The program's main() returns a scene; the runtime lays
// it out and hands the draw commands here as JSON, which we paint on the canvas.

function painter(ctx) {
  const rgba = (c) => `rgba(${c[0]},${c[1]},${c[2]},${c[3] / 255})`;
  function round(x, y, w, h, r) {
    r = Math.min(r, w / 2, h / 2);
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.arcTo(x + w, y, x + w, y + h, r);
    ctx.arcTo(x + w, y + h, x, y + h, r);
    ctx.arcTo(x, y + h, x, y, r);
    ctx.arcTo(x, y, x + w, y, r);
    ctx.closePath();
  }
  return (cmds) => {
    ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height);
    for (const c of cmds) {
      switch (c.cmd) {
        case "fill":
          ctx.fillStyle = rgba(c.color);
          ctx.fillRect(c.x, c.y, c.w, c.h);
          break;
        case "rounded_fill":
          ctx.fillStyle = rgba(c.color);
          round(c.x, c.y, c.w, c.h, c.radius);
          ctx.fill();
          break;
        case "border":
          ctx.strokeStyle = rgba(c.color);
          ctx.lineWidth = c.width;
          round(c.x, c.y, c.w, c.h, c.radius);
          ctx.stroke();
          break;
        case "text":
          ctx.save();
          ctx.beginPath();
          ctx.rect(c.x, c.y, c.w, c.h); // clip to the box, like the engine
          ctx.clip();
          ctx.fillStyle = c.color ? rgba(c.color) : "rgb(200,200,210)";
          ctx.font = `${Math.floor(c.h)}px ui-monospace, monospace`;
          ctx.textBaseline = "middle";
          ctx.fillText(c.content, c.x, c.y + c.h / 2);
          ctx.restore();
          break;
        case "image":
          ctx.putImageData(new ImageData(new Uint8ClampedArray(c.rgba), c.w, c.h), c.x, c.y);
          break;
        case "push_clip":
          ctx.save();
          ctx.beginPath();
          ctx.rect(c.x, c.y, c.w, c.h);
          ctx.clip();
          break;
        case "pop_clip":
          ctx.restore();
          break;
        case "push_transform":
          ctx.save();
          ctx.transform(c.m[0], c.m[1], c.m[2], c.m[3], c.m[4], c.m[5]);
          break;
        case "pop_transform":
          ctx.restore();
          break;
      }
    }
  };
}

export async function startVela({ wasmUrl, vlbUrl, canvas, onPrint = console.log, onStatus }) {
  const ctx = canvas.getContext("2d");
  const paint = painter(ctx);
  const dec = new TextDecoder();
  let mem;
  let frame = 0;
  const mouse = { x: 0, y: 0, down: 0 };
  const keyq = []; // queued key codes: codepoint, or -8 backspace / -13 enter
  let scrollDy = 0; // accumulated wheel delta (px) since scroll() last drained it
  let lastCmds = null; // the JSON from the most recent vela_host_render

  const imports = {
    env: {
      vela_host_print: (p, n) => onPrint(dec.decode(new Uint8Array(mem.buffer, p, n))),
      vela_host_render: (p, n) => { lastCmds = dec.decode(new Uint8Array(mem.buffer, p, n)); },
      vela_host_frame: () => BigInt(frame),
      vela_host_mouse_x: () => BigInt(mouse.x),
      vela_host_mouse_y: () => BigInt(mouse.y),
      vela_host_mouse_down: () => BigInt(mouse.down),
      vela_host_key_next: () => BigInt(keyq.length ? keyq.shift() : 0),
      vela_host_scroll_dy: () => { const d = Math.round(scrollDy); scrollDy = 0; return BigInt(d); },
    },
  };

  // Wheel → accumulated scroll delta the scroll() native drains each frame.
  // preventDefault so the wheel drives the Vela scene, not the page.
  canvas.addEventListener("wheel", (e) => { scrollDy += e.deltaY; e.preventDefault(); }, { passive: false });

  // Keyboard → the queue the keys() native drains. Printable chars go as their
  // codepoint; Backspace/Enter as sentinels. Keydowns are captured on the window.
  window.addEventListener("keydown", (e) => {
    if (e.key === "Backspace") { keyq.push(-8); e.preventDefault(); }
    else if (e.key === "Enter") { keyq.push(-13); }
    else if (e.key.length === 1) { keyq.push(e.key.codePointAt(0)); }
  });
  const { instance } = await WebAssembly.instantiate(await (await fetch(wasmUrl)).arrayBuffer(), imports);
  const { memory, vela_alloc, vela_free, vela_render_vlb } = instance.exports;
  mem = memory;
  const vlb = new Uint8Array(await (await fetch(vlbUrl)).arrayBuffer());

  // Map a pointer event to scene pixels (canvas backing-store coords).
  const toScene = (e) => {
    const r = canvas.getBoundingClientRect();
    mouse.x = Math.round((e.clientX - r.left) * canvas.width / r.width);
    mouse.y = Math.round((e.clientY - r.top) * canvas.height / r.height);
  };
  canvas.addEventListener("pointerdown", (e) => { toScene(e); mouse.down = 1; });
  canvas.addEventListener("pointermove", (e) => toScene(e));
  window.addEventListener("pointerup", () => { mouse.down = 0; });

  function runOnce() {
    const ptr = vela_alloc(vlb.length);
    new Uint8Array(mem.buffer, ptr, vlb.length).set(vlb);
    const code = vela_render_vlb(ptr, vlb.length);
    vela_free(ptr, vlb.length);
    return code;
  }

  function sizeFromScene(cmds) {
    // the first command is the full-canvas bg fill → use it to size the canvas
    const bg = cmds[0];
    if (bg && bg.w && bg.h) { canvas.width = Math.ceil(bg.w); canvas.height = Math.ceil(bg.h); }
  }

  const code = runOnce();
  if (code === 0 && lastCmds) {
    const first = JSON.parse(lastCmds);
    sizeFromScene(first);
    paint(first);
    if (onStatus) onStatus("scene");
    const loop = () => {
      frame++;
      if (runOnce() === 0 && lastCmds) paint(JSON.parse(lastCmds));
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
    return "scene";
  }
  // Not a scene (code 4) or an error: the program's print() output is the result.
  if (onStatus) onStatus(code === 4 ? "print" : `error ${code}`);
  return code === 4 ? "print" : `error ${code}`;
}
"#;

/// The bundle's entry page: renders the program's scene on a canvas, or falls
/// back to printing its output when `main()` doesn't return a scene.
const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Vela — web build</title>
<style>
  :root { color-scheme: dark; }
  body { font: 14px/1.6 ui-monospace, SFMono-Regular, Menlo, monospace;
         margin: 0; min-height: 100vh; display: grid; place-items: center;
         gap: 1rem; padding: 1.5rem; background: #0a0a10; color: #e6e6ea; }
  canvas { max-width: 100%; box-shadow: 0 8px 40px #0008; border-radius: 6px;
           touch-action: none; display: none; }
  #out { white-space: pre-wrap; background: #16161d; border: 1px solid #26263a;
         border-radius: 8px; padding: 1rem; min-width: 20rem; display: none; }
  #status { font-size: 12px; color: #7a7f95; }
</style>
<canvas id="c" width="320" height="200"></canvas>
<pre id="out"></pre>
<div id="status">loading…</div>
<script type="module">
  import { startVela } from "./vela.mjs";
  const canvas = document.getElementById("c");
  const out = document.getElementById("out");
  const status = document.getElementById("status");
  try {
    const mode = await startVela({
      wasmUrl: "./vela_wasm.wasm",
      vlbUrl: "./app.vlb",
      canvas,
      onPrint: (line) => { out.textContent += line + "\n"; },
      onStatus: (s) => { status.textContent = s === "scene" ? "rendered from a .vl program" : s; },
    });
    if (mode === "scene") { canvas.style.display = "block"; }
    else { out.style.display = "block"; } // the program printed instead of drawing
  } catch (e) {
    status.textContent = `loader error: ${e}`;
  }
</script>
</html>
"#;

/// Interactive shell: each line is evaluated as the body of `main`, and a
/// non-Unit result is printed. Banner and prompt go to stderr so stdout holds
/// only results. shortcut: no state is kept between lines (no cross-line `let`
/// or top-level defs); add a persistent session when the REPL grows up.
fn repl() -> ExitCode {
    use std::io::{BufRead, Write};

    eprintln!(
        "vela {} repl — one expression per line, Ctrl-D or :q to quit",
        env!("CARGO_PKG_VERSION")
    );
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        eprint!("vela> ");
        let _ = std::io::stderr().flush();
        let Some(line) = lines.next() else { break };
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == ":q" || trimmed == ":quit" {
            break;
        }
        let src = format!("fn main() {{\n{line}\n}}");
        match eval_repl(&src) {
            Ok(Some(v)) => println!("{v}"),
            Ok(None) => {}
            Err(msg) => eprintln!("{msg}"),
        }
    }
    eprintln!();
    ExitCode::SUCCESS
}

/// Compile + run a one-line REPL program; `Ok(Some(v))` for a non-Unit result.
fn eval_repl(src: &str) -> Result<Option<velavm::Value>, String> {
    let ast = vela_parser::parse(src).map_err(|errs| {
        errs.iter()
            .map(|e| diag_string("<repl>", src, e.span, &e.msg))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let program =
        vela_compiler::compile(&ast).map_err(|e| diag_string("<repl>", src, e.span, &e.msg))?;
    let mut vm = velavm::Vm::new(program);
    vela_std::register_std(&mut vm);
    match vm.run() {
        Ok(velavm::Value::Unit) => Ok(None),
        Ok(v) => Ok(Some(v)),
        Err(msg) => Err(format!("runtime error: {msg}")),
    }
}

/// Read, parse and compile a `.vl` source file. On error, prints diagnostics
/// and returns the exit code to propagate.
fn compile_file(path: &str, extra_natives: &[&str]) -> Result<vela_bytecode::Program, ExitCode> {
    // Resolve `use` directives into one flat program: each module's `fn`/
    // `struct`/`enum` defs are merged; only the root file's top-level statements
    // become `main`. A visited-set dedupes shared imports and breaks cycles.
    let mut visited = HashSet::new();
    let mut loaded: Vec<LoadedModule> = Vec::new();
    collect_modules(Path::new(path), true, None, None, &mut visited, &mut loaded)?;

    // Isolate cross-module name collisions. A function name defined by two or
    // more *imported* modules was a duplicate-definition error under the old
    // flat merge; instead each such definition is renamed to its qualified
    // `ns.name`, that module's own references to it are rewritten (honoring
    // local shadowing), and qualified call sites `ns.name` resolve to it — so
    // the two coexist. Names unique across modules stay bare, so existing
    // single-definition programs compile exactly as before.
    let ambiguous = ambiguous_fn_names(&loaded);
    let mut isolated: HashSet<String> = HashSet::new(); // qualified "ns.name"
    for m in &loaded {
        if let Some(ns) = &m.ns {
            for f in fn_names(&m.items) {
                if ambiguous.contains(&f) {
                    isolated.insert(format!("{ns}.{f}"));
                }
            }
        }
    }

    let mut items = Vec::new();
    let mut modules: Vec<Module> = Vec::new();
    let mut base: u32 = 0;
    for mut m in loaded {
        // this module's own fn names that are globally ambiguous → to rename
        let renamed: HashSet<String> = match &m.ns {
            Some(_) => fn_names(&m.items)
                .into_iter()
                .filter(|n| ambiguous.contains(n))
                .collect(),
            None => HashSet::new(), // the root keeps bare names (no namespace)
        };
        let len = m.src.len() as u32;
        for it in &mut m.items {
            // 1) rename this module's ambiguous fn definitions to `ns.name`
            if let (Some(ns), Item::Fn(f)) = (&m.ns, &mut *it) {
                if ambiguous.contains(&f.name) {
                    f.name = format!("{ns}.{}", f.name);
                }
            }
            // 2) desugar qualified access `x.name` (→ isolated `x.name`, else bare)
            desugar_ns(it, &m.namespaces, &isolated);
            // 3) rewrite this module's bare references to its renamed siblings
            if let Some(ns) = &m.ns {
                rewrite_self_refs(it, &renamed, ns);
            }
            // 4) shift spans to this module's global offset (for diagnostics)
            it.offset_spans(base);
        }
        items.append(&mut m.items);
        modules.push((m.path, m.src, base));
        base += len;
    }

    let ast = vela_ast::Program { items };

    // Static checks (arity of user-fn calls, …) before codegen. Each merged
    // item's spans were shifted to global offsets into the concatenated module
    // sources (see `load_module`), so `locate` maps an error back to the exact
    // file + line it came from, not just the root.
    if let Err(type_errs) = vela_types::check(&ast) {
        for e in &type_errs {
            let (path, src, span) = locate_module(&modules, e.span);
            diagnostic(&path, src, span, &e.msg);
        }
        return Err(ExitCode::FAILURE);
    }

    vela_compiler::compile_with_natives(&ast, extra_natives).map_err(|e| {
        let (path, src, span) = locate_module(&modules, e.span);
        diagnostic(&path, src, span, &e.msg);
        ExitCode::FAILURE
    })
}

/// A loaded module: its path, source, and base offset in the concatenated
/// multi-file source (every span in its merged items is shifted by this base).
type Module = (PathBuf, String, u32);

/// Map a global span back to the module that owns it and the span's offset
/// within that module's own source. Picks the last module whose base does not
/// exceed the span start, so a span sitting on a module boundary resolves to the
/// module it actually belongs to.
fn locate_module(modules: &[Module], span: Span) -> (String, &str, Span) {
    let (path, src, base) = modules
        .iter()
        .rev()
        .find(|(_, _, b)| *b <= span.start)
        .unwrap_or(&modules[0]);
    let local = Span::new(
        span.start.saturating_sub(*base),
        span.end.saturating_sub(*base),
    );
    (path.display().to_string(), src, local)
}

/// One loaded module before merging: its path, source, the namespace it was
/// imported under (`None` for the root), the already-filtered top-level items
/// (defs plus — for the root — statements), and the module namespaces visible
/// in its own body (last segment of each of its `use` paths).
struct LoadedModule {
    path: PathBuf,
    src: String,
    ns: Option<String>,
    items: Vec<Item>,
    namespaces: HashSet<String>,
}

/// Function names defined by two or more *imported* (namespaced) modules — the
/// cross-module collisions to isolate. The root is excluded: it has no namespace
/// to qualify under, so a root-vs-import clash stays a flat duplicate error.
fn ambiguous_fn_names(loaded: &[LoadedModule]) -> HashSet<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    for m in loaded {
        if m.ns.is_some() {
            for name in fn_names(&m.items) {
                *count.entry(name).or_insert(0) += 1;
            }
        }
    }
    count
        .into_iter()
        .filter(|(_, c)| *c >= 2)
        .map(|(n, _)| n)
        .collect()
}

/// The top-level function names in a module's items.
fn fn_names(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Fn(f) => Some(f.name.clone()),
            _ => None,
        })
        .collect()
}

/// Collect this module and, recursively, everything it `use`s, into `loaded`
/// (merging happens afterward in `compile_file`). Imported modules contribute
/// their definitions; their top-level statements are dropped (only the root's
/// run). `visited` dedupes shared imports and guards against import cycles.
///
/// `ns` is the namespace this module was imported under (last segment of the
/// `use` path, `None` for the root). `only`, when `Some`, is the selective
/// import `use a.{x, y}`: it keeps only *this* module's named defs (its
/// transitive imports still load in full), so an unlisted sibling stays unbound.
fn collect_modules(
    path: &Path,
    is_root: bool,
    ns: Option<String>,
    only: Option<&[String]>,
    visited: &mut HashSet<PathBuf>,
    loaded: &mut Vec<LoadedModule>,
) -> Result<(), ExitCode> {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canon) {
        return Ok(()); // already loaded (or a cycle) — skip
    }
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("vela: cannot read `{}`: {e}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };
    let ast = match vela_parser::parse(&src) {
        Ok(a) => a,
        Err(errs) => {
            let p = path.display().to_string();
            for e in &errs {
                diagnostic(&p, &src, e.span, &e.msg);
            }
            return Err(ExitCode::FAILURE);
        }
    };
    let dir = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    // Namespaces visible in THIS file: the last segment of each `use` path.
    let namespaces: HashSet<String> = ast
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Use(u) => u.segments.last().cloned(),
            _ => None,
        })
        .collect();

    let mut items = Vec::new();
    for item in ast.items {
        match item {
            // `use a.b.c` → `a/b/c.vl` relative to this file. The namespace the
            // child is imported under is the last path segment.
            Item::Use(u) => {
                let rel = u.segments.join("/") + ".vl";
                let sub = (!u.names.is_empty()).then_some(u.names.as_slice());
                let child_ns = u.segments.last().cloned();
                collect_modules(&dir.join(rel), false, child_ns, sub, visited, loaded)?;
            }
            Item::Stmt(_) if !is_root => {} // imported modules give defs, not main
            // A selective import keeps only its named defs; everything else
            // (root, plain `use`) keeps all of them.
            other if only.is_some_and(|names| !def_is_named(&other, names)) => {}
            other => items.push(other),
        }
    }
    loaded.push(LoadedModule {
        path: path.to_path_buf(),
        src,
        ns,
        items,
        namespaces,
    });
    Ok(())
}

/// Rewrite qualified module access `ns.name` for each namespace `ns` visible in
/// this module. If `ns.name` names an isolated (collision-renamed) definition it
/// resolves to the qualified function `ns.name`; otherwise the name is unique
/// and flat-merged, so it resolves to the bare `name`. Either way the call site
/// may document a function's origin (`helper.greet(x)`).
///
/// shortcut: single-level names only (`a.b.c` is not a namespace path), and a
/// local variable named like an imported module is shadowed by the namespace.
fn desugar_ns(item: &mut Item, namespaces: &HashSet<String>, isolated: &HashSet<String>) {
    if namespaces.is_empty() {
        return;
    }
    vela_ast::for_each_expr_mut(item, &mut |e| {
        let replacement = match &*e {
            vela_ast::Expr::Field { base, name, span } => match base.as_ref() {
                vela_ast::Expr::Ident(id, _) if namespaces.contains(id) => {
                    let qualified = format!("{id}.{name}");
                    let resolved = if isolated.contains(&qualified) {
                        qualified
                    } else {
                        name.clone()
                    };
                    Some(vela_ast::Expr::Ident(resolved, *span))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(r) = replacement {
            *e = r;
        }
    });
}

/// Rewrite a module's own bare references to its collision-renamed functions:
/// a bare `Ident(n)` with `n ∈ renamed` becomes `Ident("ns.n")`, so a sibling
/// call inside the module still finds its (now qualified) definition. A local
/// binding (param, `let`, `for`, closure param, match binding) that shadows `n`
/// is respected — its reference is left bare. Honors the compiler's resolution
/// order (locals before functions).
fn rewrite_self_refs(item: &mut Item, renamed: &HashSet<String>, ns: &str) {
    if renamed.is_empty() {
        return;
    }
    let mut r = SelfRef {
        renamed,
        ns,
        scopes: vec![HashSet::new()],
    };
    r.item(item);
}

struct SelfRef<'a> {
    renamed: &'a HashSet<String>,
    ns: &'a str,
    scopes: Vec<HashSet<String>>,
}

impl SelfRef<'_> {
    fn shadowed(&self, n: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(n))
    }
    fn bind(&mut self, n: &str) {
        self.scopes.last_mut().unwrap().insert(n.to_string());
    }
    fn item(&mut self, it: &mut Item) {
        match it {
            Item::Fn(f) => {
                self.scopes
                    .push(f.params.iter().map(|p| p.name.clone()).collect());
                for p in &mut f.params {
                    if let Some(d) = &mut p.default {
                        self.expr(d);
                    }
                }
                self.block(&mut f.body);
                self.scopes.pop();
            }
            Item::Stmt(s) => self.stmt(s), // root statements
            Item::Struct(_) | Item::Enum(_) | Item::Use(_) => {}
        }
    }
    fn block(&mut self, b: &mut vela_ast::Block) {
        self.scopes.push(HashSet::new());
        for s in &mut b.stmts {
            self.stmt(s);
        }
        if let Some(t) = &mut b.tail {
            self.expr(t);
        }
        self.scopes.pop();
    }
    fn stmt(&mut self, s: &mut Stmt) {
        use vela_ast::Stmt::*;
        match s {
            Let { name, value, .. } => {
                self.expr(value); // value is in scope BEFORE the binding
                self.bind(name);
            }
            Return { value, .. } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            While { cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            For {
                var, iter, body, ..
            } => {
                self.expr(iter);
                self.scopes.push(HashSet::from([var.clone()]));
                self.block(body);
                self.scopes.pop();
            }
            Expr(e) => self.expr(e),
        }
    }
    fn expr(&mut self, e: &mut vela_ast::Expr) {
        use vela_ast::Expr::*;
        // A bare reference to a renamed sibling, not shadowed by a local → qualify.
        if let Ident(n, span) = e {
            if self.renamed.contains(n) && !self.shadowed(n) {
                *e = Ident(format!("{}.{}", self.ns, n), *span);
                return;
            }
        }
        match e {
            Int(..) | Float(..) | Str(..) | Bool(..) | Char(..) | Ident(..) => {}
            Unary { expr, .. } | Field { base: expr, .. } | Try { expr, .. } => self.expr(expr),
            Binary { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            Call { callee, args, .. } => {
                self.expr(callee);
                for a in args {
                    self.expr(&mut a.value);
                }
            }
            Index { base, index, .. } => {
                self.expr(base);
                self.expr(index);
            }
            Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Closure { params, body, .. } => {
                self.scopes
                    .push(params.iter().map(|p| p.name.clone()).collect());
                for p in &mut *params {
                    if let Some(d) = &mut p.default {
                        self.expr(d);
                    }
                }
                self.expr(body);
                self.scopes.pop();
            }
            If {
                cond, then, els, ..
            } => {
                self.expr(cond);
                self.block(then);
                if let Some(e) = els {
                    self.expr(e);
                }
            }
            Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee);
                for a in arms {
                    self.scopes.push(pattern_binds(&a.pat));
                    if let Some(g) = &mut a.guard {
                        self.expr(g);
                    }
                    self.expr(&mut a.body);
                    self.scopes.pop();
                }
            }
            Block(b) => self.block(b),
            List { items, .. } | Tuple { items, .. } => {
                for it in items {
                    self.expr(it);
                }
            }
            Map { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            StructLit { fields, .. } => {
                for (_, v) in fields {
                    self.expr(v);
                }
            }
        }
    }
}

/// Names a match pattern binds into its arm (guard + body).
fn pattern_binds(p: &vela_ast::Pattern) -> HashSet<String> {
    use vela_ast::Pattern::*;
    let mut out = HashSet::new();
    fn go(p: &vela_ast::Pattern, out: &mut HashSet<String>) {
        match p {
            Bind(n, _) => {
                out.insert(n.clone());
            }
            vela_ast::Pattern::Variant { bindings, .. } => {
                for b in bindings {
                    go(b, out);
                }
            }
            Wildcard(_) | Int(..) | Str(..) | Bool(..) => {}
        }
    }
    go(p, &mut out);
    out
}

/// Whether a top-level definition's name is in a selective-import list. Items
/// without a name (stray statements) never match, so they are filtered out.
fn def_is_named(item: &Item, names: &[String]) -> bool {
    let name = match item {
        Item::Fn(d) => &d.name,
        Item::Struct(d) => &d.name,
        Item::Enum(d) => &d.name,
        _ => return false,
    };
    names.iter().any(|n| n == name)
}

fn execute_program(program: vela_bytecode::Program) -> ExitCode {
    let mut vm = velavm::Vm::new(program);
    vela_std::register_std(&mut vm);
    match vm.run() {
        Ok(_) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("vela: runtime error: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// `vela tree <file>`: run a program whose `main` returns a scene Map and print
/// its node tree (devtools). Reuses `vela_std::scene_tree_string`.
fn tree(path: Option<&String>) -> ExitCode {
    let Some(path) = path else {
        eprintln!("vela: expected a file, e.g. `vela tree main.vl`");
        return ExitCode::FAILURE;
    };
    let program = match compile_file(path, &[]) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let mut vm = velavm::Vm::new(program);
    vela_std::register_std(&mut vm);
    let value = match vm.run() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("vela: runtime error: {msg}");
            return ExitCode::FAILURE;
        }
    };
    match vela_std::scene_tree_string(&value) {
        Ok(s) => {
            print!("{s}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("vela: `main` must return a scene Map for `tree`: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A parsed `vela.toml`. Dependencies are `name = "version-req"` pairs; the
/// registry/network that resolves them is not built yet (TODO: Velahub).
#[derive(Debug, PartialEq)]
struct Manifest {
    name: String,
    version: String,
    dependencies: Vec<(String, String)>,
}

/// Parse the tiny subset of TOML a `vela.toml` uses: top-level `key = "value"`
/// and a single `[dependencies]` table of `name = "req"` lines. No TOML crate —
/// line-based, like `.velalint`. Rejects a missing `name`/`version`.
/// shortcut: strings only, no arrays/nested tables; upgrade when deps grow
/// fields (git/path) — then pull in a real TOML parser.
fn parse_manifest(src: &str) -> Result<Manifest, String> {
    let mut name = None;
    let mut version = None;
    let mut dependencies = Vec::new();
    let mut in_deps = false;

    for raw in src.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_deps = line == "[dependencies]";
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            return Err(format!("vela.toml: expected `key = value`, got `{line}`"));
        };
        let key = key.trim().to_string();
        let val = val.trim().trim_matches('"').to_string();
        if in_deps {
            dependencies.push((key, val));
        } else if key == "name" {
            name = Some(val);
        } else if key == "version" {
            version = Some(val);
        }
    }

    Ok(Manifest {
        name: name.ok_or("vela.toml: missing `name`")?,
        version: version.ok_or("vela.toml: missing `version`")?,
        dependencies,
    })
}

/// `vela new <name>`: scaffold a runnable project — `<name>/vela.toml` and
/// `<name>/src/main.vl`. Errors if the directory already exists. Local only;
/// no registry/network (TODO: Velahub).
fn new_project(name: Option<&String>) -> ExitCode {
    let Some(name) = name else {
        eprintln!("vela: expected a project name, e.g. `vela new hello`");
        return ExitCode::FAILURE;
    };
    let root = Path::new(name);
    if root.exists() {
        eprintln!("vela: `{name}` already exists");
        return ExitCode::FAILURE;
    }

    let manifest = format!("name = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n");
    let main_vl = format!("fn main() {{\n  print(\"hello from {name}\")\n}}\n");

    // Self-check: the template we're about to write must parse as a manifest.
    let parsed = match parse_manifest(&manifest) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("vela: internal error, bad manifest template: {e}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(e) = std::fs::create_dir_all(root.join("src")) {
        eprintln!("vela: cannot create `{name}`: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = std::fs::write(root.join("vela.toml"), manifest) {
        eprintln!("vela: cannot write vela.toml: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = std::fs::write(root.join("src/main.vl"), main_vl) {
        eprintln!("vela: cannot write src/main.vl: {e}");
        return ExitCode::FAILURE;
    }

    println!(
        "created `{}` v{} ({} dependencies) — run it with `cd {name} && vela run src/main.vl`",
        parsed.name,
        parsed.version,
        parsed.dependencies.len()
    );
    ExitCode::SUCCESS
}

/// The LSP-style diagnostics for a source, as a JSON array string `[{...},…]`
/// — the same shape `vela lint --json` prints. Parse errors become severity
/// `error` (rule null); otherwise every lint becomes a `warning`.
fn diagnostics_json(src: &str) -> String {
    let items: Vec<String> = match vela_parser::parse(src) {
        Err(errs) => errs
            .iter()
            .map(|e| json_diag(src, e.span, "error", None, &e.msg))
            .collect(),
        Ok(ast) => vela_types::lints(&ast)
            .iter()
            .map(|l| json_diag(src, l.span, "warning", Some(l.rule), &l.msg))
            .collect(),
    };
    format!("[{}]", items.join(","))
}

/// Byte offset of an LSP range endpoint (`"start"`/`"end"`) within `doc`, via
/// `offset_at`. Missing fields default to line 0, character 0.
fn lsp_range_offset(doc: &str, range: &serde_json::Value, key: &str) -> usize {
    let p = range.get(key);
    let line = p
        .and_then(|p| p.get("line"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0) as usize;
    let chr = p
        .and_then(|p| p.get("character"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0) as usize;
    offset_at(doc, line, chr)
}

fn offset_at(src: &str, line: usize, character: usize) -> usize {
    // Start byte of the target line.
    let mut line_start = 0usize;
    if line > 0 {
        let mut seen = 0usize;
        let mut found = false;
        for (i, c) in src.char_indices() {
            if c == '\n' {
                seen += 1;
                if seen == line {
                    line_start = i + 1;
                    found = true;
                    break;
                }
            }
        }
        if !found {
            return src.len();
        }
    }
    // Advance `character` UTF-16 code units within the line (LSP positions are
    // UTF-16, not chars), clamping at the newline / end of source. An astral
    // char counts as two units; a position landing inside a surrogate pair
    // resolves to that char's start byte.
    let mut utf16 = 0usize;
    for (i, c) in src[line_start..].char_indices() {
        if c == '\n' || utf16 >= character {
            return line_start + i;
        }
        utf16 += c.len_utf16();
    }
    src.len()
}

/// Hover for a position: the signature of the top-level item under the cursor
/// as a markdown `contents` object, or `None` if nothing is there / parse fails.
fn hover_json(src: &str, line: usize, character: usize) -> Option<String> {
    let prog = vela_parser::parse(src).ok()?;
    let byte = offset_at(src, line, character) as u32;
    for item in &prog.items {
        let (span, label) = match item {
            Item::Fn(f) => (f.span, vela_ast::format_signature(f)),
            Item::Struct(s) => (s.span, format!("struct {}", s.name)),
            Item::Enum(e) => (e.span, format!("enum {}", e.name)),
            _ => continue,
        };
        if byte >= span.start && byte < span.end {
            let md = format!("```vela\n{label}\n```");
            return Some(format!(
                "{{\"contents\":{{\"kind\":\"markdown\",\"value\":\"{}\"}}}}",
                json_escape(&md)
            ));
        }
    }
    None
}

/// Top-level names of a source as an LSP `CompletionItem[]` JSON array:
/// functions (CompletionItemKind 3), structs (22) and enums (7). Empty on a
/// parse error.
fn completion_json(src: &str) -> String {
    let Ok(prog) = vela_parser::parse(src) else {
        return "[]".to_string();
    };
    let items: Vec<String> = prog
        .items
        .iter()
        .filter_map(|it| {
            let (name, kind) = match it {
                Item::Fn(f) => (&f.name, 3),
                Item::Struct(s) => (&s.name, 22),
                Item::Enum(e) => (&e.name, 7),
                _ => return None,
            };
            Some(format!(
                "{{\"label\":\"{0}\",\"kind\":{kind}}}",
                json_escape(name)
            ))
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Go-to-definition: the `Location` (uri + span range) of the top-level item
/// whose name is the word under the cursor, or `None` if nothing matches.
fn definition_json(src: &str, uri: &str, line: usize, character: usize) -> Option<String> {
    let byte = offset_at(src, line, character);
    // Word under the cursor: run of identifier chars around `byte`.
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let bytes = src.as_bytes();
    let mut start = byte;
    while start > 0 && is_ident(bytes[start - 1] as char) {
        start -= 1;
    }
    let mut end = byte;
    while end < bytes.len() && is_ident(bytes[end] as char) {
        end += 1;
    }
    let word = &src[start..end];
    if word.is_empty() {
        return None;
    }
    let prog = vela_parser::parse(src).ok()?;
    for item in &prog.items {
        let (name, span) = match item {
            Item::Fn(f) => (&f.name, f.span),
            Item::Struct(s) => (&s.name, s.span),
            Item::Enum(e) => (&e.name, e.span),
            _ => continue,
        };
        if name.as_str() == word {
            return Some(format!(
                "{{\"uri\":\"{}\",\"range\":{}}}",
                json_escape(uri),
                lsp_range(src, span)
            ));
        }
    }
    None
}

/// Write one JSON-RPC message to stdout with LSP `Content-Length` framing.
fn lsp_send(msg: &str) {
    use std::io::Write;
    let out = std::io::stdout();
    let mut lock = out.lock();
    let _ = write!(lock, "Content-Length: {}\r\n\r\n{}", msg.len(), msg);
    let _ = lock.flush();
}

/// Publish diagnostics for one document (a `textDocument/publishDiagnostics`
/// notification). The `diagnostics` array is `diagnostics_json`.
fn lsp_publish(uri: &str, src: &str) {
    lsp_send(&format!(
        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":{}}}}}",
        json_escape(uri),
        diagnostics_json(src)
    ));
}

/// `vela lsp`: a minimal Language Server over stdio (JSON-RPC, `Content-Length`
/// framing). Handles `initialize`/`shutdown`/`exit`, republishes the lint
/// diagnostics on `didOpen`/`didChange`/`didClose` (incremental sync —
/// `textDocumentSync: 2` — applying each ranged change, or a whole-text change
/// when a change omits its range), and answers `documentSymbol`, `hover`,
/// `completion` and `definition` from the open-document store.
fn lsp() -> ExitCode {
    use std::io::{BufRead, Read};
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    // Open documents (uri → current full text), so requests like
    // documentSymbol can see the text last synced via didOpen/didChange.
    let mut docs: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    loop {
        // Read headers until the blank line; EOF ends the server.
        let mut content_len = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return ExitCode::SUCCESS;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length:") {
                content_len = n.trim().parse().unwrap_or(0);
            }
        }
        if content_len == 0 {
            continue;
        }
        let mut buf = vec![0u8; content_len];
        if reader.read_exact(&mut buf).is_err() {
            return ExitCode::SUCCESS;
        }
        let msg: serde_json::Value = match serde_json::from_slice(&buf) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
        match method {
            "initialize" => lsp_send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"capabilities\":{{\"textDocumentSync\":2,\"documentSymbolProvider\":true,\"hoverProvider\":true,\"completionProvider\":{{}},\"definitionProvider\":true}}}}}}"
            )),
            "textDocument/didOpen" => {
                let td = msg.get("params").and_then(|p| p.get("textDocument"));
                if let (Some(uri), Some(text)) = (
                    td.and_then(|t| t.get("uri")).and_then(|u| u.as_str()),
                    td.and_then(|t| t.get("text")).and_then(|u| u.as_str()),
                ) {
                    docs.insert(uri.to_string(), text.to_string());
                    lsp_publish(uri, text);
                }
            }
            "textDocument/didChange" => {
                let params = msg.get("params");
                let uri = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str());
                // Incremental sync (textDocumentSync: 2): apply each change to the
                // stored text in order. A change with a `range` edits that span; a
                // change without one replaces the whole document (full sync is a
                // valid subset). Positions reuse `offset_at` (byte offsets; UTF-16
                // columns are treated as char columns — exact for ASCII/BMP).
                if let Some(uri) = uri {
                    let mut doc = docs.get(uri).cloned().unwrap_or_default();
                    if let Some(changes) = params
                        .and_then(|p| p.get("contentChanges"))
                        .and_then(|c| c.as_array())
                    {
                        for ch in changes {
                            let text = ch.get("text").and_then(|t| t.as_str()).unwrap_or("");
                            match ch.get("range") {
                                Some(r) => {
                                    let start = lsp_range_offset(&doc, r, "start");
                                    let end = lsp_range_offset(&doc, r, "end");
                                    if start <= end && end <= doc.len() {
                                        doc.replace_range(start..end, text);
                                    }
                                }
                                None => doc = text.to_string(),
                            }
                        }
                    }
                    docs.insert(uri.to_string(), doc.clone());
                    lsp_publish(uri, &doc);
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = msg
                    .get("params")
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                {
                    docs.remove(uri);
                    lsp_publish(uri, ""); // clear diagnostics for the closed doc
                }
            }
            "textDocument/documentSymbol" => {
                let uri = msg
                    .get("params")
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                    .unwrap_or("");
                let syms = docs
                    .get(uri)
                    .map(|s| document_symbols_json(s))
                    .unwrap_or_else(|| "[]".to_string());
                lsp_send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{syms}}}"));
            }
            "textDocument/hover" => {
                let params = msg.get("params");
                let uri = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                    .unwrap_or("");
                let pos = params.and_then(|p| p.get("position"));
                let line = pos.and_then(|p| p.get("line")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let character = pos
                    .and_then(|p| p.get("character"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let result = docs
                    .get(uri)
                    .and_then(|s| hover_json(s, line, character))
                    .unwrap_or_else(|| "null".to_string());
                lsp_send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}"));
            }
            "textDocument/completion" => {
                let uri = msg
                    .get("params")
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                    .unwrap_or("");
                let items = docs
                    .get(uri)
                    .map(|s| completion_json(s))
                    .unwrap_or_else(|| "[]".to_string());
                lsp_send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{items}}}"));
            }
            "textDocument/definition" => {
                let params = msg.get("params");
                let uri = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                    .unwrap_or("");
                let pos = params.and_then(|p| p.get("position"));
                let line = pos.and_then(|p| p.get("line")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let character = pos
                    .and_then(|p| p.get("character"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let result = docs
                    .get(uri)
                    .and_then(|s| definition_json(s, uri, line, character))
                    .unwrap_or_else(|| "null".to_string());
                lsp_send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}"));
            }
            "shutdown" => lsp_send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":null}}")),
            "exit" => return ExitCode::SUCCESS,
            _ => {}
        }
    }
}

/// LSP-style 0-based (line, UTF-16 character) for a byte offset. The character
/// column counts UTF-16 code units from the line start (LSP convention), so an
/// astral char on the line before `byte` advances it by two, not one.
fn lsp_pos(src: &str, byte: usize) -> (usize, usize) {
    let byte = byte.min(src.len());
    let mut line = 0usize;
    let mut line_start = 0usize;
    for (i, c) in src.char_indices() {
        if i >= byte {
            break;
        }
        if c == '\n' {
            line += 1;
            line_start = i + 1;
        }
    }
    let col16: usize = src[line_start..byte].chars().map(char::len_utf16).sum();
    (line, col16)
}

/// Minimal JSON string escaping (no serde dependency in the CLI).
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// An LSP `Range` (0-based line/character) for a source span, as a JSON object.
fn lsp_range(src: &str, span: Span) -> String {
    let (sl, sc) = lsp_pos(src, span.start as usize);
    let (el, ec) = lsp_pos(src, span.end as usize);
    format!(
        "{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}}"
    )
}

/// One diagnostic as an LSP-shaped JSON object (0-based line/character range).
/// `rule` is the lint slug, or `None` for parse/compile errors.
fn json_diag(src: &str, span: Span, severity: &str, rule: Option<&str>, msg: &str) -> String {
    let rule_field = match rule {
        Some(r) => format!("\"{}\"", json_escape(r)),
        None => "null".to_string(),
    };
    format!(
        "{{\"severity\":\"{severity}\",\"rule\":{rule_field},\"message\":\"{}\",\"range\":{}}}",
        json_escape(msg),
        lsp_range(src, span)
    )
}

/// Top-level definitions of a source as an LSP `DocumentSymbol[]` JSON array:
/// functions (SymbolKind 12), structs (23) and enums (10). Empty on a parse
/// error. `range` and `selectionRange` are both the item's span (v0).
fn document_symbols_json(src: &str) -> String {
    let Ok(prog) = vela_parser::parse(src) else {
        return "[]".to_string();
    };
    let items: Vec<String> = prog
        .items
        .iter()
        .filter_map(|it| {
            let (name, kind, span) = match it {
                Item::Fn(f) => (&f.name, 12, f.span),
                Item::Struct(s) => (&s.name, 23, s.span),
                Item::Enum(e) => (&e.name, 10, e.span),
                _ => return None,
            };
            let range = lsp_range(src, span);
            Some(format!(
                "{{\"name\":\"{}\",\"kind\":{kind},\"range\":{range},\"selectionRange\":{range}}}",
                json_escape(name)
            ))
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Print a `file:line:col: error` with the source line and a caret.
fn diagnostic(path: &str, src: &str, span: Span, msg: &str) {
    eprint!("{}", diag_string(path, src, span, msg));
}

/// Build the `file:line:col: error` diagnostic (with source line + caret) as a
/// string, so callers can print or collect it.
fn diag_string(path: &str, src: &str, span: Span, msg: &str) -> String {
    let (line_no, col, line_text) = locate(src, span.start as usize);
    // A multi-line msg carries extra notes (e.g. `help: …`); the first line is
    // the error, the rest print indented after the caret.
    let (head, rest) = msg.split_once('\n').unwrap_or((msg, ""));
    let mut out = format!(
        "{path}:{line_no}:{col}: error: {head}\n  {line_text}\n  {}^\n",
        " ".repeat(col.saturating_sub(1))
    );
    for note in rest.lines() {
        out.push_str(&format!("  {note}\n"));
    }
    out
}

fn locate(src: &str, byte: usize) -> (usize, usize, &str) {
    let byte = byte.min(src.len());
    let mut line_start = 0;
    let mut line_no = 1;
    for (i, c) in src.char_indices() {
        if i >= byte {
            break;
        }
        if c == '\n' {
            line_no += 1;
            line_start = i + 1;
        }
    }
    let line_end = src[line_start..]
        .find('\n')
        .map(|o| line_start + o)
        .unwrap_or(src.len());
    let col = src[line_start..byte].chars().count() + 1;
    (line_no, col, &src[line_start..line_end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_name_version_and_deps() {
        let m = parse_manifest(
            "# my project\nname = \"hello\"\nversion = \"0.1.0\"\n\n[dependencies]\nhttp = \"1.2\"\njson = \"0.3\"\n",
        )
        .unwrap();
        assert_eq!(m.name, "hello");
        assert_eq!(m.version, "0.1.0");
        assert_eq!(
            m.dependencies,
            vec![
                ("http".to_string(), "1.2".to_string()),
                ("json".to_string(), "0.3".to_string()),
            ]
        );
    }

    #[test]
    fn missing_name_is_an_error() {
        assert!(parse_manifest("version = \"0.1.0\"\n").is_err());
    }

    #[test]
    fn lsp_positions_count_utf16_code_units() {
        // "x😀y": 'x' (1 UTF-16 unit, 1 byte), '😀' U+1F600 (2 units, 4 bytes),
        // 'y' (1 unit, 1 byte). LSP characters are UTF-16 units, so the astral
        // char must advance the column by two.
        let s = "x😀y";
        assert_eq!(offset_at(s, 0, 0), 0); // before x
        assert_eq!(offset_at(s, 0, 1), 1); // after x, before the emoji
        assert_eq!(offset_at(s, 0, 3), 5); // after the emoji (two units), before y
        assert_eq!(offset_at(s, 0, 4), 6); // after y
        assert_eq!(offset_at(s, 0, 9), s.len()); // past the end clamps

        // byte → (line, UTF-16 column) is the exact inverse at char boundaries.
        assert_eq!(lsp_pos(s, 0), (0, 0));
        assert_eq!(lsp_pos(s, 1), (0, 1));
        assert_eq!(lsp_pos(s, 5), (0, 3)); // y sits at UTF-16 column 3, not 2
        assert_eq!(lsp_pos(s, 6), (0, 4));

        // across a newline: the emoji on line 1 still counts as two units.
        let m = "a\n😀b";
        assert_eq!(lsp_pos(m, 6), (1, 2)); // b is at line 1, UTF-16 col 2
        assert_eq!(offset_at(m, 1, 2), 6); // round-trips back to b's byte
    }

    #[test]
    fn watch_change_detection() {
        use std::time::{Duration, SystemTime};
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + Duration::from_secs(1);
        // same mtime → not changed
        assert!(!changed(Some(t0), Some(t0)));
        // newer mtime → changed
        assert!(changed(Some(t0), Some(t1)));
        // first appearance (no prior mtime) → changed, so the first edit runs
        assert!(changed(None, Some(t0)));
        // file vanished → not a change; keep the last mtime and wait
        assert!(!changed(Some(t0), None));
        assert!(!changed(None, None));
    }
}
