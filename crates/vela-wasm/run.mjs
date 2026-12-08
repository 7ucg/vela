// Minimal JS loader for vela-wasm: instantiate the module, provide the
// `env.vela_host_print` console bridge, hand it a Vela source string, run it.
//   node crates/vela-wasm/run.mjs [file.vl]
// With no file, runs a built-in demo. Prints each `print(...)` line and exits
// with the module's status code (0 ok, 1 parse, 2 compile, 3 runtime).
import { readFileSync } from "node:fs";

const wasmPath =
  "crates/vela-wasm/target/wasm32-unknown-unknown/release/vela_wasm.wasm";
const src =
  process.argv[2] !== undefined
    ? readFileSync(process.argv[2], "utf8")
    : 'fn main() {\n  print("hallo von wasm", to_str(6 * 7))\n  print("vela runs in the browser")\n}\n';

let mem; // set after instantiation
const out = [];
const imports = {
  env: {
    vela_host_print: (ptr, len) => {
      const bytes = new Uint8Array(mem.buffer, ptr, len);
      out.push(new TextDecoder().decode(bytes));
    },
  },
};

const { instance } = await WebAssembly.instantiate(
  readFileSync(wasmPath),
  imports,
);
const { memory, vela_alloc, vela_free, vela_run } = instance.exports;
mem = memory;

const enc = new TextEncoder().encode(src);
const ptr = vela_alloc(enc.length);
new Uint8Array(mem.buffer, ptr, enc.length).set(enc);
const code = vela_run(ptr, enc.length);
vela_free(ptr, enc.length);

for (const line of out) console.log(line);
console.log(`[vela-wasm exit ${code}]`);
process.exit(code);
