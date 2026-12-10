export function jitImports(exports) {
  const free = [];
  return {
    jit_compile(pointer, length) {
      const { memory, __indirect_function_table: table, retro_jit_float: float, retro_jit_rsp: rsp } = exports();
      try {
        const module = new WebAssembly.Module(new Uint8Array(memory.buffer, pointer, length).slice());
        const instance = new WebAssembly.Instance(module, { env: { memory, table, float, rsp } });
        const index = free.length > 0 ? free.pop() : table.grow(1);
        table.set(index, instance.exports.run);
        return index;
      } catch {
        return 0;
      }
    },
    jit_release(index) {
      exports().__indirect_function_table.set(index, null);
      free.push(index);
    },
  };
}
