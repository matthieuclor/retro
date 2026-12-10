import { threadImports } from "./wasi.js";

const port = globalThis.WorkerGlobalScope ? null : (await import("node:worker_threads")).parentPort;
let instance = null;

receive((data) => {
  if (data.module) {
    instance = new WebAssembly.Instance(data.module, threadImports(data.memory));
  } else {
    instance.exports.wasi_thread_start(data.thread, data.argument);
  }
});

function receive(handler) {
  if (port) port.on("message", handler);
  else addEventListener("message", ({ data }) => handler(data));
}
