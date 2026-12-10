const READ = 0;
const WRITE = 1;
const STARVED = 2;

export function createRing(frames) {
  return {
    samples: new SharedArrayBuffer(frames * 2 * Float32Array.BYTES_PER_ELEMENT),
    indices: new SharedArrayBuffer(3 * Int32Array.BYTES_PER_ELEMENT),
  };
}

export class Ring {
  constructor({ samples, indices }) {
    this.samples = new Float32Array(samples);
    this.indices = new Int32Array(indices);
    this.capacity = this.samples.length / 2;
  }

  buffered() {
    const read = Atomics.load(this.indices, READ);
    const write = Atomics.load(this.indices, WRITE);
    return (write - read + this.capacity) % this.capacity;
  }

  starved() {
    return Atomics.load(this.indices, STARVED);
  }

  write(interleaved) {
    const frames = Math.min(interleaved.length / 2, this.capacity - 1 - this.buffered());
    const start = Atomics.load(this.indices, WRITE);
    const first = Math.min(frames, this.capacity - start);
    this.samples.set(interleaved.subarray(0, first * 2), start * 2);
    this.samples.set(interleaved.subarray(first * 2, frames * 2), 0);
    Atomics.store(this.indices, WRITE, (start + frames) % this.capacity);
  }

  read(left, right) {
    const frames = Math.min(left.length, this.buffered());
    const start = Atomics.load(this.indices, READ);
    for (let frame = 0; frame < frames; frame += 1) {
      const index = ((start + frame) % this.capacity) * 2;
      left[frame] = this.samples[index];
      right[frame] = this.samples[index + 1];
    }
    left.fill(0, frames);
    right.fill(0, frames);
    if (frames < left.length) Atomics.add(this.indices, STARVED, 1);
    Atomics.store(this.indices, READ, (start + frames) % this.capacity);
  }
}
