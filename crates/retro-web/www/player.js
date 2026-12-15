import { createRing } from "./ring.js";

const RING_FRAMES = 8192;
const INPUT_BYTES = Int32Array.BYTES_PER_ELEMENT + 4 * Float32Array.BYTES_PER_ELEMENT;
const RUMBLE_PULSE = 200;

export const ACCESSORIES = { NONE: 0, CONTROLLER_PAK: 1, RUMBLE_PAK: 2 };

export const SCALE_AUTO = "auto";

export const CONTROLS = {
  a: { button: 0 },
  b: { button: 2 },
  z: { button: 6 },
  l: { button: 4 },
  r: { button: 5 },
  start: { button: 9 },
  dpadUp: { button: 12 },
  dpadDown: { button: 13 },
  dpadLeft: { button: 14 },
  dpadRight: { button: 15 },
  stickLeft: { axis: 0, direction: -1 },
  stickRight: { axis: 0, direction: 1 },
  stickUp: { axis: 1, direction: -1 },
  stickDown: { axis: 1, direction: 1 },
  cLeft: { axis: 2, direction: -1 },
  cRight: { axis: 2, direction: 1 },
  cUp: { axis: 3, direction: -1 },
  cDown: { axis: 3, direction: 1 },
};

export const DEFAULT_BINDINGS = {
  a: "KeyX", b: "KeyC", z: "KeyZ", l: "KeyQ", r: "KeyE", start: "Enter",
  dpadUp: "KeyT", dpadDown: "KeyG", dpadLeft: "KeyF", dpadRight: "KeyH",
  stickLeft: "ArrowLeft", stickRight: "ArrowRight", stickUp: "ArrowUp", stickDown: "ArrowDown",
  cLeft: "KeyJ", cRight: "KeyL", cUp: "KeyI", cDown: "KeyK",
};

export function keymap(bindings) {
  const keys = { buttons: {}, axes: {} };
  for (const [control, code] of Object.entries(bindings)) {
    const target = CONTROLS[control];
    if (!target || !code) continue;
    if ("button" in target) keys.buttons[code] = target.button;
    else keys.axes[code] = [target.axis, target.direction];
  }
  return keys;
}

export const DEFAULT_KEYS = keymap(DEFAULT_BINDINGS);

export function supported() {
  return globalThis.crossOriginIsolated === true;
}

export function createPlayer({
  canvas,
  keys: initialKeys = DEFAULT_KEYS,
  accessory = ACCESSORIES.CONTROLLER_PAK,
  gpu = true,
  scale = SCALE_AUTO,
  onStatus = () => {},
  onRenderer = () => {},
  onScale = () => {},
  onStats = () => {},
  onSave = () => {},
  onPak = () => {},
}) {
  if (!supported()) throw new Error("retro-web needs a cross-origin isolated page");

  const input = new SharedArrayBuffer(INPUT_BYTES);
  const pressed = new Int32Array(input, 0, 1);
  const axes = new Float32Array(input, Int32Array.BYTES_PER_ELEMENT, 4);
  const ring = createRing(RING_FRAMES);
  const held = new Set();
  let keys = initialKeys;
  const offscreen = canvas.transferControlToOffscreen();
  const worker = new Worker(new URL("worker.js", import.meta.url), { type: "module" });
  let audio = null;
  let frame = 0;
  let rumbling = false;
  let pulsed = 0;
  let stopping = null;

  worker.onmessage = ({ data }) => {
    if (data.type === "status") onStatus(data.text);
    if (data.type === "renderer") onRenderer({ gpu: data.gpu, scales: data.scales });
    if (data.type === "scale") onScale({ mode: data.mode, scale: data.scale });
    if (data.type === "stats") onStats(data);
    if (data.type === "rumble") rumble(data.on);
    if (data.type === "save") onSave(data.bytes);
    if (data.type === "pak") onPak(data.bytes);
    if (data.type === "stopped") stopping?.();
  };
  worker.postMessage({ type: "init", canvas: offscreen, input, audio: ring, accessory, gpu, scale }, [offscreen]);

  const keydown = (event) => {
    if (event.code in keys.buttons || event.code in keys.axes) {
      held.add(event.code);
      event.preventDefault();
    }
  };
  const keyup = (event) => held.delete(event.code);
  const blur = () => held.clear();
  addEventListener("keydown", keydown);
  addEventListener("keyup", keyup);
  addEventListener("blur", blur);

  const poll = () => {
    writeInput();
    pulse();
    frame = requestAnimationFrame(poll);
  };
  poll();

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

  function writeInput() {
    let buttons = 0;
    const values = [0, 0, 0, 0];
    for (const code of held) {
      if (code in keys.buttons) buttons |= 1 << keys.buttons[code];
      if (code in keys.axes) values[keys.axes[code][0]] += keys.axes[code][1];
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

  async function startAudio() {
    const context = new AudioContext();
    await context.audioWorklet.addModule(new URL("audio.js", import.meta.url));
    const node = new AudioWorkletNode(context, "retro-audio", {
      numberOfInputs: 0,
      outputChannelCount: [2],
      processorOptions: ring,
    });
    node.connect(context.destination);
    return context;
  }

  return {
    async load(rom, { name = "", save = null, pak = null } = {}) {
      audio ??= await startAudio();
      await audio.resume();
      const bytes = rom instanceof ArrayBuffer ? rom : await new Response(rom).arrayBuffer();
      worker.postMessage({ type: "load", name, rom: bytes, save, pak, rate: audio.sampleRate }, [bytes]);
    },
    setKeys(next) {
      keys = next;
      held.clear();
    },
    setAccessory(kind) {
      worker.postMessage({ type: "accessory", kind });
    },
    setScale(value) {
      worker.postMessage({ type: "scale", scale: value });
    },
    async stop() {
      const stopped = new Promise((resolve) => {
        stopping = resolve;
      });
      worker.postMessage({ type: "stop" });
      await stopped;
      worker.terminate();
      cancelAnimationFrame(frame);
      removeEventListener("keydown", keydown);
      removeEventListener("keyup", keyup);
      removeEventListener("blur", blur);
      rumble(false);
      await audio?.close();
    },
  };
}
