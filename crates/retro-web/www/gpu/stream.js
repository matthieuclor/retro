export const BATCH_RECORD = 0;
export const FIELD_RECORD = 1;
export const SCAN_WORDS = 9;

export function* records(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let offset = 0;
  const u32 = () => {
    const value = view.getUint32(offset, true);
    offset += 4;
    return value;
  };
  const words = () => {
    const length = u32();
    const start = bytes.byteOffset + offset;
    offset += length * 4;
    return new Uint32Array(bytes.buffer.slice(start, start + length * 4));
  };
  while (offset < bytes.byteLength) {
    if (u32() === FIELD_RECORD) {
      yield { field: Uint32Array.from({ length: SCAN_WORDS }, u32) };
      continue;
    }
    const uploads = Array.from({ length: u32() }, () => {
      const start = u32();
      const length = u32();
      const data = bytes.subarray(offset, offset + length);
      offset += length;
      return [start, data];
    });
    const batch = {
      states: words(),
      draws: words(),
      passes: words(),
      loads: words(),
      segments: words(),
      bins: words(),
    };
    const writes = words();
    yield { uploads, batch, writes };
  }
}
