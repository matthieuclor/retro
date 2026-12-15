import { createRing } from "./ring.js";

const RING_FRAMES = 8192;
const INPUT_BYTES = Int32Array.BYTES_PER_ELEMENT + 4 * Float32Array.BYTES_PER_ELEMENT;
const RUMBLE_PULSE = 200;

export const ACCESSORIES = { NONE: 0, CONTROLLER_PAK: 1, RUMBLE_PAK: 2 };

export const DEFAULT_KEYS = {
  buttons: {
    KeyX: 0, KeyC: 2, KeyQ: 4, KeyE: 5, KeyZ: 6, Enter: 9,
    KeyT: 12, KeyG: 13, KeyF: 14, KeyH: 15,
  },
  axes: {
    ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [1, -1], ArrowDown: [1, 1],
    KeyJ: [2, -1], KeyL: [2, 1], KeyI: [3, -1], KeyK: [3, 1],
  },
};

export function supported() {
  return globalThis.crossOriginIsolated === true;
}

export function createPlayer({
  canvas,
  keys = DEFAULT_KEYS,
  accessory = ACCESSORIES.CONTROLLER_PAK,
  onStatus = () => {},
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
  const offscreen = canvas.transferControlToOffscreen();
  const worker = new Worker(new URL("worker.js", import.meta.url), { type: "module" });
  let audio = null;
  let frame = 0;
  let rumbling = false;
  let pulsed = 0;
  let stopping = null;

  worker.onmessage = ({ data }) => {
    if (data.type === "status") onStatus(data.text);
    if (data.type === "stats") onStats(data);
    if (data.type === "rumble") rumble(data.on);
    if (data.type === "save") onSave(data.bytes);
    if (data.type === "pak") onPak(data.bytes);
    if (data.type === "stopped") stopping?.();
  };
  worker.postMessage({ type: "init", canvas: offscreen, input, audio: ring, accessory }, [offscreen]);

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
    setAccessory(kind) {
      worker.postMessage({ type: "accessory", kind });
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
