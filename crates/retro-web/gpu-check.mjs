import { readFile } from "node:fs/promises";
import { basename } from "node:path";
import { create, globals } from "webgpu";

Object.assign(globalThis, globals);
const { GpuRdp } = await import("./www/gpu/rdp.js");
const { DRAW_WORDS, LOAD_WORDS, SPAN_WORDS, STATE_WORDS } = await import("./www/gpu/shader.js");

const MAGIC = "N64GPU03";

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

async function check(device, path) {
  const reader = new Reader(new Uint8Array(await readFile(path)));
  if (new TextDecoder().decode(reader.bytes.subarray(0, 8)) !== MAGIC) {
    throw new Error(`${path}: not a GPU check file`);
  }
  reader.offset = 8;
  const rdram = reader.block().slice();
  const hidden = reader.block().slice();
  const tmem = reader.block().slice();
  const renderer = new GpuRdp(device, rdram, hidden, tmem, { profile });
  const timings = { load: 0, draw: 0, sequential: 0 };
  let batches = 0;
  let draws = 0;
  let copies = 0;
  let loads = 0;
  let matching = 0;
  let failure = null;
  let gpuTime = 0;
  let dispatches = 0;
  let pixels = 0;
  let steady = 0;
  while (!reader.done) {
    const uploads = reader.runs();
    const batch = {
      states: reader.words(),
      draws: reader.words(),
      spans: reader.words(),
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
      const rows = batch.draws[draw + 3];
      const offset = batch.draws[draw + 4];
      for (let row = 0; row < rows; row += 1) {
        const span = (offset + row) * SPAN_WORDS;
        if (batch.spans[span]) {
          pixels += Math.abs(batch.spans[span + 1] - batch.spans[span + 2]) + 1;
        }
      }
    }
    for (let draw = 0; draw < batch.draws.length; draw += DRAW_WORDS) {
      copies += ((batch.states[batch.draws[draw] * STATE_WORDS + 1] >>> 20) & 3) === 2 ? 1 : 0;
    }
  }
  return { name: basename(path, ".gpu"), batches, draws, copies, loads, matching, failure, gpuTime, dispatches, timings, pixels, steady };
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
const device = await adapter.requestDevice({
  requiredFeatures: profile ? ["timestamp-query"] : [],
});
let failed = false;
for (const path of paths) {
  const result = await check(device, path);
  failed ||= result.matching !== result.batches;
  console.log(
    `${result.name.padEnd(20)} ${String(result.matching).padStart(3)}/${String(result.batches).padEnd(3)} ` +
      `${String(result.draws).padStart(6)} draws ${String(result.copies).padStart(6)} copies ${String(result.loads).padStart(6)} loads ${(result.gpuTime / result.batches).toFixed(1).padStart(7)} ms/batch ${(result.dispatches / result.batches).toFixed(0).padStart(5)} dispatches` +
      ` ${(result.pixels / result.batches / 1000).toFixed(0)}k px` + (profile ? ` load ${(result.timings.load / result.batches).toFixed(2)} draw ${(result.timings.draw / result.batches).toFixed(2)} sequential ${(result.timings.sequential / result.batches).toFixed(2)}` : "") +
      (repeat > 0 ? ` steady ${(result.steady / result.batches).toFixed(2)} ms` : "") +
      (result.failure ? `  ${result.failure}` : ""),
  );
}
device.destroy();
process.exit(failed ? 1 : 0);
