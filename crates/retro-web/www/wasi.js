const INITIAL_PAGES = 1024;
const MAXIMUM_PAGES = 16384;
const SUCCESS = 0;
const UNSUPPORTED = 52;
const NANOSECONDS = 1e6;

export function createMemory() {
  return new WebAssembly.Memory({ initial: INITIAL_PAGES, maximum: MAXIMUM_PAGES, shared: true });
}

export function wasiImports(memory) {
  const view = () => new DataView(memory.buffer);
  const calls = {
    environ_sizes_get(count, size) {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return SUCCESS;
    },
    environ_get: () => SUCCESS,
    clock_time_get(_id, _precision, time) {
      view().setBigUint64(time, BigInt(Math.round(performance.now() * NANOSECONDS)), true);
      return SUCCESS;
    },
    fd_write(_descriptor, vectors, count, written) {
      const decoder = new TextDecoder();
      let text = "";
      let total = 0;
      for (let index = 0; index < count; index += 1) {
        const pointer = view().getUint32(vectors + index * 8, true);
        const length = view().getUint32(vectors + index * 8 + 4, true);
        text += decoder.decode(new Uint8Array(memory.buffer, pointer, length).slice());
        total += length;
      }
      console.error(text);
      view().setUint32(written, total, true);
      return SUCCESS;
    },
    proc_exit(code) {
      throw new Error(`exited with ${code}`);
    },
    sched_yield: () => SUCCESS,
  };
  return new Proxy(calls, { get: (target, name) => target[name] ?? (() => UNSUPPORTED) });
}

export function threadImports(memory) {
  return {
    env: new Proxy({ memory }, { get: (target, name) => target[name] ?? (() => 0) }),
    wasi_snapshot_preview1: wasiImports(memory),
    wasi: { "thread-spawn": () => -1 },
  };
}

export function threadSpawner(module, memory, createWorker) {
  const prepare = () => {
    const worker = createWorker();
    worker.postMessage({ module, memory });
    return worker;
  };
  let ready = prepare();
  let next = 1;
  return (argument) => {
    const thread = next;
    next += 1;
    ready.postMessage({ thread, argument });
    ready = prepare();
    return thread;
  };
}
