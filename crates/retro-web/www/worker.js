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
const PERSIST_INTERVAL = 1000;
const CONTROLLER_PAK = 1;

let wasm = null;
let handle = 0;
let context = null;
let display = null;
let width = 0;
let height = 0;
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
let game = null;
let accessory = CONTROLLER_PAK;
let stored = { save: null, pak: null };
let persisted = 0;
let rumbling = false;

let queue = Promise.resolve();

addEventListener("message", ({ data }) => {
  queue = queue.then(() => handleMessage(data));
});

async function handleMessage(data) {
  if (data.type === "init") await initialize(data);
  if (data.type === "load") load(data);
  if (data.type === "accessory") changeAccessory(data.kind);
  if (data.type === "scale") display?.setMode(data.scale);
  if (data.type === "stop") stop();
}

async function initialize({ canvas, input, audio, accessory: kind, gpu, scale }) {
  accessory = kind;
  display = gpu && globalThis.navigator?.gpu ? await openDisplay(canvas) : null;
  if (display) display.onChange = () => postMessage({ type: "scale", mode: display.mode, scale: display.scale });
  display?.setMode(scale);
  if (!display) context = canvas.getContext("2d");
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
  wasm.retro_set_gpu(handle, display !== null);
  postMessage({ type: "renderer", gpu: display !== null, scales: display?.scales ?? [1] });
  postMessage({ type: "status", text: "Ready" });
}

function load({ name, rom, save, pak, rate }) {
  if (game) persist();
  const bytes = new Uint8Array(rom);
  const pointer = wasm.retro_rom(handle, bytes.length);
  new Uint8Array(wasm.memory.buffer, pointer, bytes.length).set(bytes);
  display?.reset();
  if (!wasm.retro_load(handle)) {
    postMessage({ type: "status", text: `${name} is not an N64 ROM` });
    return;
  }
  outputRate = rate;
  wasm.retro_set_output_rate(handle, rate);
  restore(save, pak);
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

async function openDisplay(canvas) {
  try {
    const { createDisplay } = await import("./gpu/display.js");
    return await createDisplay(canvas);
  } catch {
    return null;
  }
}

function restore(save, pak) {
  game = wasm.retro_game(handle).toString(16).padStart(16, "0");
  stored = { save: bytesOf(save), pak: bytesOf(pak) };
  if (stored.save) {
    transfer(stored.save);
    wasm.retro_load_save(handle);
  }
  applyAccessory();
  persisted = performance.now();
}

function applyAccessory() {
  if (accessory === CONTROLLER_PAK && stored.pak) transfer(stored.pak);
  wasm.retro_set_accessory(handle, 0, accessory);
}

function changeAccessory(kind) {
  accessory = kind;
  if (!game) return;
  persist();
  applyAccessory();
}

function bytesOf(data) {
  return data ? new Uint8Array(data).slice() : null;
}

function stop() {
  if (game) persist();
  running = false;
  postMessage({ type: "stopped" });
}

function transfer(bytes) {
  const pointer = wasm.retro_transfer(handle, bytes.length);
  new Uint8Array(wasm.memory.buffer, pointer, bytes.length).set(bytes);
}

function persist() {
  persisted = performance.now();
  const save = snapshot(wasm.retro_save(handle), wasm.retro_save_size(handle));
  const pak = snapshot(wasm.retro_pak(handle, 0), wasm.retro_pak_size(handle, 0));
  if (save && !same(save, stored.save)) {
    stored.save = save;
    postMessage({ type: "save", bytes: save.slice() });
  }
  if (pak && !same(pak, stored.pak)) {
    stored.pak = pak;
    postMessage({ type: "pak", bytes: pak.slice() });
  }
}

function snapshot(pointer, size) {
  return size ? new Uint8Array(wasm.memory.buffer, pointer, size).slice() : null;
}

function same(bytes, previous) {
  return previous?.length === bytes.length && bytes.every((byte, index) => byte === previous[index]);
}

function tick() {
  if (!running) return;
  const now = performance.now();
  due = Math.min(due + ((now - last) / 1000) * wasm.retro_field_rate(handle), MAX_DUE);
  last = now;
  for (let fields = 0; fields < MAX_FIELDS && behind(); fields += 1) {
    runField();
    draw();
  }
  if (now - stats.start >= STATS_INTERVAL) report(now);
  if (now - persisted >= PERSIST_INTERVAL) persist();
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
    width,
    height,
    gpu: display !== null,
    scale: display?.scale ?? 1,
    mode: display?.mode ?? 1,
    gpuTime: display?.gpuTime() ?? 0,
  });
  display?.adapt(now, 1000 / rate, stats.fields / seconds / rate);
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
  if (display) {
    display.consume(new Uint8Array(wasm.memory.buffer, wasm.retro_stream(handle), wasm.retro_stream_size(handle)));
  }
  const elapsed = performance.now() - start;
  stats.fields += 1;
  stats.busy += elapsed;
  stats.worst = Math.max(stats.worst, elapsed);
  due = Math.max(due - 1, 0);
  const motor = wasm.retro_rumbling(handle, 0);
  if (motor !== rumbling) {
    rumbling = motor;
    postMessage({ type: "rumble", on: motor });
  }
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
  if (display) {
    drawGpu();
    return;
  }
  wasm.retro_poll_frame(handle);
  width = wasm.retro_width(handle);
  height = wasm.retro_height(handle);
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

function drawGpu() {
  const shown = display.present();
  if (shown) {
    ({ width, height } = shown);
    stats.frames += 1;
  }
  display.readBack((executed, start, data) => {
    transfer(data);
    wasm.retro_write_back(handle, BigInt(executed), start);
  });
}
