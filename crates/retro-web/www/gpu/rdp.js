import { DRAW_SHADER, DRAW_WORDS, LOAD_SHADER, LOAD_WORDS, PASS_WORDS, SEGMENT_WORDS, TILE, TMEM_WORDS } from "./shader.js";

const RECORD_STRIDE = 256;
const RECORD_SIZE = 32;
const SLOT_BYTES = TMEM_WORDS * 4;
const STORAGE = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST;
const SNAPSHOT = 0x100;

const snapshots = (loads, draws) => {
  const marked = loads.slice();
  const count = loads.length / LOAD_WORDS;
  if (count > 0) {
    marked[(count - 1) * LOAD_WORDS] |= SNAPSHOT;
  }
  for (let draw = DRAW_WORDS - 1; draw < draws.length; draw += DRAW_WORDS) {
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
  constructor(device, rdram, hidden, tmem, { profile = false } = {}) {
    this.device = device;
    this.profile = profile && device.features.has("timestamp-query");
    this.size = rdram.byteLength;
    this.rdram = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    this.hidden = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    this.tmemBase = this.#buffer(SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC);
    this.reset(rdram, hidden, tmem);
    const entry = (buffer) => ({ visibility: GPUShaderStage.COMPUTE, buffer });
    const layout = (tmem) =>
      device.createBindGroupLayout({
        entries: [
          entry({ type: "storage" }),
          entry({ type: "storage" }),
          entry({ type: "read-only-storage" }),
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
    this.drawPipeline = pipeline("draw", DRAW_SHADER, "main");
    this.sequentialPipeline = pipeline("draw", DRAW_SHADER, "sequential_main");
    this.loadPipeline = pipeline("load", LOAD_SHADER, "load_main");
    this.inputs = { states: null, draws: null, spans: null, loads: null, bins: null, records: null, tmem: null };
    const readable = GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ;
    this.staging = {
      rdram: this.#buffer(this.size * 2, readable),
      hidden: this.#buffer(this.size * 2, readable),
      tmem: this.#buffer(SLOT_BYTES, readable),
    };
  }

  reset(rdram, hidden, tmem) {
    this.device.queue.writeBuffer(this.rdram, 0, halfwords(rdram));
    this.device.queue.writeBuffer(this.hidden, 0, Uint32Array.from(hidden));
    this.device.queue.writeBuffer(this.tmemBase, 0, Uint32Array.from(new Uint16Array(tmem.slice().buffer)));
  }

  upload(runs) {
    for (const [start, data] of runs) {
      this.device.queue.writeBuffer(this.rdram, start * 2, halfwords(data));
    }
  }

  run({ states, draws, spans, passes, loads, segments, bins }) {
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
        }
      }
    }
    this.dispatches = steps.length;
    if (steps.length === 0) {
      return;
    }
    const records = new Uint32Array((steps.length * RECORD_STRIDE) / 4);
    steps.forEach((step, index) => records.set(step.record, (index * RECORD_STRIDE) / 4));
    const slots = loads.length / LOAD_WORDS + 1;
    const changed = [
      this.#input("states", states, STORAGE),
      this.#input("draws", draws, STORAGE),
      this.#input("spans", spans, STORAGE),
      this.#input("loads", snapshots(loads, draws), STORAGE),
      this.#input("bins", bins, STORAGE),
      this.#input("records", records, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST),
      this.#reserve("tmem", slots * SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC),
    ].some(Boolean);
    if (changed || !this.groups) {
      this.groups = { draw: this.#group(this.layouts.draw), load: this.#group(this.layouts.load) };
    }
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.tmemBase, 0, this.inputs.tmem, 0, SLOT_BYTES);
    const queries = this.profile ? this.#queries(steps.length * 2) : null;
    let compute = queries ? null : encoder.beginComputePass();
    steps.forEach((step, index) => {
      if (queries) {
        compute = encoder.beginComputePass({
          timestampWrites: { querySet: queries.set, beginningOfPassWriteIndex: index * 2, endOfPassWriteIndex: index * 2 + 1 },
        });
      }
      compute.setBindGroup(0, step.load ? this.groups.load : this.groups.draw, [index * RECORD_STRIDE]);
      if (step.load) {
        compute.setPipeline(this.loadPipeline);
        compute.dispatchWorkgroups(1);
      } else {
        const [, , left, top, right, bottom, mode] = step.record;
        if (mode === 1) {
          compute.setPipeline(this.sequentialPipeline);
          compute.dispatchWorkgroups(1, bottom - top + 1);
        } else {
          compute.setPipeline(this.drawPipeline);
          compute.dispatchWorkgroups(Math.ceil((right - left + 1) / TILE), Math.ceil((bottom - top + 1) / TILE));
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
    const totals = { load: 0, draw: 0, sequential: 0 };
    if (!this.pending) {
      return totals;
    }
    const { steps, staging } = this.pending;
    this.pending = null;
    await staging.mapAsync(GPUMapMode.READ);
    const stamps = new BigUint64Array(staging.getMappedRange().slice(0, steps.length * 16));
    staging.unmap();
    steps.forEach((step, index) => {
      const kind = step.load ? "load" : step.record[6] === 1 ? "sequential" : "draw";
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

  #group(layout) {
    const { states, draws, spans, loads, bins, records, tmem } = this.inputs;
    const buffers = [this.rdram, this.hidden, states, draws, spans, records, loads, tmem, bins];
    const entries = buffers.map((buffer, binding) => ({ binding, resource: { buffer } }));
    entries[5].resource.size = RECORD_SIZE;
    return this.device.createBindGroup({ layout, entries });
  }

  async #read(staging) {
    await staging.mapAsync(GPUMapMode.READ);
    const bytes = new Uint8Array(staging.getMappedRange()).slice();
    staging.unmap();
    return bytes;
  }
}
