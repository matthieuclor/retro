import {
  DRAW_SHADER,
  DRAW_SLOT,
  DRAW_WORDS,
  EXPAND_SHADER,
  LOAD_SHADER,
  LOAD_WORDS,
  PASS_WORDS,
  SEGMENT_WORDS,
  TILE,
  TMEM_WORDS,
  upscaledShader,
} from "./shader.js";

const RECORD_STRIDE = 256;
const RECORD_SIZE = 32;
const SLOT_BYTES = TMEM_WORDS * 4;
const STORAGE = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST;
const SNAPSHOT = 0x100;
const EXPAND_LANES = 256;
export const SCALES = [1, 2, 4, 8];

const snapshots = (loads, draws) => {
  const marked = loads.slice();
  const count = loads.length / LOAD_WORDS;
  if (count > 0) {
    marked[(count - 1) * LOAD_WORDS] |= SNAPSHOT;
  }
  for (let draw = DRAW_SLOT; draw < draws.length; draw += DRAW_WORDS) {
    if (draws[draw] > 0) {
      marked[(draws[draw] - 1) * LOAD_WORDS] |= SNAPSHOT;
    }
  }
  return marked;
};

const halfwords = (data) => {
  const words = new Uint32Array(data.length >> 1);
  for (let index = 0; index < words.length; index += 1) {
    words[index] = (data[index * 2] << 8) | data[index * 2 + 1];
  }
  return words;
};

const bytes = (words) => {
  const data = new Uint8Array(words.length * 2);
  for (let index = 0; index < words.length; index += 1) {
    data[index * 2] = words[index] >> 8;
    data[index * 2 + 1] = words[index] & 0xff;
  }
  return data;
};

export class GpuRdp {
  static maxScale(device, rdramBytes) {
    const limit = Math.min(device.limits.maxStorageBufferBindingSize, device.limits.maxBufferSize);
    return SCALES.filter((scale) => rdramBytes * 2 * scale * scale <= limit).at(-1);
  }

  constructor(device, rdram, hidden, tmem, { profile = false, scale = 1 } = {}) {
    this.device = device;
    this.scale = 1;
    this.expansions = [];
    this.profile = profile && device.features.has("timestamp-query");
    this.size = rdram.byteLength;
    this.rdram = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    this.hidden = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    this.tmemBase = this.#buffer(SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC);
    const entry = (buffer) => ({ visibility: GPUShaderStage.COMPUTE, buffer });
    const layout = (tmem) =>
      device.createBindGroupLayout({
        entries: [
          entry({ type: "storage" }),
          entry({ type: "storage" }),
          entry({ type: "read-only-storage" }),
          entry({ type: "read-only-storage" }),
          entry({ type: "uniform", hasDynamicOffset: true }),
          entry({ type: "read-only-storage" }),
          entry({ type: tmem }),
          entry({ type: "read-only-storage" }),
        ].map((value, binding) => ({ binding, ...value })),
      });
    this.layouts = { draw: layout("read-only-storage"), load: layout("storage") };
    const pipeline = (kind, code, entryPoint) =>
      device.createComputePipeline({
        layout: device.createPipelineLayout({ bindGroupLayouts: [this.layouts[kind]] }),
        compute: { module: device.createShaderModule({ code }), entryPoint },
      });
    this.pipeline = pipeline;
    this.drawPipeline = pipeline("draw", DRAW_SHADER, "main");
    this.sequentialPipeline = pipeline("draw", DRAW_SHADER, "sequential_main");
    this.loadPipeline = pipeline("load", LOAD_SHADER, "load_main");
    this.layouts.expand = device.createBindGroupLayout({
      entries: [
        entry({ type: "read-only-storage" }),
        entry({ type: "read-only-storage" }),
        entry({ type: "storage" }),
        entry({ type: "uniform", hasDynamicOffset: true }),
      ].map((value, binding) => ({ binding, ...value })),
    });
    this.expandPipeline = device.createComputePipeline({
      layout: device.createPipelineLayout({ bindGroupLayouts: [this.layouts.expand] }),
      compute: { module: device.createShaderModule({ code: EXPAND_SHADER }), entryPoint: "expand_main" },
    });
    this.upscaledPipelines = new Map();
    this.inputs = { states: null, draws: null, loads: null, bins: null, records: null, tmem: null, expansions: null };
    const readable = GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ;
    this.staging = {
      rdram: this.#buffer(this.size * 2, readable),
      hidden: this.#buffer(this.size * 2, readable),
      tmem: this.#buffer(SLOT_BYTES, readable),
    };
    this.reset(rdram, hidden, tmem);
    this.setScale(scale);
  }

  setScale(scale) {
    if (!SCALES.includes(scale)) {
      throw new Error(`unsupported scale ${scale}`);
    }
    if (scale > GpuRdp.maxScale(this.device, this.size)) {
      throw new Error(`scale ${scale} needs more GPU memory than this device allows`);
    }
    if (scale === this.scale) {
      return;
    }
    this.upscaled?.destroy();
    this.upscaled = null;
    this.scale = scale;
    this.groups = null;
    this.expansions = [];
    if (scale === 1) {
      return;
    }
    this.upscaled = this.#buffer(this.size * 2 * scale * scale, STORAGE | GPUBufferUsage.COPY_SRC);
    if (!this.upscaledPipelines.has(scale)) {
      const code = upscaledShader(scale);
      this.upscaledPipelines.set(scale, {
        draw: this.pipeline("draw", code, "main"),
        sequential: this.pipeline("draw", code, "sequential_main"),
      });
    }
    this.expansions = [[0, this.size / 2]];
  }

  reset(rdram, hidden, tmem) {
    this.device.queue.writeBuffer(this.rdram, 0, halfwords(rdram));
    this.device.queue.writeBuffer(this.hidden, 0, Uint32Array.from(hidden));
    this.device.queue.writeBuffer(this.tmemBase, 0, Uint32Array.from(new Uint16Array(tmem.slice().buffer)));
    if (this.scale > 1) {
      this.expansions = [[0, this.size / 2]];
    }
  }

  upload(runs) {
    for (const [start, data] of runs) {
      this.device.queue.writeBuffer(this.rdram, start * 2, halfwords(data));
      if (this.scale > 1) {
        this.expansions.push([start / 2, data.length / 2]);
      }
    }
  }

  run({ states, draws, passes, loads, segments, bins }) {
    const steps = [];
    for (let index = 0; index < segments.length; index += SEGMENT_WORDS) {
      const [firstLoad, loadCount, firstPass, passCount] = segments.subarray(index, index + SEGMENT_WORDS);
      if (loadCount > 0) {
        steps.push({ load: true, record: [firstLoad, loadCount] });
      }
      for (let pass = firstPass; pass < firstPass + passCount; pass += 1) {
        const record = passes.subarray(pass * PASS_WORDS, (pass + 1) * PASS_WORDS);
        const [, count, left, top, right, bottom] = record;
        if (count > 0 && left <= right && top <= bottom) {
          steps.push({ load: false, record });
          if (this.scale > 1) {
            steps.push({ load: false, upscaled: true, record });
          }
        }
      }
    }
    this.dispatches = steps.length;
    if (steps.length === 0) {
      if (this.expansions.length > 0) {
        const encoder = this.device.createCommandEncoder();
        this.#expand(encoder);
        this.device.queue.submit([encoder.finish()]);
      }
      return;
    }
    const records = new Uint32Array((steps.length * RECORD_STRIDE) / 4);
    steps.forEach((step, index) => records.set(step.record, (index * RECORD_STRIDE) / 4));
    const slots = loads.length / LOAD_WORDS + 1;
    const changed = [
      this.#input("states", states, STORAGE),
      this.#input("draws", draws, STORAGE),
      this.#input("loads", snapshots(loads, draws), STORAGE),
      this.#input("bins", bins, STORAGE),
      this.#input("records", records, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST),
      this.#reserve("tmem", slots * SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC),
    ].some(Boolean);
    if (changed || !this.groups) {
      this.groups = {
        draw: this.#group(this.layouts.draw, this.rdram),
        load: this.#group(this.layouts.load, this.rdram),
        upscaled: this.upscaled ? this.#group(this.layouts.draw, this.upscaled) : null,
      };
    }
    const encoder = this.device.createCommandEncoder();
    this.#expand(encoder);
    const upscaled = this.upscaledPipelines.get(this.scale);
    const scale = this.scale;
    encoder.copyBufferToBuffer(this.tmemBase, 0, this.inputs.tmem, 0, SLOT_BYTES);
    const queries = this.profile ? this.#queries(steps.length * 2) : null;
    let compute = queries ? null : encoder.beginComputePass();
    steps.forEach((step, index) => {
      if (queries) {
        compute = encoder.beginComputePass({
          timestampWrites: { querySet: queries.set, beginningOfPassWriteIndex: index * 2, endOfPassWriteIndex: index * 2 + 1 },
        });
      }
      const group = step.load ? this.groups.load : step.upscaled ? this.groups.upscaled : this.groups.draw;
      compute.setBindGroup(0, group, [index * RECORD_STRIDE]);
      if (step.load) {
        compute.setPipeline(this.loadPipeline);
        compute.dispatchWorkgroups(1);
      } else {
        const [, , left, top, right, bottom, mode] = step.record;
        const factor = step.upscaled ? scale : 1;
        const width = (right - left + 1) * factor;
        const height = (bottom - top + 1) * factor;
        if (mode === 1) {
          compute.setPipeline(step.upscaled ? upscaled.sequential : this.sequentialPipeline);
          compute.dispatchWorkgroups(1, height);
        } else {
          compute.setPipeline(step.upscaled ? upscaled.draw : this.drawPipeline);
          compute.dispatchWorkgroups(Math.ceil(width / TILE), Math.ceil(height / TILE));
        }
      }
      if (queries) {
        compute.end();
      }
    });
    if (!queries) {
      compute.end();
    }
    if (queries) {
      encoder.resolveQuerySet(queries.set, 0, steps.length * 2, queries.resolve, 0);
      encoder.copyBufferToBuffer(queries.resolve, 0, queries.staging, 0, steps.length * 16);
      this.pending = { steps, staging: queries.staging };
    }
    encoder.copyBufferToBuffer(this.inputs.tmem, (slots - 1) * SLOT_BYTES, this.tmemBase, 0, SLOT_BYTES);
    this.device.queue.submit([encoder.finish()]);
  }

  async timings() {
    const totals = { load: 0, draw: 0, sequential: 0, upscaled: 0 };
    if (!this.pending) {
      return totals;
    }
    const { steps, staging } = this.pending;
    this.pending = null;
    await staging.mapAsync(GPUMapMode.READ);
    const stamps = new BigUint64Array(staging.getMappedRange().slice(0, steps.length * 16));
    staging.unmap();
    steps.forEach((step, index) => {
      const kind = step.load ? "load" : step.upscaled ? "upscaled" : step.record[6] === 1 ? "sequential" : "draw";
      totals[kind] += Number(stamps[index * 2 + 1] - stamps[index * 2]) / 1e6;
    });
    return totals;
  }

  #queries(count) {
    if (!this.queries || this.queries.count < count) {
      this.queries?.set.destroy();
      this.queries?.resolve.destroy();
      this.queries?.staging.destroy();
      const capacity = Math.max(count, 256);
      this.queries = {
        count: capacity,
        set: this.device.createQuerySet({ type: "timestamp", count: capacity }),
        resolve: this.device.createBuffer({ size: capacity * 8, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC }),
        staging: this.device.createBuffer({ size: capacity * 8, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ }),
      };
    }
    return this.queries;
  }

  async read() {
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.rdram, 0, this.staging.rdram, 0, this.size * 2);
    encoder.copyBufferToBuffer(this.hidden, 0, this.staging.hidden, 0, this.size * 2);
    encoder.copyBufferToBuffer(this.tmemBase, 0, this.staging.tmem, 0, SLOT_BYTES);
    this.device.queue.submit([encoder.finish()]);
    const rdram = bytes(new Uint32Array((await this.#read(this.staging.rdram)).buffer));
    const hidden = new Uint32Array((await this.#read(this.staging.hidden)).buffer);
    const tmem = new Uint32Array((await this.#read(this.staging.tmem)).buffer);
    return {
      rdram,
      hidden: Uint8Array.from(hidden),
      tmem: new Uint8Array(Uint16Array.from(tmem).buffer),
    };
  }

  async readRanges(ranges) {
    const total = ranges.reduce((sum, [start, end]) => sum + (end - start) * 2, 0);
    if (total === 0) {
      return [];
    }
    const staging = this.#buffer(total, GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ);
    const encoder = this.device.createCommandEncoder();
    let offset = 0;
    for (const [start, end] of ranges) {
      encoder.copyBufferToBuffer(this.rdram, start * 2, staging, offset, (end - start) * 2);
      offset += (end - start) * 2;
    }
    this.device.queue.submit([encoder.finish()]);
    const words = new Uint32Array((await this.#read(staging)).buffer);
    staging.destroy();
    offset = 0;
    return ranges.map(([start, end]) => {
      const count = (end - start) / 2;
      const data = bytes(words.subarray(offset, offset + count));
      offset += count;
      return [start, data];
    });
  }

  scanout() {
    return { buffer: this.upscaled ?? this.rdram, scale: this.scale, size: this.size };
  }

  nativeScanout() {
    return { buffer: this.rdram, scale: 1, size: this.size };
  }

  async readUpscaled(address, halfwords) {
    const first = Math.floor(address / 2);
    const count = Math.min(halfwords, this.size / 2 - first);
    const samples = this.scale * this.scale;
    if (this.scale === 1 || count <= 0) {
      return null;
    }
    const length = count * samples * 4;
    const staging = this.#buffer(length, GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ);
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.upscaled, first * samples * 4, staging, 0, Math.ceil(length / 4) * 4);
    this.device.queue.submit([encoder.finish()]);
    const words = new Uint32Array((await this.#read(staging)).buffer, 0, count * samples);
    staging.destroy();
    return { scale: this.scale, words };
  }

  #expand(encoder) {
    const ranges = this.expansions.filter(([, count]) => count > 0);
    this.expansions = [];
    if (this.scale === 1 || ranges.length === 0) {
      return;
    }
    const records = new Uint32Array((ranges.length * RECORD_STRIDE) / 4);
    ranges.forEach(([first, count], index) => records.set([first, count, this.scale * this.scale, 0], (index * RECORD_STRIDE) / 4));
    this.#input("expansions", records, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST);
    const group = this.device.createBindGroup({
      layout: this.layouts.expand,
      entries: [this.rdram, this.hidden, this.upscaled, this.inputs.expansions].map((buffer, binding) => ({
        binding,
        resource: binding === 3 ? { buffer, size: 16 } : { buffer },
      })),
    });
    const compute = encoder.beginComputePass();
    compute.setPipeline(this.expandPipeline);
    ranges.forEach(([, count], index) => {
      compute.setBindGroup(0, group, [index * RECORD_STRIDE]);
      compute.dispatchWorkgroups(Math.ceil(count / EXPAND_LANES));
    });
    compute.end();
  }

  #buffer(size, usage) {
    return this.device.createBuffer({ size: Math.max(16, Math.ceil(size / 16) * 16), usage });
  }

  #reserve(name, size, usage) {
    const current = this.inputs[name];
    if (current && current.size >= size) {
      return false;
    }
    current?.destroy();
    this.inputs[name] = this.#buffer(Math.max(size * 2, 256), usage);
    return true;
  }

  #input(name, data, usage) {
    const replaced = this.#reserve(name, data.byteLength, usage);
    if (data.byteLength > 0) {
      this.device.queue.writeBuffer(this.inputs[name], 0, data);
    }
    return replaced;
  }

  #group(layout, memory) {
    const { states, draws, loads, bins, records, tmem } = this.inputs;
    const buffers = [memory, this.hidden, states, draws, records, loads, tmem, bins];
    const entries = buffers.map((buffer, binding) => ({ binding, resource: { buffer } }));
    entries[4].resource.size = RECORD_SIZE;
    return this.device.createBindGroup({ layout, entries });
  }

  async #read(staging) {
    await staging.mapAsync(GPUMapMode.READ);
    const bytes = new Uint8Array(staging.getMappedRange()).slice();
    staging.unmap();
    return bytes;
  }
}
