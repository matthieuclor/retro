import { jitImports } from "./jit.js";
import { Ring } from "./ring.js";
import { createMemory, threadSpawner, wasiImports } from "./wasi.js";

const WASM = new URL("retro_web.wasm", import.meta.url);
const THREAD = new URL("thread.js", import.meta.url);
const AUDIO_TARGET = 0.08;
const SILENT_FIELDS = 30;
const MAX_FIELDS = 4;
const MAX_DUE = 2;
const TICK = 4;
const STATS_INTERVAL = 500;

let wasm = null;
let handle = 0;
let context = null;
let image = null;
let pressed = null;
let axes = null;
let ring = null;
let outputRate = 0;
let silent = SILENT_FIELDS;
let due = 0;
let last = 0;
let running = false;
let stats = freshStats(0);

addEventListener("message", async ({ data }) => {
  if (data.type === "init") await initialize(data);
  if (data.type === "load") load(data);
});

async function initialize({ canvas, input, audio }) {
  context = canvas.getContext("2d");
  pressed = new Int32Array(input, 0, 1);
  axes = new Float32Array(input, Int32Array.BYTES_PER_ELEMENT, 4);
  ring = new Ring(audio);
  const module = await WebAssembly.compileStreaming(fetch(WASM));
  const memory = createMemory();
  const spawn = threadSpawner(module, memory, () => new Worker(THREAD, { type: "module" }));
  const instance = await WebAssembly.instantiate(module, {
    env: { memory, ...jitImports(() => wasm) },
    wasi_snapshot_preview1: wasiImports(memory),
    wasi: { "thread-spawn": spawn },
  });
  wasm = instance.exports;
  wasm._initialize();
  handle = wasm.retro_new();
  postMessage({ type: "status", text: "Choose a ROM" });
}

function load({ name, rom, rate }) {
  const bytes = new Uint8Array(rom);
  const pointer = wasm.retro_rom(handle, bytes.length);
  new Uint8Array(wasm.memory.buffer, pointer, bytes.length).set(bytes);
  if (!wasm.retro_load(handle)) {
    postMessage({ type: "status", text: `${name} is not an N64 ROM` });
    return;
  }
  outputRate = rate;
  wasm.retro_set_output_rate(handle, rate);
  silent = SILENT_FIELDS;
  due = 0;
  postMessage({ type: "status", text: name });
  if (!running) {
    running = true;
    last = performance.now();
    stats = freshStats(last);
    tick();
  }
}

function tick() {
  const now = performance.now();
  due = Math.min(due + ((now - last) / 1000) * wasm.retro_field_rate(handle), MAX_DUE);
  last = now;
  for (let fields = 0; fields < MAX_FIELDS && behind(); fields += 1) {
    runField();
    draw();
  }
  if (now - stats.start >= STATS_INTERVAL) report(now);
  setTimeout(tick, TICK);
}

function freshStats(start) {
  return { start, fields: 0, frames: 0, busy: 0, worst: 0, starved: ring?.starved() ?? 0 };
}

function report(now) {
  const seconds = (now - stats.start) / 1000;
  const rate = wasm.retro_field_rate(handle);
  const starved = ring.starved();
  postMessage({
    type: "stats",
    fieldsPerSecond: stats.fields / seconds,
    speed: stats.fields / seconds / rate,
    average: stats.fields ? stats.busy / stats.fields : 0,
    worst: stats.worst,
    budget: 1000 / rate,
    framesPerSecond: stats.frames / seconds,
    audio: (ring.buffered() / outputRate) * 1000,
    gapsPerSecond: (starved - stats.starved) / seconds,
    clock: silent < SILENT_FIELDS ? "audio" : "time",
    width: wasm.retro_width(handle),
    height: wasm.retro_height(handle),
  });
  stats = freshStats(now);
}

function behind() {
  if (silent < SILENT_FIELDS) return ring.buffered() / outputRate < AUDIO_TARGET;
  return due >= 1;
}

function runField() {
  const start = performance.now();
  wasm.retro_input(handle, 0, Atomics.load(pressed, 0), ...axes);
  wasm.retro_run_frame(handle);
  const elapsed = performance.now() - start;
  stats.fields += 1;
  stats.busy += elapsed;
  stats.worst = Math.max(stats.worst, elapsed);
  due = Math.max(due - 1, 0);
  const frames = wasm.retro_audio_frames(handle);
  if (!frames) {
    silent += 1;
    return;
  }
  silent = 0;
  const pointer = wasm.retro_audio(handle);
  ring.write(new Float32Array(wasm.memory.buffer, pointer, frames * 2));
}

function draw() {
  wasm.retro_poll_frame(handle);
  const width = wasm.retro_width(handle);
  const height = wasm.retro_height(handle);
  if (!width || !height) return;
  if (context.canvas.width !== width || context.canvas.height !== height) {
    context.canvas.width = width;
    context.canvas.height = height;
  }
  stats.frames += 1;
  const pointer = wasm.retro_frame(handle);
  if (image?.width !== width || image?.height !== height) image = new ImageData(width, height);
  image.data.set(new Uint8Array(wasm.memory.buffer, pointer, width * height * 4));
  context.putImageData(image, 0, 0);
}
