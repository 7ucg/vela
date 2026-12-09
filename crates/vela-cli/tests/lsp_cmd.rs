//! `vela lsp` speaks JSON-RPC over stdio with `Content-Length` framing: it
//! answers `initialize`, publishes lint diagnostics on `didOpen`, and quits on
//! `exit`. We drive it end to end through a child process.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// Frame a JSON body the way LSP wants it.
fn frame(body: &serde_json::Value) -> String {
    let s = body.to_string();
    format!("Content-Length: {}\r\n\r\n{}", s.len(), s)
}

#[test]
fn lsp_initializes_and_publishes_diagnostics() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vela"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn vela lsp");

    // A source with a self-binding lint (`let x = x`).
    let src = "fn main() {\n  let x = 1\n  let x = x\n  print(x)\n}\n";
    let mut input = String::new();
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "initialized", "params": {}
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": "file:///m.vl", "text": src } }
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": "file:///m.vl" } }
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 4, "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": "file:///m.vl" },
            "position": { "line": 0, "character": 4 }
        }
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 5, "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": "file:///m.vl" },
            "position": { "line": 4, "character": 0 }
        }
    })));
    // Definition of `main`: cursor on the fn name (line 0, within `main`).
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 6, "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": "file:///m.vl" },
            "position": { "line": 0, "character": 4 }
        }
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "shutdown"
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "exit"
    })));

    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();

    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());

    // initialize result with the (incremental) sync capability
    assert!(
        out.contains("\"id\":1") && out.contains("\"textDocumentSync\":2"),
        "missing initialize result:\n{out}"
    );
    // publishDiagnostics carrying the self-binding warning for our uri
    assert!(
        out.contains("textDocument/publishDiagnostics"),
        "no publishDiagnostics:\n{out}"
    );
    assert!(out.contains("file:///m.vl"), "wrong uri:\n{out}");
    assert!(out.contains("\"rule\":\"self-binding\""), "no lint:\n{out}");
    // documentSymbol reply (id 3): the `main` function, SymbolKind 12
    assert!(
        out.contains("\"id\":3")
            && out.contains("\"name\":\"main\"")
            && out.contains("\"kind\":12"),
        "no documentSymbol result:\n{out}"
    );
    // hover reply (id 4): the `main` signature as markdown
    assert!(
        out.contains("\"id\":4") && out.contains("fn main()"),
        "no hover result:\n{out}"
    );
    // completion reply (id 5): `main` offered as a function (kind 3)
    assert!(
        out.contains("\"id\":5")
            && out.contains("\"label\":\"main\"")
            && out.contains("\"kind\":3"),
        "no completion result:\n{out}"
    );
    // definition reply (id 6): a Location for our uri resolving `main` to line 0
    assert!(
        out.contains("\"id\":6")
            && out.contains("\"uri\":\"file:///m.vl\"")
            && out.contains("\"start\":{\"line\":0"),
        "no definition result:\n{out}"
    );
    // shutdown reply
    assert!(out.contains("\"id\":2"), "no shutdown reply:\n{out}");
    // framing present
    assert!(out.contains("Content-Length:"), "unframed:\n{out}");
}

/// Incremental sync (textDocumentSync: 2): a `didChange` with a `range` edits the
/// stored text in place. Open a clean file, then replace the `1` in `let x = 1`
/// with `x` to form a self-binding — the republished diagnostics must carry it,
/// which can only happen if the ranged edit was applied to the right span.
#[test]
fn lsp_incremental_didchange_applies_ranged_edit() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vela"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn vela lsp");

    // clean on open: `let x = 1` (no self-binding)
    let src = "fn main() {\n  let x = 1\n  print(x)\n}\n";
    let mut input = String::new();
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": "file:///m.vl", "text": src } }
    })));
    // replace the `1` at line 1, chars 10..11 with `x` → `let x = x`
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": "file:///m.vl" },
            "contentChanges": [{
                "range": {
                    "start": { "line": 1, "character": 10 },
                    "end": { "line": 1, "character": 11 }
                },
                "text": "x"
            }]
        }
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "shutdown"
    })));
    input.push_str(&frame(&serde_json::json!({
        "jsonrpc": "2.0", "method": "exit"
    })));

    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success());

    // the ranged edit turned `1` into `x`, so re-linting finds the self-binding
    assert!(
        out.contains("\"rule\":\"self-binding\""),
        "incremental edit not applied (no self-binding after edit):\n{out}"
    );
}
