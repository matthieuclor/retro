import { mkdir, readFile, writeFile } from "node:fs/promises";
import { basename, join } from "node:path";
import { crc32, deflateSync } from "node:zlib";
import { create, globals } from "webgpu";

Object.assign(globalThis, globals);
const { GpuRdp } = await import("./www/gpu/rdp.js");
const { GpuVi } = await import("./www/gpu/vi.js");
const { DRAW_WORDS, LOAD_WORDS, STATE_WORDS } = await import("./www/gpu/shader.js");
const { records } = await import("./www/gpu/stream.js");

const MAGIC = "N64GPU05";
const FIELD_RECORD = 1;

class Reader {
  constructor(bytes) {
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.offset = 0;
  }

  get done() {
    return this.offset >= this.bytes.byteLength;
  }

  u32() {
    const value = this.view.getUint32(this.offset, true);
    this.offset += 4;
    return value;
  }

  block() {
    const length = this.u32();
    const block = this.bytes.subarray(this.offset, this.offset + length);
    this.offset += length;
    return block;
  }

  words() {
    const length = this.u32();
    const words = new Uint32Array(this.bytes.slice(this.offset, this.offset + length * 4).buffer);
    this.offset += length * 4;
    return words;
  }

  runs() {
    return Array.from({ length: this.u32() }, () => [this.u32(), this.block()]);
  }
}

function fnv(bytes) {
  let hash = 0x811c9dc5;
  for (let index = 0; index < bytes.length; index += 1) {
    hash = Math.imul(hash ^ bytes[index], 0x01000193) >>> 0;
  }
  return hash;
}

function apply(target, runs) {
  for (const [start, data] of runs) {
    target.set(data, start);
  }
}

function firstDifference(actual, expected) {
  for (let index = 0; index < expected.length; index += 1) {
    if (actual[index] !== expected[index]) {
      return index;
    }
  }
  return -1;
}

function png(width, height, rgb) {
  const chunk = (type, data) => {
    const header = Buffer.alloc(8);
    header.writeUInt32BE(data.length, 0);
    header.write(type, 4, "ascii");
    const tail = Buffer.alloc(4);
    tail.writeUInt32BE(crc32(Buffer.concat([header.subarray(4), data])), 0);
    return Buffer.concat([header, data, tail]);
  };
  const info = Buffer.alloc(13);
  info.writeUInt32BE(width, 0);
  info.writeUInt32BE(height, 4);
  info[8] = 8;
  info[9] = 2;
  const raw = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y += 1) {
    rgb.copy(raw, y * (width * 3 + 1) + 1, y * width * 3, (y + 1) * width * 3);
  }
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  return Buffer.concat([signature, chunk("IHDR", info), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

async function scanout(device, vi, memory, scan) {
  const width = scan[0] * memory.scale;
  const height = scan[1] * memory.scale;
  const texture = device.createTexture({
    size: [width, height],
    format: "rgba8unorm",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
  });
  const row = Math.ceil((width * 4) / 256) * 256;
  const staging = device.createBuffer({ size: row * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
  const encoder = device.createCommandEncoder();
  vi.render(encoder, texture.createView(), memory, scan);
  encoder.copyTextureToBuffer({ texture }, { buffer: staging, bytesPerRow: row }, [width, height]);
  device.queue.submit([encoder.finish()]);
  await staging.mapAsync(GPUMapMode.READ);
  const mapped = new Uint8Array(staging.getMappedRange());
  const pixels = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    pixels.set(mapped.subarray(y * row, y * row + width * 4), y * width * 4);
  }
  staging.unmap();
  staging.destroy();
  texture.destroy();
  return { width, height, pixels };
}

async function dump(device, vi, renderer, scan, name) {
  await mkdir(dumps, { recursive: true });
  for (const [label, memory] of [["native", renderer.nativeScanout()], [`x${renderer.scale}`, renderer.scanout()]]) {
    if (label === "x1") continue;
    const { width, height, pixels } = await scanout(device, vi, memory, scan);
    const rgb = Buffer.alloc(width * height * 3);
    for (let index = 0; index < width * height; index += 1) {
      rgb[index * 3] = pixels[index * 4];
      rgb[index * 3 + 1] = pixels[index * 4 + 1];
      rgb[index * 3 + 2] = pixels[index * 4 + 2];
    }
    await writeFile(join(dumps, `${name}-${label}.png`), png(width, height, rgb));
  }
}

async function check(device, path) {
  const reader = new Reader(new Uint8Array(await readFile(path)));
  if (new TextDecoder().decode(reader.bytes.subarray(0, 8)) !== MAGIC) {
    throw new Error(`${path}: not a GPU check file`);
  }
  reader.offset = 8;
  const rdram = reader.block().slice();
  const hidden = reader.block().slice();
  const tmem = reader.block().slice();
  const renderer = new GpuRdp(device, rdram, hidden, tmem, { profile, scale });
  const vi = new GpuVi(device, "rgba8unorm");
  const timings = { load: 0, draw: 0, sequential: 0, upscaled: 0 };
  let last = null;
  let fields = 0;
  let fieldsMatching = 0;
  let batches = 0;
  let draws = 0;
  let copies = 0;
  let loads = 0;
  let matching = 0;
  let failure = null;
  let gpuTime = 0;
  let dispatches = 0;
  let steady = 0;
  while (!reader.done) {
    if (reader.u32() === FIELD_RECORD) {
      const scan = new Uint32Array(Array.from({ length: 9 }, () => reader.u32()));
      const expected = reader.u32();
      if (scan[0] > 0) {
        const { pixels } = await scanout(device, vi, renderer.nativeScanout(), scan);
        fields += 1;
        fieldsMatching += fnv(pixels) === expected ? 1 : 0;
        last = scan;
      }
      continue;
    }
    const uploads = reader.runs();
    const batch = {
      states: reader.words(),
      draws: reader.words(),
      passes: reader.words(),
      loads: reader.words(),
      segments: reader.words(),
      bins: reader.words(),
    };
    const expectedRdram = reader.runs();
    const expectedHidden = reader.runs();
    const rdramHash = reader.u32();
    const hiddenHash = reader.u32();
    const expectedTmem = reader.block();
    apply(rdram, uploads);
    apply(rdram, expectedRdram);
    apply(hidden, expectedHidden);
    if (fnv(rdram) !== rdramHash || fnv(hidden) !== hiddenHash) {
      throw new Error(`${path}: check file inconsistent at batch ${batches}`);
    }
    const started = performance.now();
    device.pushErrorScope("validation");
    renderer.upload(uploads);
    renderer.run(batch);
    await device.queue.onSubmittedWorkDone();
    gpuTime += performance.now() - started;
    dispatches += renderer.dispatches ?? 0;
    const error = await device.popErrorScope();
    if (error) {
      throw new Error(`${path}: batch ${batches}: ${error.message}`);
    }
    const result = await renderer.read();
    const first = await renderer.timings();
    if (repeat > 0) {
      const begun = performance.now();
      for (let round = 0; round < repeat; round += 1) {
        renderer.run(batch);
      }
      await device.queue.onSubmittedWorkDone();
      steady += (performance.now() - begun) / repeat;
      for (const [kind, value] of Object.entries(await renderer.timings())) {
        timings[kind] += value;
      }
    } else {
      for (const [kind, value] of Object.entries(first)) {
        timings[kind] += value;
      }
    }
    const rdramAt = firstDifference(result.rdram, rdram);
    const hiddenAt = firstDifference(result.hidden, hidden);
    const tmemAt = firstDifference(result.tmem, expectedTmem);
    if (repeat > 0) {
      renderer.reset(rdram, hidden, expectedTmem);
    }
    if (rdramAt < 0 && hiddenAt < 0 && tmemAt < 0) {
      matching += 1;
    } else if (!failure) {
      failure = `batch ${batches}: rdram ${rdramAt} hidden ${hiddenAt} tmem ${tmemAt}`;
    }
    batches += 1;
    draws += batch.draws.length / DRAW_WORDS;
    loads += batch.loads.length / LOAD_WORDS;
    for (let draw = 0; draw < batch.draws.length; draw += DRAW_WORDS) {
      copies += ((batch.states[batch.draws[draw] * STATE_WORDS + 1] >>> 20) & 3) === 2 ? 1 : 0;
    }
  }
  if (dumps && last) {
    await dump(device, vi, renderer, last, basename(path, ".gpu"));
  }
  return { name: basename(path, ".gpu"), batches, draws, copies, loads, matching, failure, gpuTime, dispatches, timings, steady, fields, fieldsMatching };
}

async function checkStream(device, path) {
  const reader = new Reader(new Uint8Array(await readFile(path)));
  reader.offset = 8;
  const rdram = reader.block().slice();
  const hidden = reader.block().slice();
  const tmem = reader.block().slice();
  const expected = [];
  while (!reader.done) {
    if (reader.u32() === FIELD_RECORD) {
      expected.push({ scan: Array.from({ length: 9 }, () => reader.u32()), hash: reader.u32() });
      continue;
    }
    reader.runs();
    for (let index = 0; index < 6; index += 1) reader.words();
    reader.runs();
    reader.runs();
    reader.u32();
    reader.u32();
    reader.block();
  }
  const renderer = new GpuRdp(device, rdram, hidden, tmem, { scale });
  const vi = new GpuVi(device, "rgba8unorm");
  const stream = new Uint8Array(await readFile(path.replace(/\.gpu$/, ".stream")));
  let packets = 0;
  let uploaded = 0;
  let written = 0;
  let fields = 0;
  let visible = 0;
  let matching = 0;
  let failure = null;
  for (const record of records(stream)) {
    if (record.field) {
      const { scan, hash } = expected[fields] ?? { scan: [], hash: -1 };
      if (record.field.some((word, index) => word !== scan[index]) && !failure) {
        failure = `field ${fields}: scan differs`;
      }
      if (record.field[0] > 0) {
        const { pixels } = await scanout(device, vi, renderer.nativeScanout(), record.field);
        visible += 1;
        if (fnv(pixels) === hash) {
          matching += 1;
        } else if (!failure) {
          failure = `field ${fields}: pixels differ`;
        }
      }
      fields += 1;
      continue;
    }
    device.pushErrorScope("validation");
    renderer.upload(record.uploads);
    renderer.run(record.batch);
    const error = await device.popErrorScope();
    if (error) {
      throw new Error(`${path}: packet ${packets}: ${error.message}`);
    }
    packets += 1;
    uploaded += record.uploads.reduce((total, [, data]) => total + data.length, 0);
    for (let index = 0; index < record.writes.length; index += 2) {
      written += record.writes[index + 1] - record.writes[index];
    }
  }
  if (fields !== expected.length && !failure) {
    failure = `${fields} fields instead of ${expected.length}`;
  }
  return { name: basename(path, ".gpu"), packets, fields, visible, matching, failure, uploaded, written };
}

const paths = process.argv.slice(2);
if (paths.length === 0) {
  console.error("usage: node gpu-check.mjs <check file>...");
  process.exit(2);
}
const gpu = create([]);
const adapter = await gpu.requestAdapter();
const profile = process.env.PROFILE === "1";
const repeat = Number(process.env.REPEAT ?? 0);
const scale = Number(process.env.SCALE ?? 1);
const dumps = process.env.DUMP;
const device = await adapter.requestDevice({
  requiredFeatures: profile ? ["timestamp-query"] : [],
  requiredLimits: {
    maxStorageBufferBindingSize: adapter.limits.maxStorageBufferBindingSize,
    maxBufferSize: adapter.limits.maxBufferSize,
  },
});
let failed = false;
for (const path of process.env.STREAM === "1" ? paths : []) {
  const result = await checkStream(device, path);
  failed ||= result.matching !== result.visible || result.failure !== null;
  const perField = (bytes) => `${(bytes / result.fields / 1024).toFixed(0).padStart(5)} KB`;
  console.log(
    `${result.name.padEnd(20)} ${String(result.matching).padStart(3)}/${String(result.visible).padEnd(3)} fields ${String(result.packets).padStart(4)} packets upload ${perField(result.uploaded)} written ${perField(result.written)} per field` +
      (result.failure ? `  ${result.failure}` : ""),
  );
}
for (const path of process.env.STREAM === "1" ? [] : paths) {
  const result = await check(device, path);
  failed ||= result.matching !== result.batches || result.fieldsMatching !== result.fields;
  console.log(
    `${result.name.padEnd(20)} ${String(result.matching).padStart(3)}/${String(result.batches).padEnd(3)} ` +
      `${String(result.fieldsMatching).padStart(3)}/${String(result.fields).padEnd(3)} fields ${String(result.draws).padStart(6)} draws ${String(result.copies).padStart(6)} copies ${String(result.loads).padStart(6)} loads ${(result.gpuTime / result.batches).toFixed(1).padStart(7)} ms/batch ${(result.dispatches / result.batches).toFixed(0).padStart(5)} dispatches` +
      (profile ? ` load ${(result.timings.load / result.batches).toFixed(2)} draw ${(result.timings.draw / result.batches).toFixed(2)} sequential ${(result.timings.sequential / result.batches).toFixed(2)}` + (scale > 1 ? ` upscaled ${(result.timings.upscaled / result.batches).toFixed(2)}` : "") : "") +
      (repeat > 0 ? ` steady ${(result.steady / result.batches).toFixed(2)} ms` : "") +
      (result.failure ? `  ${result.failure}` : ""),
  );
}
device.destroy();
process.exit(failed ? 1 : 0);
