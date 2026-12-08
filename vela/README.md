# Vela

> A small, friendly programming language on a Rust core — and **Velora**, a UI framework built in it that aims to render the same code to desktop, web, and mobile.

**Status:** Working **v0 core**. The language, bytecode compiler, VM, standard library, CLI toolchain, and a **headless** Velora UI engine (scene graph, layout, hit-testing) all run and are covered by tests. GPU/windowed, web, and mobile rendering shells are still in progress.

---

## The two things in one sentence each

- **Vela** — a language that reads like JavaScript (easy logic, plain data structures) but is statically checked, with no `null` and no exceptions (`Option`/`Result` instead). One program runs anywhere: CLI, server, and — as the targets land — web and mobile. The compiler and runtime are written in Rust.
- **Velora** — a declarative UI framework *written in Vela*. You describe widgets as plain data; the engine lays them out into draw commands. The headless engine runs today; a `wgpu` renderer consumes the same commands.

Mental model: **"Flutter's reach, with a JS-easy language, on a Rust engine."**

---

## Why

- **Easy to write** — syntax aimed at JS/TS developers. No lifetimes, no borrow checker in your face, no manual memory.
- **Safe & predictable** — no `null`, no exceptions; errors are values (`Result` + `?`/`??`). Integer arithmetic is checked (overflow is an error, never silent wraparound). A conservative static pass catches a class of mistakes before runtime.
- **Runs independently** — `vela build` produces a self-contained artifact (runtime + your bytecode); `--target bin` emits a standalone executable, `--target web` a runnable WASM bundle.
- **One codebase, every screen** — logic in Vela, UI in Velora, same source across platforms (the shared headless core is done; platform shells are landing).

---

## Getting started

```bash
cargo build
```

Run a program:

```bash
./target/debug/vela run examples/greet.vl
```

Try the toolchain:

```bash
./target/debug/vela repl            # interactive shell
./target/debug/vela check file.vl   # parse + compile, don't run
./target/debug/vela fmt -w file.vl  # format in place
./target/debug/vela lint file.vl    # style/quality lints
./target/debug/vela build file.vl   # compile to a .vlb (or --target bin|web)
```

Run the test suite:

```bash
cargo test
```

`vela help` lists every subcommand (`run`, `repl`, `build`, `check`, `watch`, `fmt`, `lint`, `tree`, `new`, `lsp`, `version`).

---

## A taste

A tiny Vela program ([`examples/greet.vl`](examples/greet.vl)):

```vela
fn greet(name) {
  "Hello, " + name + "!"
}

fn main() {
  print(greet("Vela"))
}
```

Velora's reactive core ([`examples/reactive.vl`](examples/reactive.vl)):

```vela
fn main() {
  let count = signal(0)
  let doubled = computed(|| read(count) * 2)

  // runs now, then on every change to count or doubled
  effect(|| print("count", read(count), "-> doubled", read(doubled)))

  write(count, 5)
  write(count, 10)
  print("final", read(doubled))
}
```

A Velora UI is plain data built by component helpers and turned into draw commands by the `layout` native — see [`examples/components.vl`](examples/components.vl), [`examples/velora_counter.vl`](examples/velora_counter.vl), and the other `velora_*`/widget examples.

---

## Design snapshot

| Layer | Choice | Why |
|-------|--------|-----|
| Language surface | JS/TS-like, expression-oriented, pattern matching | Low barrier, familiar |
| Safety | No `null`, no exceptions; `Option`/`Result` + `?`/`??`; checked integer math | Errors are values, no silent corruption |
| Execution | Compile to **Vela bytecode**, run on **`velavm`** (Rust) | Portable, embeddable, hot-reloadable |
| Targets | CLI & server (native) today; web (VM→WASM) and mobile (VM as native lib) in progress | "Run independently" everywhere |
| UI model | Declarative widgets + reactive signals | Easy, Solid/Flutter-like |
| Render engine | headless scene graph + layout today; `wgpu` backend consuming the same commands | One core for all platforms |

---

## Repo map

```
vela/
  README.md
  crates/                ← the Rust implementation
    vela-lexer / vela-parser / vela-ast
    vela-compiler / vela-bytecode / velavm   ← compile to bytecode, run it
    vela-types                                ← conservative static checks
    vela-std                                  ← standard library (natives)
    vela-cli                                  ← the `vela` toolchain
    vela-wasm                                 ← wasm32 build surface
    velora-engine / velora-gpu                ← headless UI engine + GPU backend
  examples/              ← runnable .vl programs (used as golden tests)
```

The quickest way in is to read and run the programs in [`examples/`](examples/).

---

## Naming

`Vela` (language) + `Velora` (framework), file extension `.vl`, bytecode `.vlb`.

## License

Licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at your option.
