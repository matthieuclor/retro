import { readFileSync } from "node:fs";
import { Worker } from "node:worker_threads";
import { jitImports } from "./www/jit.js";
import { createMemory, threadSpawner, wasiImports } from "./www/wasi.js";

const WASM = new URL("www/retro_web.wasm", import.meta.url);
const THREAD = new URL("www/thread.js", import.meta.url);
const FNV_OFFSET = 0x811c9dc5;
const FNV_PRIME = 0x01000193;

const [path, fields = "600", window = "150"] = process.argv.slice(2);
if (!path) {
  console.error("usage: node crates/retro-web/bench.mjs <rom> [fields] [window]");
  process.exit(1);
}

let wasm = null;
const module = await WebAssembly.compile(readFileSync(WASM));
const memory = createMemory();
const spawn = threadSpawner(module, memory, () => {
  const worker = new Worker(THREAD);
  worker.unref();
  return worker;
});
const instance = await WebAssembly.instantiate(module, {
  env: { memory, ...jitImports(() => wasm) },
  wasi_snapshot_preview1: wasiImports(memory),
  wasi: { "thread-spawn": spawn },
});
wasm = instance.exports;
wasm._initialize();
const handle = wasm.retro_new();
const rom = readFileSync(path);
const pointer = wasm.retro_rom(handle, rom.length);
new Uint8Array(wasm.memory.buffer, pointer, rom.length).set(rom);
if (!wasm.retro_load(handle)) {
  console.error(`${path} is not an N64 ROM`);
  process.exit(1);
}

const total = Number(fields);
const size = Number(window);
console.log(`${"field".padStart(6)} ${"ms/field".padStart(9)} ${"hash".padStart(10)}`);
const start = performance.now();
for (let first = 0; first < total; first += size) {
  const count = Math.min(size, total - first);
  const timer = performance.now();
  for (let index = 0; index < count; index += 1) wasm.retro_run_frame(handle);
  const milliseconds = (performance.now() - timer) / count;
  console.log(`${String(first + count).padStart(6)} ${milliseconds.toFixed(2).padStart(9)} ${frameHash().padStart(10)}`);
}
const seconds = (performance.now() - start) / 1000;
console.log(`total ${total} fields in ${seconds.toFixed(2)} s, ${((seconds * 1000) / total).toFixed(2)} ms/field`);

function frameHash() {
  wasm.retro_settle_frame(handle);
  const width = wasm.retro_width(handle);
  const height = wasm.retro_height(handle);
  if (!width || !height) return "0";
  const frame = wasm.retro_frame(handle);
  const pixels = new Uint8Array(wasm.memory.buffer, frame, width * height * 4);
  let hash = FNV_OFFSET;
  for (const byte of pixels) hash = Math.imul(hash ^ byte, FNV_PRIME) >>> 0;
  return hash.toString(16);
}
