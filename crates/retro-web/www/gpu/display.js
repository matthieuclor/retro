import { GpuRdp, SCALES } from "./rdp.js";
import { TMEM_WORDS } from "./shader.js";
import { records } from "./stream.js";
import { GpuVi } from "./vi.js";

const RDRAM_BYTES = 8 * 1024 * 1024;
const CLEAN = 4;
const RAISE = 0.5;
const LOWER = 0.9;
const STRAINED = 0.6;
const SLOWED = 0.95;
const STEADY = 0.98;
const HOLD = 30000;
const SETTLE = 2000;
const WARMUP = 750;

export const AUTO = "auto";

const clean = () => new Uint8Array(RDRAM_BYTES / 2).fill(CLEAN);

function merge(ranges, size) {
  const sorted = ranges
    .map(([start, end]) => [start & ~1, Math.min((end + 1) & ~1, size)])
    .filter(([start, end]) => start < end)
    .sort((left, right) => left[0] - right[0]);
  const merged = [];
  for (const [start, end] of sorted) {
    const last = merged.at(-1);
    if (last && start <= last[1]) {
      last[1] = Math.max(last[1], end);
    } else {
      merged.push([start, end]);
    }
  }
  return merged;
}

export async function createDisplay(canvas) {
  const adapter = await navigator.gpu?.requestAdapter({ powerPreference: "high-performance" });
  if (!adapter) {
    return null;
  }
  const device = await adapter.requestDevice({
    requiredLimits: {
      maxStorageBufferBindingSize: adapter.limits.maxStorageBufferBindingSize,
      maxBufferSize: adapter.limits.maxBufferSize,
    },
  });
  const context = canvas.getContext("webgpu");
  if (!context) {
    device.destroy();
    return null;
  }
  const format = navigator.gpu.getPreferredCanvasFormat();
  context.configure({ device, format, alphaMode: "opaque" });
  return new Display(device, context, format);
}

class Display {
  constructor(device, context, format) {
    this.device = device;
    this.context = context;
    this.scales = SCALES.filter((scale) => scale <= GpuRdp.maxScale(device, RDRAM_BYTES));
    this.renderer = new GpuRdp(device, new Uint8Array(RDRAM_BYTES), clean(), new Uint8Array(TMEM_WORDS * 2));
    this.vi = new GpuVi(device, format);
    this.mode = AUTO;
    this.changed = 0;
    this.onChange = () => {};
    this.reset();
  }

  get scale() {
    return this.renderer.scale;
  }

  reset() {
    this.renderer.reset(new Uint8Array(RDRAM_BYTES), clean(), new Uint8Array(TMEM_WORDS * 2));
    this.packets = 0;
    this.holds = new Map();
    this.writes = [];
    this.reading = false;
    this.generation = (this.generation ?? 0) + 1;
    this.scan = null;
    this.busy = 0;
    this.samples = 0;
    this.done = 0;
  }

  setMode(mode) {
    this.mode = mode === AUTO ? AUTO : this.scales.filter((scale) => scale <= Number(mode)).at(-1) ?? 1;
    if (this.mode !== AUTO) {
      this.#apply(this.mode, performance.now());
    }
    this.onChange();
  }

  consume(bytes) {
    for (const record of records(bytes)) {
      if (record.field) {
        if (record.field[0] > 0) {
          this.scan = record.field;
        }
        continue;
      }
      this.renderer.upload(record.uploads);
      this.renderer.run(record.batch);
      this.packets += 1;
      for (let index = 0; index < record.writes.length; index += 2) {
        this.writes.push([record.writes[index], record.writes[index + 1]]);
      }
    }
  }

  present() {
    const started = performance.now();
    const scan = this.scan;
    if (scan) {
      const canvas = this.context.canvas;
      const [width, height] = [scan[0] * this.scale, scan[1] * this.scale];
      if (canvas.width !== width || canvas.height !== height) {
        canvas.width = width;
        canvas.height = height;
      }
      const encoder = this.device.createCommandEncoder();
      this.vi.render(encoder, this.context.getCurrentTexture().createView(), this.renderer.scanout(), scan);
      this.device.queue.submit([encoder.finish()]);
    }
    const generation = this.generation;
    this.device.queue.onSubmittedWorkDone().then(() => {
      if (generation !== this.generation) return;
      const now = performance.now();
      this.busy += now - Math.max(started, this.done);
      this.done = now;
      this.samples += 1;
    });
    return scan ? { width: scan[0], height: scan[1] } : null;
  }

  readBack(apply) {
    if (this.reading || this.writes.length === 0) {
      return;
    }
    const ranges = merge(this.writes, RDRAM_BYTES);
    this.writes = [];
    this.reading = true;
    const executed = this.packets;
    const generation = this.generation;
    this.renderer.readRanges(ranges).then((runs) => {
      if (generation !== this.generation) return;
      this.reading = false;
      for (const [start, data] of runs) {
        apply(executed, start, data);
      }
    });
  }

  gpuTime() {
    return this.samples ? this.busy / this.samples : 0;
  }

  adapt(now, budget, speed) {
    const average = this.gpuTime();
    this.busy = 0;
    this.samples = 0;
    if (this.mode !== AUTO || average === 0 || now - this.changed < WARMUP) {
      return;
    }
    const index = this.scales.indexOf(this.scale);
    const slowed = average > budget * LOWER || (speed < SLOWED && average > budget * STRAINED);
    if (slowed && index > 0) {
      const hold = this.holds.get(this.scale);
      const length = hold ? hold.length * 2 : HOLD;
      this.holds.set(this.scale, { until: now + length, length });
      this.#apply(this.scales[index - 1], now);
      this.onChange();
      return;
    }
    const next = this.scales[index + 1];
    const held = (this.holds.get(next)?.until ?? 0) > now;
    if (next && !held && now - this.changed >= SETTLE && average < budget * RAISE && speed >= STEADY) {
      this.#apply(next, now);
      this.onChange();
    }
  }

  #apply(scale, now) {
    if (scale !== this.scale) {
      this.renderer.setScale(scale);
      this.changed = now;
    }
  }
}
