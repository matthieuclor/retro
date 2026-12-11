import { createRing } from "./ring.js";

const RING_FRAMES = 8192;
const INPUT_BYTES = Int32Array.BYTES_PER_ELEMENT + 4 * Float32Array.BYTES_PER_ELEMENT;

const BUTTONS = {
  KeyX: 0, KeyC: 2, KeyQ: 4, KeyE: 5, KeyZ: 6, Enter: 9,
  KeyT: 12, KeyG: 13, KeyF: 14, KeyH: 15,
};
const AXES = {
  ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [1, -1], ArrowDown: [1, 1],
  KeyJ: [2, -1], KeyL: [2, 1], KeyI: [3, -1], KeyK: [3, 1],
};

const RUMBLE_PULSE = 200;

const status = document.getElementById("status");
const metrics = document.getElementById("metrics");
const held = new Set();
let rumbling = false;
let pulsed = 0;

if (crossOriginIsolated) {
  start();
} else {
  status.textContent = "Serve this page with bin/serve: shared memory needs cross-origin isolation";
}

function start() {
  const input = new SharedArrayBuffer(INPUT_BYTES);
  const pressed = new Int32Array(input, 0, 1);
  const axes = new Float32Array(input, Int32Array.BYTES_PER_ELEMENT, 4);
  const ring = createRing(RING_FRAMES);
  const canvas = document.getElementById("screen").transferControlToOffscreen();
  const worker = new Worker(new URL("worker.js", import.meta.url), { type: "module" });
  worker.onmessage = ({ data }) => {
    if (data.type === "status") status.textContent = data.text;
    if (data.type === "stats") showStats(data);
    if (data.type === "rumble") rumble(data.on);
  };
  worker.postMessage({ type: "init", canvas, input, audio: ring }, [canvas]);

  addEventListener("keydown", (event) => {
    if (event.code in BUTTONS || event.code in AXES) {
      held.add(event.code);
      event.preventDefault();
    }
  });
  addEventListener("keyup", (event) => held.delete(event.code));
  addEventListener("blur", () => held.clear());

  document.getElementById("accessory").addEventListener("change", (event) => {
    worker.postMessage({ type: "accessory", kind: Number(event.target.value) });
  });

  let audio = null;
  document.getElementById("rom").addEventListener("change", async (event) => {
    const file = event.target.files[0];
    if (!file) return;
    audio ??= await startAudio(ring);
    await audio.resume();
    const rom = await file.arrayBuffer();
    worker.postMessage({ type: "load", name: file.name, rom, rate: audio.sampleRate }, [rom]);
  });

  const poll = () => {
    writeInput(pressed, axes);
    pulse();
    requestAnimationFrame(poll);
  };
  poll();
}

function gamepad() {
  return navigator.getGamepads().find((pad) => pad?.mapping === "standard");
}

function rumble(on) {
  rumbling = on;
  pulsed = 0;
  if (!on) gamepad()?.vibrationActuator?.reset();
}

function pulse() {
  const now = performance.now();
  if (!rumbling || now - pulsed < RUMBLE_PULSE / 2) return;
  pulsed = now;
  gamepad()?.vibrationActuator?.playEffect("dual-rumble", {
    duration: RUMBLE_PULSE,
    strongMagnitude: 1,
    weakMagnitude: 0.5,
  });
}

function showStats(stats) {
  const rows = [
    ["Speed", `${(stats.speed * 100).toFixed(0)} %`, stats.speed < 0.98],
    ["Fields/s", stats.fieldsPerSecond.toFixed(1), false],
    ["Field time", `${stats.average.toFixed(1)} ms`, stats.average > stats.budget],
    ["Worst field", `${stats.worst.toFixed(1)} ms`, stats.worst > stats.budget],
    ["Budget", `${stats.budget.toFixed(1)} ms`, false],
    ["Frames/s", stats.framesPerSecond.toFixed(1), false],
    ["Audio buffer", `${stats.audio.toFixed(0)} ms`, stats.clock === "audio" && stats.audio < 20],
    ["Audio gaps/s", stats.gapsPerSecond.toFixed(0), stats.clock === "audio" && stats.gapsPerSecond > 0],
    ["Pacing", stats.clock, false],
    ["Resolution", `${stats.width}x${stats.height}`, false],
  ];
  metrics.replaceChildren(
    ...rows.flatMap(([label, value, warning]) => {
      const term = document.createElement("dt");
      term.textContent = label;
      const detail = document.createElement("dd");
      detail.textContent = value;
      detail.classList.toggle("warning", warning);
      return [term, detail];
    }),
  );
}

async function startAudio(ring) {
  const audio = new AudioContext();
  await audio.audioWorklet.addModule(new URL("audio.js", import.meta.url));
  const node = new AudioWorkletNode(audio, "retro-audio", {
    numberOfInputs: 0,
    outputChannelCount: [2],
    processorOptions: ring,
  });
  node.connect(audio.destination);
  return audio;
}

function writeInput(pressed, axes) {
  let buttons = 0;
  const values = [0, 0, 0, 0];
  for (const code of held) {
    if (code in BUTTONS) buttons |= 1 << BUTTONS[code];
    if (code in AXES) values[AXES[code][0]] += AXES[code][1];
  }
  const pad = gamepad();
  if (pad) {
    pad.buttons.forEach((button, index) => {
      if (button.pressed) buttons |= 1 << index;
    });
    pad.axes.slice(0, 4).forEach((value, index) => {
      values[index] += value;
    });
  }
  Atomics.store(pressed, 0, buttons);
  axes.set(values);
}
