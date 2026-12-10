const WASM = new URL("../../../target/wasm32-unknown-unknown/release/retro_web.wasm", import.meta.url);
const FIELD_RATE = 60 / 1.001;
const MAX_FIELDS = 3;
const AUDIO_LEAD = 0.05;
const AUDIO_LATENCY = 0.3;
const RUNNING = 0;
const HALTED = 2;

const BUTTONS = {
  KeyX: 0, KeyC: 2, KeyQ: 4, KeyE: 5, KeyZ: 6, Enter: 9,
  KeyT: 12, KeyG: 13, KeyF: 14, KeyH: 15,
};
const AXES = {
  ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [1, -1], ArrowDown: [1, 1],
  KeyJ: [2, -1], KeyL: [2, 1], KeyI: [3, -1], KeyK: [3, 1],
};

const canvas = document.getElementById("screen");
const context = canvas.getContext("2d");
const status = document.getElementById("status");
const held = new Set();

const { instance } = await WebAssembly.instantiateStreaming(fetch(WASM), {});
const wasm = instance.exports;
const handle = wasm.retro_new();

let audio = null;
let nextSound = 0;
let due = 0;
let last = 0;
let running = false;

addEventListener("keydown", (event) => {
  if (event.code in BUTTONS || event.code in AXES) {
    held.add(event.code);
    event.preventDefault();
  }
});
addEventListener("keyup", (event) => held.delete(event.code));
addEventListener("blur", () => held.clear());

document.getElementById("rom").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  const bytes = new Uint8Array(await file.arrayBuffer());
  const pointer = wasm.retro_rom(handle, bytes.length);
  new Uint8Array(wasm.memory.buffer, pointer, bytes.length).set(bytes);
  if (!wasm.retro_load(handle)) {
    status.textContent = `${file.name} is not an N64 ROM`;
    return;
  }
  audio ??= new AudioContext();
  await audio.resume();
  nextSound = 0;
  status.textContent = file.name;
  if (!running) {
    running = true;
    last = performance.now();
    requestAnimationFrame(tick);
  }
});

function tick(now) {
  due = Math.min(due + ((now - last) / 1000) * FIELD_RATE, MAX_FIELDS);
  last = now;
  sendInput();
  let result = RUNNING;
  while (due >= 1 && result === RUNNING) {
    due -= 1;
    result = wasm.retro_run_frame(handle);
    playSound();
  }
  draw();
  if (result === HALTED) {
    const pc = wasm.retro_halted_at(handle) >>> 0;
    status.textContent = `Stopped on an unimplemented instruction at ${pc.toString(16).toUpperCase().padStart(8, "0")}`;
  }
  requestAnimationFrame(tick);
}

function sendInput() {
  let pressed = 0;
  const axes = [0, 0, 0, 0];
  for (const code of held) {
    if (code in BUTTONS) pressed |= 1 << BUTTONS[code];
    if (code in AXES) axes[AXES[code][0]] += AXES[code][1];
  }
  const pad = navigator.getGamepads().find((gamepad) => gamepad?.mapping === "standard");
  if (pad) {
    pad.buttons.forEach((button, index) => {
      if (button.pressed) pressed |= 1 << index;
    });
    pad.axes.slice(0, 4).forEach((value, index) => {
      axes[index] += value;
    });
  }
  wasm.retro_input(handle, 0, pressed, ...axes);
}

function draw() {
  const width = wasm.retro_width(handle);
  const height = wasm.retro_height(handle);
  if (!width || !height) return;
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const pointer = wasm.retro_frame(handle);
  const pixels = new Uint8ClampedArray(wasm.memory.buffer, pointer, width * height * 4);
  context.putImageData(new ImageData(pixels, width, height), 0, 0);
}

function playSound() {
  const frames = wasm.retro_audio_frames(handle);
  const rate = wasm.retro_audio_rate(handle);
  if (!frames || rate < 8000 || rate > 96000) return;
  const start = Math.max(nextSound, audio.currentTime + AUDIO_LEAD);
  if (start > audio.currentTime + AUDIO_LATENCY) return;
  const pointer = wasm.retro_audio(handle);
  const samples = new Float32Array(wasm.memory.buffer, pointer, frames * 2);
  const buffer = audio.createBuffer(2, frames, rate);
  buffer.copyToChannel(samples.subarray(0, frames), 0);
  buffer.copyToChannel(samples.subarray(frames), 1);
  const source = audio.createBufferSource();
  source.buffer = buffer;
  source.connect(audio.destination);
  source.start(start);
  nextSound = start + buffer.duration;
}
