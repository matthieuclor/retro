export const STATE_WORDS = 204;
export const DRAW_WORDS = 36;
export const SPAN_WORDS = 24;
export const PASS_WORDS = 6;
export const TILE = 8;

export const RDP_SHADER = /* wgsl */ `
const STATE_WORDS: u32 = ${STATE_WORDS}u;
const DRAW_WORDS: u32 = ${DRAW_WORDS}u;
const SPAN_WORDS: u32 = ${SPAN_WORDS}u;
const ADDRESS_MASK: u32 = 0xFFFFFFu;

struct Pass {
  first: u32,
  count: u32,
  left: u32,
  top: u32,
  right: u32,
  bottom: u32,
  reserved: vec2<u32>,
}

@group(0) @binding(0) var<storage, read_write> rdram: array<atomic<u32>>;
@group(0) @binding(1) var<storage, read_write> hidden: array<u32>;
@group(0) @binding(2) var<storage, read> states: array<u32>;
@group(0) @binding(3) var<storage, read> draws: array<u32>;
@group(0) @binding(4) var<storage, read> spans: array<u32>;
@group(0) @binding(5) var<uniform> pass_info: Pass;

fn rdram_bytes() -> u32 {
  return arrayLength(&rdram) * 4u;
}

fn swap16(value: u32) -> u32 {
  return ((value & 0xFFu) << 8u) | ((value >> 8u) & 0xFFu);
}

fn swap32(value: u32) -> u32 {
  return (swap16(value & 0xFFFFu) << 16u) | swap16(value >> 16u);
}

fn store_bits(address: u32, mask: u32, value: u32) {
  let index = address >> 2u;
  let shift = (address & 3u) * 8u;
  atomicAnd(&rdram[index], ~(mask << shift));
  atomicOr(&rdram[index], (value & mask) << shift);
}

fn write8(address: u32, value: u32) {
  let masked = address & ADDRESS_MASK;
  if (masked < rdram_bytes()) {
    store_bits(masked, 0xFFu, value);
  }
}

fn write16(index: u32, value: u32, bits: u32) {
  let address = (index * 2u) & ADDRESS_MASK;
  if (address + 2u <= rdram_bytes()) {
    store_bits(address, 0xFFFFu, swap16(value));
    hidden[address >> 1u] = bits;
  }
}

fn write32(index: u32, value: u32, high: u32, low: u32) {
  let address = (index * 4u) & ADDRESS_MASK;
  if (address + 4u <= rdram_bytes()) {
    atomicStore(&rdram[address >> 2u], swap32(value));
    hidden[address >> 1u] = high;
    hidden[(address >> 1u) + 1u] = low;
  }
}

fn hidden_of(color: u32, bit: u32) -> u32 {
  return select(0u, 3u, (color & bit) != 0u);
}

fn fill(state: u32, pixel: u32) {
  let address = states[state + 8u];
  let size = states[state + 10u];
  let color = states[state + 13u];
  switch size {
    case 1u: {
      let byte = address + pixel;
      write8(byte, color >> (((byte & 3u) ^ 3u) << 3u));
    }
    case 2u: {
      let index = (address >> 1u) + pixel;
      let value = select(color >> 16u, color, (index & 1u) != 0u) & 0xFFFFu;
      write16(index, value, (value & 1u) * 3u);
    }
    case 3u: {
      write32((address >> 2u) + pixel, color, hidden_of(color, 0x10000u), hidden_of(color, 1u));
    }
    default: {}
  }
}

fn covers(draw: u32, x: i32, y: i32) -> bool {
  let first = i32(draws[draw + 2u]);
  let rows = i32(draws[draw + 3u]);
  if (y < first || y >= first + rows) {
    return false;
  }
  let span = (draws[draw + 4u] + u32(y - first)) * SPAN_WORDS;
  if (spans[span] == 0u) {
    return false;
  }
  let left = i32(spans[span + 1u]);
  let right = i32(spans[span + 2u]);
  if (draws[draw + 1u] != 0u) {
    return right <= x && x <= left;
  }
  return left <= x && x <= right;
}

@compute @workgroup_size(${TILE}, ${TILE})
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let x = pass_info.left + id.x;
  let y = pass_info.top + id.y;
  if (x > pass_info.right || y > pass_info.bottom) {
    return;
  }
  for (var index = pass_info.first; index < pass_info.first + pass_info.count; index++) {
    let draw = index * DRAW_WORDS;
    if (!covers(draw, i32(x), i32(y))) {
      continue;
    }
    let state = draws[draw] * STATE_WORDS;
    let pixel = states[state + 9u] * y + x;
    fill(state, pixel);
  }
}
`;
