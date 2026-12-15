import { PASS_WORDS, RDP_SHADER, TILE } from "./shader.js";

const PASS_STRIDE = 256;
const STORAGE = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST;

export class GpuRdp {
  constructor(device, rdram, hidden) {
    this.device = device;
    this.size = rdram.byteLength;
    this.rdram = this.#buffer(this.size, STORAGE | GPUBufferUsage.COPY_SRC);
    this.hidden = this.#buffer(this.size * 2, STORAGE | GPUBufferUsage.COPY_SRC);
    device.queue.writeBuffer(this.rdram, 0, rdram);
    device.queue.writeBuffer(this.hidden, 0, Uint32Array.from(hidden));
    const storage = (type) => ({ visibility: GPUShaderStage.COMPUTE, buffer: { type } });
    this.layout = device.createBindGroupLayout({
      entries: [
        storage("storage"),
        storage("storage"),
        storage("read-only-storage"),
        storage("read-only-storage"),
        storage("read-only-storage"),
        { visibility: GPUShaderStage.COMPUTE, buffer: { type: "uniform", hasDynamicOffset: true } },
      ].map((entry, binding) => ({ binding, ...entry })),
    });
    this.pipeline = device.createComputePipeline({
      layout: device.createPipelineLayout({ bindGroupLayouts: [this.layout] }),
      compute: { module: device.createShaderModule({ code: RDP_SHADER }), entryPoint: "main" },
    });
    this.inputs = { states: null, draws: null, spans: null, passes: null };
    const readable = GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ;
    this.staging = { rdram: this.#buffer(this.size, readable), hidden: this.#buffer(this.size * 2, readable) };
  }

  upload(runs) {
    for (const [start, data] of runs) {
      this.device.queue.writeBuffer(this.rdram, start, data);
    }
  }

  run({ states, draws, spans, passes }) {
    const count = passes.length / PASS_WORDS;
    if (count === 0) {
      return;
    }
    const uniforms = new Uint32Array((count * PASS_STRIDE) / 4);
    for (let pass = 0; pass < count; pass += 1) {
      uniforms.set(passes.subarray(pass * PASS_WORDS, (pass + 1) * PASS_WORDS), (pass * PASS_STRIDE) / 4);
    }
    const changed = [
      this.#input("states", states, STORAGE),
      this.#input("draws", draws, STORAGE),
      this.#input("spans", spans, STORAGE),
      this.#input("passes", uniforms, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST),
    ].some(Boolean);
    if (changed || !this.group) {
      this.group = this.#group();
    }
    const encoder = this.device.createCommandEncoder();
    const compute = encoder.beginComputePass();
    compute.setPipeline(this.pipeline);
    for (let pass = 0; pass < count; pass += 1) {
      const [, draws, left, top, right, bottom] = passes.subarray(pass * PASS_WORDS, (pass + 1) * PASS_WORDS);
      if (draws === 0 || left > right || top > bottom) {
        continue;
      }
      compute.setBindGroup(0, this.group, [pass * PASS_STRIDE]);
      compute.dispatchWorkgroups(Math.ceil((right - left + 1) / TILE), Math.ceil((bottom - top + 1) / TILE));
    }
    compute.end();
    this.device.queue.submit([encoder.finish()]);
  }

  async read() {
    const encoder = this.device.createCommandEncoder();
    encoder.copyBufferToBuffer(this.rdram, 0, this.staging.rdram, 0, this.size);
    encoder.copyBufferToBuffer(this.hidden, 0, this.staging.hidden, 0, this.size * 2);
    this.device.queue.submit([encoder.finish()]);
    const rdram = await this.#read(this.staging.rdram);
    const hidden = new Uint32Array((await this.#read(this.staging.hidden)).buffer);
    return { rdram, hidden: Uint8Array.from(hidden) };
  }

  #buffer(size, usage) {
    return this.device.createBuffer({ size: Math.max(16, Math.ceil(size / 16) * 16), usage });
  }

  #input(name, data, usage) {
    const current = this.inputs[name];
    let replaced = false;
    if (!current || current.size < data.byteLength) {
      current?.destroy();
      this.inputs[name] = this.#buffer(Math.max(data.byteLength * 2, 256), usage);
      replaced = true;
    }
    if (data.byteLength > 0) {
      this.device.queue.writeBuffer(this.inputs[name], 0, data);
    }
    return replaced;
  }

  #group() {
    const buffers = [this.rdram, this.hidden, this.inputs.states, this.inputs.draws, this.inputs.spans];
    const entries = buffers.map((buffer, binding) => ({ binding, resource: { buffer } }));
    entries.push({ binding: 5, resource: { buffer: this.inputs.passes, size: 32 } });
    return this.device.createBindGroup({ layout: this.layout, entries });
  }

  async #read(staging) {
    await staging.mapAsync(GPUMapMode.READ);
    const bytes = new Uint8Array(staging.getMappedRange()).slice();
    staging.unmap();
    return bytes;
  }
}
