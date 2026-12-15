import { LOAD_WORDS, PASS_WORDS, RDP_SHADER, SEGMENT_WORDS, TILE, TMEM_WORDS } from "./shader.js";

const RECORD_STRIDE = 256;
const RECORD_SIZE = 32;
const SLOT_BYTES = TMEM_WORDS * 4;
const STORAGE = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST;

export class GpuRdp {
  constructor(device, rdram, hidden, tmem) {
    this.device = device;
    this.size = rdram.byteLength;
    this.rdram = this.#buffer(this.size, STORAGE | GPUBufferUsage.COPY_SRC);
    this.hidden = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    this.tmemBase = this.#buffer(SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC);
    device.queue.writeBuffer(this.rdram, 0, rdram);
    device.queue.writeBuffer(this.hidden, 0, Uint32Array.from(hidden));
    device.queue.writeBuffer(this.tmemBase, 0, Uint32Array.from(new Uint16Array(tmem.slice().buffer)));
    const entry = (buffer) => ({ visibility: GPUShaderStage.COMPUTE, buffer });
    this.layout = device.createBindGroupLayout({
      entries: [
        entry({ type: "storage" }),
        entry({ type: "storage" }),
        entry({ type: "read-only-storage" }),
        entry({ type: "read-only-storage" }),
        entry({ type: "read-only-storage" }),
        entry({ type: "uniform", hasDynamicOffset: true }),
        entry({ type: "read-only-storage" }),
        entry({ type: "storage" }),
        entry({ type: "read-only-storage" }),
      ].map((value, binding) => ({ binding, ...value })),
    });
    const layout = device.createPipelineLayout({ bindGroupLayouts: [this.layout] });
    const module = device.createShaderModule({ code: RDP_SHADER });
    this.drawPipeline = device.createComputePipeline({ layout, compute: { module, entryPoint: "main" } });
    this.loadPipeline = device.createComputePipeline({ layout, compute: { module, entryPoint: "load_main" } });
    this.sequentialPipeline = device.createComputePipeline({ layout, compute: { module, entryPoint: "sequential_main" } });
    this.inputs = { states: null, draws: null, spans: null, loads: null, bins: null, records: null, tmem: null };
    const readable = GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ;
    this.staging = {
      rdram: this.#buffer(this.size, readable),
      hidden: this.#buffer(this.size * 2, readable),
      tmem: this.#buffer(SLOT_BYTES, readable),
    };
  }

  upload(runs) {
    for (const [start, data] of runs) {
      this.device.queue.writeBuffer(this.rdram, start, data);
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
      this.#input("loads", loads, STORAGE),
      this.#input("bins", bins, STORAGE),
      this.#input("records", records, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST),
      this.#reserve("tmem", slots * SLOT_BYTES, STORAGE | GPUBufferUsage.COPY_SRC),
    ].some(Boolean);
    if (changed || !this.group) {
      this.group = this.#group();
    }
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.tmemBase, 0, this.inputs.tmem, 0, SLOT_BYTES);
    const compute = encoder.beginComputePass();
    steps.forEach((step, index) => {
      compute.setBindGroup(0, this.group, [index * RECORD_STRIDE]);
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
    });
    compute.end();
    encoder.copyBufferToBuffer(this.inputs.tmem, (slots - 1) * SLOT_BYTES, this.tmemBase, 0, SLOT_BYTES);
    this.device.queue.submit([encoder.finish()]);
  }

  async read() {
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.rdram, 0, this.staging.rdram, 0, this.size);
    encoder.copyBufferToBuffer(this.hidden, 0, this.staging.hidden, 0, this.size * 2);
    encoder.copyBufferToBuffer(this.tmemBase, 0, this.staging.tmem, 0, SLOT_BYTES);
    this.device.queue.submit([encoder.finish()]);
    const rdram = await this.#read(this.staging.rdram);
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

  #group() {
    const { states, draws, spans, loads, bins, records, tmem } = this.inputs;
    const buffers = [this.rdram, this.hidden, states, draws, spans, records, loads, tmem, bins];
    const entries = buffers.map((buffer, binding) => ({ binding, resource: { buffer } }));
    entries[5].resource.size = RECORD_SIZE;
    return this.device.createBindGroup({ layout: this.layout, entries });
  }

  async #read(staging) {
    await staging.mapAsync(GPUMapMode.READ);
    const bytes = new Uint8Array(staging.getMappedRange()).slice();
    staging.unmap();
    return bytes;
  }
}
