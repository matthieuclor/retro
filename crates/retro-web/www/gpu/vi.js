const UNIFORM_BYTES = 48;

const viShader = (shift) => /* wgsl */ `
const SHIFT: u32 = ${shift}u;
const SCALE: u32 = ${1 << shift}u;
const SAMPLES: u32 = ${1 << (2 * shift)}u;

struct Scan {
  width: u32,
  height: u32,
  bytes: u32,
  origin: u32,
  line: u32,
  x_offset: u32,
  x_step: u32,
  y_offset: u32,
  y_step: u32,
  size: u32,
  pad0: u32,
  pad1: u32,
}

@group(0) @binding(0) var<storage, read> memory: array<u32>;
@group(0) @binding(1) var<uniform> scan: Scan;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
  let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
  return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn byte_at(address: u32, sample: u32) -> u32 {
  let wrapped = address % scan.size;
  let word = memory[(wrapped >> 1u) * SAMPLES + sample];
  return select(word >> 8u, word, (wrapped & 1u) != 0u) & 0xFFu;
}

fn expand(value: u32) -> u32 {
  return (value << 3u) | (value >> 2u);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
  let x = scan.x_offset * SCALE + u32(position.x) * scan.x_step;
  let y = scan.y_offset * SCALE + u32(position.y) * scan.y_step;
  let column = x >> (10u + SHIFT);
  let row = y >> (10u + SHIFT);
  let sample = (((y >> 10u) & (SCALE - 1u)) << SHIFT) | ((x >> 10u) & (SCALE - 1u));
  let address = scan.origin + (row * scan.line + column) * scan.bytes;
  var color: vec3<u32>;
  if (scan.bytes == 4u) {
    color = vec3<u32>(byte_at(address, sample), byte_at(address + 1u, sample), byte_at(address + 2u, sample));
  } else {
    let word = (byte_at(address, sample) << 8u) | byte_at(address + 1u, sample);
    color = vec3<u32>(expand((word >> 11u) & 0x1Fu), expand((word >> 6u) & 0x1Fu), expand((word >> 1u) & 0x1Fu));
  }
  return vec4<f32>(vec3<f32>(color) / 255.0, 1.0);
}
`;

export class GpuVi {
  constructor(device, format) {
    this.device = device;
    this.format = format;
    this.uniform = device.createBuffer({ size: UNIFORM_BYTES, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    this.layout = device.createBindGroupLayout({
      entries: [
        { binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
        { binding: 1, visibility: GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } },
      ],
    });
    this.pipelines = new Map();
    this.groups = new WeakMap();
  }

  render(encoder, view, { buffer, scale, size }, scan) {
    const words = new Uint32Array(UNIFORM_BYTES / 4);
    words.set(scan.subarray(0, 9));
    words[9] = size;
    this.device.queue.writeBuffer(this.uniform, 0, words);
    const pass = encoder.beginRenderPass({
      colorAttachments: [{ view, loadOp: "clear", storeOp: "store", clearValue: { r: 0, g: 0, b: 0, a: 1 } }],
    });
    pass.setPipeline(this.#pipeline(scale));
    pass.setBindGroup(0, this.#group(buffer));
    pass.draw(3);
    pass.end();
  }

  #pipeline(scale) {
    if (!this.pipelines.has(scale)) {
      const module = this.device.createShaderModule({ code: viShader(Math.log2(scale)) });
      this.pipelines.set(
        scale,
        this.device.createRenderPipeline({
          layout: this.device.createPipelineLayout({ bindGroupLayouts: [this.layout] }),
          vertex: { module, entryPoint: "vertex" },
          fragment: { module, entryPoint: "fragment", targets: [{ format: this.format }] },
          primitive: { topology: "triangle-list" },
        }),
      );
    }
    return this.pipelines.get(scale);
  }

  #group(buffer) {
    if (!this.groups.has(buffer)) {
      this.groups.set(
        buffer,
        this.device.createBindGroup({
          layout: this.layout,
          entries: [
            { binding: 0, resource: { buffer } },
            { binding: 1, resource: { buffer: this.uniform } },
          ],
        }),
      );
    }
    return this.groups.get(buffer);
  }
}
