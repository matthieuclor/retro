import { Ring } from "./ring.js";

class RetroAudio extends AudioWorkletProcessor {
  constructor({ processorOptions }) {
    super();
    this.ring = new Ring(processorOptions);
  }

  process(_inputs, [[left, right]]) {
    this.ring.read(left, right);
    return true;
  }
}

registerProcessor("retro-audio", RetroAudio);
