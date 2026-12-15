import { SHADE_WGSL } from "./shade.js";
import { TEXTURE_WGSL } from "./texture.js";

export const STATE_WORDS = 204;
export const DRAW_WORDS = 78;
export const DRAW_SLOT = 35;
export const PASS_WORDS = 8;
export const LOAD_WORDS = 12;
export const SEGMENT_WORDS = 4;
export const TMEM_WORDS = 2048;
export const TILE = 8;
export const LOAD_LANES = 256;

const POINTS = [
  0x4000, 0x3f04, 0x3e10, 0x3d22, 0x3c3c, 0x3b5d, 0x3a83, 0x39b1, 0x38e4, 0x381c, 0x375a, 0x369d, 0x35e5, 0x3532,
  0x3483, 0x33d9, 0x3333, 0x3291, 0x31f4, 0x3159, 0x30c3, 0x3030, 0x2fa1, 0x2f15, 0x2e8c, 0x2e06, 0x2d83, 0x2d03,
  0x2c86, 0x2c0b, 0x2b93, 0x2b1e, 0x2aab, 0x2a3a, 0x29cc, 0x2960, 0x28f6, 0x288e, 0x2828, 0x27c4, 0x2762, 0x2702,
  0x26a4, 0x2648, 0x25ed, 0x2594, 0x253d, 0x24e7, 0x2492, 0x243f, 0x23ee, 0x239e, 0x234f, 0x2302, 0x22b6, 0x226c,
  0x2222, 0x21da, 0x2193, 0x214d, 0x2108, 0x20c5, 0x2082, 0x2041,
];

const SLOPES = [
  0xf03, 0xf0b, 0xf11, 0xf19, 0xf20, 0xf25, 0xf2d, 0xf32, 0xf37, 0xf3d, 0xf42, 0xf47, 0xf4c, 0xf50, 0xf55, 0xf59,
  0xf5d, 0xf62, 0xf64, 0xf69, 0xf6c, 0xf70, 0xf73, 0xf76, 0xf79, 0xf7c, 0xf7f, 0xf82, 0xf84, 0xf87, 0xf8a, 0xf8c,
  0xf8e, 0xf91, 0xf93, 0xf95, 0xf97, 0xf99, 0xf9b, 0xf9d, 0xf9f, 0xfa1, 0xfa3, 0xfa4, 0xfa6, 0xfa8, 0xfa9, 0xfaa,
  0xfac, 0xfae, 0xfaf, 0xfb0, 0xfb2, 0xfb3, 0xfb5, 0xfb5, 0xfb7, 0xfb8, 0xfb9, 0xfba, 0xfbc, 0xfbc, 0xfbe, 0xfbe,
];

const table = (values) => values.map((value) => `${value}i`).join(", ");

const NATIVE_MEMORY = /* wgsl */ `
fn rdram_bytes() -> u32 {
  return arrayLength(&rdram) * 2u;
}

fn read8(address: u32) -> u32 {
  let masked = address & ADDRESS_MASK;
  if (masked >= rdram_bytes()) {
    return 0u;
  }
  return (atomicLoad(&rdram[masked >> 1u]) >> select(8u, 0u, (masked & 1u) != 0u)) & 0xFFu;
}

fn halfword(address: u32) -> u32 {
  return atomicLoad(&rdram[address >> 1u]);
}

fn store8(address: u32, value: u32) {
  let index = address >> 1u;
  let shift = select(8u, 0u, (address & 1u) != 0u);
  atomicAnd(&rdram[index], ~(0xFFu << shift));
  atomicOr(&rdram[index], (value & 0xFFu) << shift);
}

fn write8(address: u32, value: u32) {
  let masked = address & ADDRESS_MASK;
  if (masked < rdram_bytes()) {
    store8(masked, value);
  }
}

fn copy8(address: u32, value: u32) {
  let masked = address & ADDRESS_MASK;
  if (masked < rdram_bytes()) {
    store8(masked, value);
    if ((masked & 1u) != 0u) {
      hidden[masked >> 1u] = CLEAN;
    }
  }
}

fn write16(index: u32, value: u32, bits: u32) {
  let address = (index * 2u) & ADDRESS_MASK;
  if (address + 2u <= rdram_bytes()) {
    atomicStore(&rdram[address >> 1u], value & 0xFFFFu);
    hidden[address >> 1u] = bits;
  }
}

fn write32(index: u32, value: u32, high: u32, low: u32) {
  let address = (index * 4u) & ADDRESS_MASK;
  if (address + 4u <= rdram_bytes()) {
    atomicStore(&rdram[address >> 1u], value >> 16u);
    atomicStore(&rdram[(address >> 1u) + 1u], value & 0xFFFFu);
    hidden[address >> 1u] = high;
    hidden[(address >> 1u) + 1u] = low;
  }
}

fn hidden_at(address: u32) -> u32 {
  return hidden[address >> 1u];
}

fn sample_at(x: i32, y: i32) {}

fn pixel_of(state: u32, x: i32, y: i32) -> u32 {
  return u32(i32(states[state + 9u]) * y + x);
}
`;

const UPSCALED_MEMORY = /* wgsl */ `
var<private> subpixel: u32;

fn slot_of(halfword: u32) -> u32 {
  return halfword * SAMPLES + subpixel;
}

fn rdram_bytes() -> u32 {
  return arrayLength(&rdram) / SAMPLES * 2u;
}

fn read8(address: u32) -> u32 {
  let masked = address & ADDRESS_MASK;
  if (masked >= rdram_bytes()) {
    return 0u;
  }
  return (atomicLoad(&rdram[slot_of(masked >> 1u)]) >> select(8u, 0u, (masked & 1u) != 0u)) & 0xFFu;
}

fn halfword(address: u32) -> u32 {
  return atomicLoad(&rdram[slot_of(address >> 1u)]) & 0xFFFFu;
}

fn hidden_at(address: u32) -> u32 {
  return atomicLoad(&rdram[slot_of(address >> 1u)]) >> 16u;
}

fn store8(address: u32, value: u32) {
  let index = slot_of(address >> 1u);
  let shift = select(8u, 0u, (address & 1u) != 0u);
  atomicAnd(&rdram[index], ~(0xFFu << shift));
  atomicOr(&rdram[index], (value & 0xFFu) << shift);
}

fn write8(address: u32, value: u32) {
  let masked = address & ADDRESS_MASK;
  if (masked < rdram_bytes()) {
    store8(masked, value);
  }
}

fn copy8(address: u32, value: u32) {
  let masked = address & ADDRESS_MASK;
  if (masked < rdram_bytes()) {
    store8(masked, value);
    if ((masked & 1u) != 0u) {
      let index = slot_of(masked >> 1u);
      atomicAnd(&rdram[index], 0xFFFFu);
      atomicOr(&rdram[index], CLEAN << 16u);
    }
  }
}

fn write16(index: u32, value: u32, bits: u32) {
  let address = (index * 2u) & ADDRESS_MASK;
  if (address + 2u <= rdram_bytes()) {
    atomicStore(&rdram[slot_of(address >> 1u)], (value & 0xFFFFu) | (bits << 16u));
  }
}

fn write32(index: u32, value: u32, high: u32, low: u32) {
  let address = (index * 4u) & ADDRESS_MASK;
  if (address + 4u <= rdram_bytes()) {
    atomicStore(&rdram[slot_of(address >> 1u)], (value >> 16u) | (high << 16u));
    atomicStore(&rdram[slot_of(address >> 1u) + SAMPLES], (value & 0xFFFFu) | (low << 16u));
  }
}

fn sample_at(x: i32, y: i32) {
  subpixel = (u32(y & i32(SCALE - 1u)) << SHIFT) | u32(x & i32(SCALE - 1u));
}

fn pixel_of(state: u32, x: i32, y: i32) -> u32 {
  sample_at(x, y);
  return u32(i32(states[state + 9u]) * (y >> SHIFT) + (x >> SHIFT));
}
`;

const shader = (access, loader, shift = 0) => /* wgsl */ `
const SHIFT: u32 = ${shift}u;
const SCALE: u32 = ${1 << shift}u;
const SAMPLES: u32 = ${1 << (2 * shift)}u;
const STATE_WORDS: u32 = ${STATE_WORDS}u;
const DRAW_WORDS: u32 = ${DRAW_WORDS}u;
const LOAD_WORDS: u32 = ${LOAD_WORDS}u;
const TMEM_WORDS: u32 = ${TMEM_WORDS}u;
const LOAD_LANES: u32 = ${LOAD_LANES}u;
const ADDRESS_MASK: u32 = 0xFFFFFFu;
const CLEAN: u32 = 4u;
const UPPER: u32 = 0x400u;
const FILL: u32 = 3u;
const COPY: u32 = 2u;
const RGBA: u32 = 0u;
const YUV: u32 = 1u;
const COLOR_INDEX: u32 = 2u;
const INTENSITY_ALPHA: u32 = 3u;
const TILES: u32 = 62u;
const TILE_WORDS: u32 = 17u;
const AXIS_S: u32 = 5u;
const AXIS_T: u32 = 11u;
const TEXTURE: u32 = 5u;

const POINTS = array<i32, 64>(${table(POINTS)});
const SLOPES = array<i32, 64>(${table(SLOPES)});

struct Record {
  first: u32,
  count: u32,
  left: u32,
  top: u32,
  right: u32,
  bottom: u32,
  mode: u32,
  bins: u32,
}

struct Qword {
  high: u32,
  low: u32,
}

@group(0) @binding(0) var<storage, read_write> rdram: array<atomic<u32>>;
@group(0) @binding(1) var<storage, read_write> hidden: array<u32>;
@group(0) @binding(2) var<storage, read> states: array<u32>;
@group(0) @binding(3) var<storage, read> draws: array<u32>;
@group(0) @binding(4) var<uniform> pass_info: Record;
@group(0) @binding(5) var<storage, read> loads: array<u32>;
@group(0) @binding(6) var<storage, ${access}> tmem: array<u32>;
@group(0) @binding(7) var<storage, read> bins: array<u32>;


fn signed16(value: i32) -> i32 {
  return (value << 16u) >> 16u;
}

${shift === 0 ? NATIVE_MEMORY : UPSCALED_MEMORY}
fn hidden_of(color: u32, bit: u32) -> u32 {
  return select(0u, 3u, (color & bit) != 0u);
}

var<private> modes: vec2<u32>;

fn use_state(state: u32) {
  modes = vec2<u32>(states[state], states[state + 1u]);
}

fn flag(state: u32, bit: u32) -> bool {
  return ((modes[bit >> 5u] >> (bit & 31u)) & 1u) != 0u;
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

struct Span {
  valid: bool,
  left: i32,
  right: i32,
  unclipped: i32,
  major: vec4<i32>,
  minor: vec4<i32>,
  invalid: u32,
  values: array<i32, 8>,
}

struct Clipped {
  value: i32,
  under: bool,
  over: bool,
}

fn sign_extend(value: i32, bits: u32) -> i32 {
  return (value << (32u - bits)) >> (32u - bits);
}

fn clip_x(x: i32, low: i32, high: i32, shift: u32) -> Clipped {
  let sticky = select(0, 1, ((x >> 1u) & 0x1FFF) != 0);
  let coarse = ((x >> 13u) & ((0x2000 << shift) - 2)) | sticky;
  let under = (x & (0x08000000 << shift)) != 0 || (coarse < low && (x & (0x04000000 << shift)) == 0);
  var clipped = select(((x >> 13u) & ((0x4000 << shift) - 2)) | sticky, low, under);
  let over = (clipped & (0x2000 << shift)) != 0 || (clipped & ((0x2000 << shift) - 1)) >= high;
  if (over) {
    clipped = high;
  }
  return Clipped(clipped & ((0x2000 << shift) - 1), under, over);
}

fn crossing(x: i32, shift: u32) -> i32 {
  return (x ^ (1 << (27u + shift))) & (((0x4000 << shift) - 1) << 14u);
}

fn span_of(draw: u32, y: i32, shift: u32) -> Span {
  var span: Span;
  let first = i32(draws[draw + 2u]);
  let rows = i32(draws[draw + 3u]);
  let row = y >> shift;
  if (row < first || row >= first + rows) {
    return span;
  }
  let state = draws[draw] * STATE_WORDS;
  let flip = draws[draw + 1u] != 0u;
  let anchor = draws[draw + 4u];
  let native_start = i32(draws[draw + 36u]);
  let start = native_start << shift;
  let middle = i32(draws[draw + 37u]) << shift;
  let high_limit = i32(draws[draw + 38u]) << shift;
  let low_limit = i32(draws[draw + 39u]) << shift;
  let clip_low = i32(states[state + 2u]) << (1u + shift);
  let clip_high = i32(states[state + 4u]) << (1u + shift);
  let widest = (0x1000 << shift) - 1;
  span.left = select(widest, 0, flip);
  span.right = select(0, widest, flip);
  var all_over = true;
  var all_under = true;
  var all_invalid = true;
  for (var sub = 0u; sub < 4u; sub++) {
    let line = y * 4 + i32(sub);
    let right = (i32(draws[draw + 40u]) << shift) + (line - start) * i32(draws[draw + 41u]);
    var left = (i32(draws[draw + 42u]) << shift) + (line - start) * i32(draws[draw + 43u]);
    if (middle >= start && line >= middle) {
      left = (i32(draws[draw + 44u]) << shift) + (line - middle) * i32(draws[draw + 45u]);
    }
    let major = clip_x(right, clip_low, clip_high, shift);
    let minor = clip_x(left, clip_low, clip_high, shift);
    all_over = all_over && major.over && minor.over;
    all_under = all_under && major.under && minor.under;
    let crossed = select(crossing(right, shift) < crossing(left, shift), crossing(left, shift) < crossing(right, shift), flip);
    let invalid = line < high_limit || line >= low_limit || crossed;
    span.major[sub] = major.value;
    span.minor[sub] = minor.value;
    all_invalid = all_invalid && invalid;
    if (invalid) {
      span.invalid |= 1u << sub;
    } else {
      let inner = (minor.value >> 3u) & widest;
      let outer = (major.value >> 3u) & widest;
      if (flip) {
        span.left = max(span.left, inner);
        span.right = min(span.right, outer);
      } else {
        span.left = min(span.left, inner);
        span.right = max(span.right, outer);
      }
    }
    if (sub == anchor) {
      span.unclipped = sign_extend(right >> 16u, 12u + shift);
      let fraction = (right >> 8u) & 0xFF;
      let elapsed = row - (native_start >> 2u);
      let part = y & ((1 << shift) - 1);
      for (var channel = 0u; channel < 8u; channel++) {
        let de = i32(draws[draw + 54u + channel]);
        let value = i32(draws[draw + 46u + channel]) + elapsed * de + part * (de >> shift);
        let difference = i32(draws[draw + 62u + channel]) >> shift;
        let step = i32(draws[draw + 70u + channel]) >> shift;
        span.values[channel] = ((value & ~0x1FF) + difference - fraction * step) & ~0x3FF;
      }
    }
  }
  let kept = states[state + 6u] == 0u || (states[state + 7u] != 0u) == ((row & 1) != 0);
  span.valid = !all_invalid && !all_over && !all_under && kept;
  return span;
}

fn covers(draw: u32, span: Span, x: i32) -> bool {
  let left = span.left;
  let right = span.right;
  if (draws[draw + 1u] != 0u) {
    return right <= x && x <= left;
  }
  return left <= x && x <= right;
}

fn noise(x: i32, y: i32, frame: u32, salt: u32) -> i32 {
  var value = (u32(x) & 0xFFFFu) | (u32(y) << 16u);
  value ^= (frame * 0x9E3779B9u) ^ (salt * 0x85EBCA6Bu);
  value ^= value >> 16u;
  value *= 0x7FEB352Du;
  value ^= value >> 15u;
  value *= 0x846CA68Bu;
  value ^= value >> 16u;
  return i32(value & 0x7FFFu);
}

fn reciprocal(w: i32) -> vec2<i32> {
  let masked = w & 0x7FFF;
  let shift = min(countLeadingZeros(u32(masked) << 17u), 14u);
  let normalized = (masked << shift) & 0x3FFF;
  let index = normalized >> 8u;
  let fraction = (normalized & 0xFF) << 2u;
  let slope = (SLOPES[index] | ~0x3FF) + 1;
  return vec2<i32>(i32(shift), (((slope * fraction) >> 10u) + POINTS[index]) & 0x7FFF);
}

fn project(product: i32, shift: u32, carry: bool) -> i32 {
  let mask = ((1 << 30u) - 1) & -((1 << 29u) >> shift);
  let outside = product & mask;
  var value = product << 1u;
  var checked = product;
  if (shift != 14u) {
    value = product >> (13u - shift);
    checked = value;
  }
  var range = 0;
  if (outside != mask && outside != 0) {
    range = select(1 << 17u, 2 << 17u, (checked & (1 << 29u)) == 0);
  }
  if (carry) {
    range |= 2 << 17u;
  }
  return (value & 0x1FFFF) | range;
}

fn saturate(coordinate: i32) -> i32 {
  if ((coordinate & 0x40000) != 0) {
    return 0x7FFF;
  }
  if ((coordinate & 0x20000) != 0) {
    return 0x8000;
  }
  let bits = coordinate & 0x18000;
  if (bits == 0x8000) {
    return 0x7FFF;
  }
  if (bits == 0x10000) {
    return 0x8000;
  }
  return coordinate & 0xFFFF;
}

fn divide_position(state: u32, position: vec3<i32>) -> vec2<i32> {
  let ss = position.x >> 16u;
  let tt = position.y >> 16u;
  let ww = position.z >> 16u;
  if (!flag(state, 51u)) {
    return vec2<i32>(signed16(ss) & 0x1FFFF, signed16(tt) & 0x1FFFF);
  }
  let carry = signed16(ww) <= 0;
  let inverse = reciprocal(ww);
  let shift = u32(inverse.x);
  return vec2<i32>(project(signed16(ss) * inverse.y, shift, carry), project(signed16(tt) * inverse.y, shift, carry));
}

fn divided(state: u32, s: i32, t: i32, w: i32) -> vec2<i32> {
  let coordinates = divide_position(state, vec3<i32>(s, t, w));
  return vec2<i32>(saturate(coordinates.x), saturate(coordinates.y));
}

struct Axis {
  clamp: bool,
  mirror: bool,
  mask: u32,
  shift: u32,
  low: i32,
  high: i32,
}

struct TileInfo {
  format: u32,
  size: u32,
  line: u32,
  address: u32,
  palette: u32,
  s: Axis,
  t: Axis,
}

fn axis_info(base: u32) -> Axis {
  return Axis(states[base] != 0u, states[base + 1u] != 0u, states[base + 2u], states[base + 3u], i32(states[base + 4u]), i32(states[base + 5u]));
}

fn tile_info(state: u32, index: u32) -> TileInfo {
  let base = state + TILES + index * TILE_WORDS;
  return TileInfo(states[base], states[base + 1u], states[base + 2u], states[base + 3u], states[base + 4u], axis_info(base + AXIS_S), axis_info(base + AXIS_T));
}

fn axis_shift(axis: Axis, coordinate: i32) -> i32 {
  if (axis.shift < 11u) {
    return signed16(coordinate) >> axis.shift;
  }
  return signed16(coordinate << (16u - axis.shift));
}

fn axis_relative(axis: Axis, coordinate: i32) -> i32 {
  return coordinate - (axis.low << 3u);
}

fn axis_mask(axis: Axis, coordinate: i32) -> i32 {
  if (axis.mask == 0u) {
    return coordinate;
  }
  var mirrored = coordinate;
  if (axis.mirror) {
    mirrored = coordinate ^ -((coordinate >> min(axis.mask, 10u)) & 1);
  }
  return mirrored & ((0xFFFF >> (16u - axis.mask)) & 0x3FF);
}

fn tmem_word(slot: u32, index: u32) -> u32 {
  return tmem[slot * TMEM_WORDS + (index & 0x7FFu)];
}

fn banked(slot: u32, candidates: vec4<i32>, high: u32) -> vec4<u32> {
  var result = vec4<u32>(0u);
  for (var bank = 0; bank < 4; bank++) {
    var index = 0u;
    for (var candidate = 3; candidate >= 0; candidate--) {
      if ((candidates[candidate] & 3) == bank) {
        index = u32(candidates[candidate] & 0x3FF);
      }
    }
    result[bank] = tmem_word(slot, index | high);
  }
  return result;
}

fn color_index(size: u32, palette: u32, short: u32, nibble: u32) -> u32 {
  if (size == 0u) {
    return (palette << 4u) | ((short >> ((nibble ^ 3u) << 2u)) & 0xFu);
  }
  let shift = ((nibble & 2u) ^ 2u) << 2u;
  let high = select(short >> 4u, short >> 12u, shift != 0u) & 0xFu;
  return (high << 4u) | ((short >> shift) & 0xFu);
}

fn replicate(palette: u32, format: u32, size: u32, short: u32, nibble: u32) -> u32 {
  if (size == 0u) {
    let value = (short >> ((nibble ^ 3u) << 2u)) & 0xFu;
    if (format == COLOR_INDEX) {
      return (palette << 4u) | value;
    }
    if (format == INTENSITY_ALPHA) {
      let doubled = (value << 4u) | value;
      return (doubled & 0xE0u) | ((doubled & 0xE0u) >> 3u) | ((doubled & 0xC0u) >> 6u);
    }
    return (value << 4u) | value;
  }
  if (size == 1u) {
    let shift = ((nibble ^ 3u) | 1u) << 2u;
    let high = (short >> shift) & 0xFu;
    if (format == INTENSITY_ALPHA) {
      return (high << 4u) | high;
    }
    return (high << 4u) | ((short >> (shift & ~4u)) & 0xFu);
  }
  return (short >> 8u) & 0xFFu;
}

fn copy_texels(state: u32, slot: u32, coordinates: vec2<i32>, index: u32) -> Qword {
  let tile = tile_info(state, index & 7u);
  let tile_format = tile.format;
  let tile_size = tile.size;
  let line = i32(tile.line);
  let address = i32(tile.address);
  let palette = tile.palette;
  let tlut = flag(state, 47u);
  var format = tile_format;
  var size = tile_size;
  if (tlut) {
    format = select(RGBA, INTENSITY_ALPHA, flag(state, 46u));
    size = 2u;
  }
  let s = axis_relative(tile.s, axis_shift(tile.s, coordinates.x)) >> 5u;
  let t = axis_mask(tile.t, axis_relative(tile.t, axis_shift(tile.t, coordinates.y)) >> 5u);
  let base = (((line * t) & 0x1FF) + address) << 4u;
  var nibbles: vec4<i32>;
  for (var offset = 0; offset < 4; offset++) {
    let masked = axis_mask(tile.s, s + offset);
    var scaled = masked;
    if (tile_size == 1u || tile_format == YUV) {
      scaled = masked << 1u;
    } else if (tile_size >= 2u) {
      scaled = masked << 2u;
    }
    nibbles[offset] = scaled & 0x1FFF;
  }
  let a = (base + nibbles[0]) & 0x1FFF;
  let b_high = (base + nibbles[1]) & 0x1FFF;
  let c = (base + nibbles[2]) & 0x1FFF;
  let d_high = (base + nibbles[3]) & 0x1FFF;
  var b_low = b_high;
  var d_low = d_high;
  if (tile_format == YUV) {
    b_low = (a + ((nibbles[1] - nibbles[0]) << 1u)) & 0x1FFF;
    d_low = (b_low + nibbles[3] - nibbles[0]) & 0x1FFF;
  }
  let swap = select(0, 8, (t & 1) != 0);
  var addresses = array<i32, 6>(a ^ swap, b_low ^ swap, b_high ^ swap, c ^ swap, d_low ^ swap, d_high ^ swap);
  var upper: array<bool, 6>;
  var nibble: array<u32, 6>;
  var words: array<i32, 6>;
  for (var i = 0; i < 6; i++) {
    upper[i] = (addresses[i] & 0x1000) != 0;
    nibble[i] = u32(addresses[i] & 0xF);
    words[i] = addresses[i] >> 2u;
  }
  var shorts: array<u32, 8>;
  let lower = banked(slot, vec4<i32>(words[0], words[1], words[3], words[4]), 0u);
  let lower_sources = array<u32, 4>(0u, 1u, 3u, 4u);
  for (var i = 0u; i < 4u; i++) {
    shorts[i] = lower[nibble[lower_sources[i]] >> 2u];
  }
  if (tlut) {
    for (var bank = 0u; bank < 4u; bank++) {
      let entry = color_index(tile_size, palette, shorts[bank], nibble[lower_sources[bank]] & 3u);
      shorts[bank + 4u] = tmem_word(slot, ((entry << 2u) | bank) | UPPER);
    }
  } else {
    let higher = banked(slot, vec4<i32>(words[0], words[2], words[3], words[5]), UPPER);
    let higher_sources = array<u32, 4>(0u, 2u, 3u, 5u);
    for (var i = 0u; i < 4u; i++) {
      shorts[i + 4u] = higher[nibble[higher_sources[i]] >> 2u];
    }
  }
  var picked: array<u32, 4>;
  let large = format == YUV || (format == RGBA && size == 3u);
  let sources = array<u32, 4>(0u, 1u, 3u, 4u);
  for (var i = 0u; i < 4u; i++) {
    if (tlut) {
      picked[i] = shorts[i + 4u];
    } else if (large) {
      picked[i] = shorts[i];
    } else {
      picked[i] = shorts[select(i, i + 4u, upper[sources[i]])];
    }
  }
  var result: Qword;
  result.low = (picked[2] << 16u) | picked[3];
  if (size == 2u) {
    result.high = (picked[0] << 16u) | picked[1];
  } else {
    var high = 0u;
    for (var i = 0u; i < 4u; i++) {
      high = (high << 8u) | replicate(palette, format, size, picked[i], nibble[sources[i]] & 3u);
    }
    result.high = high;
  }
  return result;
}

fn copy_mask(state: u32, qword: Qword, size: u32, pointer: u32, y: i32) -> u32 {
  if (!flag(state, 0u)) {
    return 0xFFu;
  }
  var mask = 0u;
  if (size == 2u) {
    let bits = array<u32, 4>(qword.high >> 16u, qword.high, qword.low >> 16u, qword.low);
    for (var index = 0u; index < 4u; index++) {
      if ((bits[index] & 1u) != 0u) {
        mask |= 0xC0u >> (index * 2u);
      }
    }
    return mask;
  }
  if (size == 1u) {
    let dithered = flag(state, 1u);
    var threshold = i32(states[state + 52u]);
    if (dithered) {
      threshold = noise(i32(pointer), y, states[state + 203u], 3u) & 0xFF;
    }
    for (var index = 0u; index < 4u; index++) {
      let rotate = index * 2u;
      var current = threshold;
      if (dithered) {
        current = ((threshold >> rotate) | (threshold << (8u - rotate))) & 0xFF;
      }
      if (i32((qword.low >> (24u - index * 8u)) & 0xFFu) >= current) {
        mask |= 0xC0u >> (index * 2u);
      }
    }
    return mask;
  }
  return 0u;
}

fn image_bytes(size: u32, pixel: u32) -> u32 {
  if (size == 0u) {
    return pixel;
  }
  return (pixel << size) >> 1u;
}

fn copy_pixel(draw: u32, state: u32, span: Span, x: i32, y: i32) {
  let size = states[state + 10u];
  if (size == 3u) {
    return;
  }
  let direction = select(-1, 1, draws[draw + 1u] != 0u);
  let left = span.left;
  let right = span.right;
  let length = (left - right) * direction;
  if (length < 0) {
    return;
  }
  let address = states[state + 8u];
  let width = i32(states[state + 9u]);
  let advance = select(16 >> size, 8, size == 0u);
  let pixel_bytes = select(1 << (size - 1u), 1, size == 0u);
  let row = width * y;
  let start = address + image_bytes(size, u32(row + right));
  let end = address + image_bytes(size, u32(row + left));
  let limit = i32(end - start) * direction + pixel_bytes;
  let own = address + image_bytes(size, u32(row + x));
  let iterations = length / advance;
  let tile = draws[draw + 5u];
  let slot = draws[draw + 35u];
  for (var byte = 0; byte < pixel_bytes; byte++) {
    let destination = own + u32(byte);
    let distance = i32(destination - start) * direction;
    if (distance < 0 || distance >= limit || distance / 8 > iterations) {
      continue;
    }
    let step = distance / 8;
    let offset = u32(distance % 8);
    let pointer = start + u32(step * 8 * direction);
    var coordinates = vec3<i32>(0);
    for (var channel = 0u; channel < 3u; channel++) {
      let value = span.values[TEXTURE + channel];
      let delta = i32(draws[draw + 8u + TEXTURE + channel]) * direction;
      coordinates[channel] = value + delta * step;
    }
    var qword = copy_texels(state, slot, divided(state, coordinates.x, coordinates.y, coordinates.z), tile);
    if (size == 0u) {
      qword = Qword(0u, 0u);
    }
    let mask = copy_mask(state, qword, size, pointer, y);
    let bit = 7u - offset;
    if ((mask & (1u << bit)) != 0u) {
      let shift = bit * 8u;
      let value = select(qword.low >> shift, qword.high >> (shift - 32u), shift >= 32u);
      copy8(destination, value & 0xFFu);
    }
  }
}

fn flat_pixel(draw: u32, state: u32, span: Span, cycle: u32, x: i32, y: i32) {
  if (cycle == COPY) {
    copy_pixel(draw, state, span, x, y);
  } else if (covers(draw, span, x)) {
    fill(state, states[state + 9u] * u32(y) + u32(x));
  }
}

fn shade_pixel(row: Row, cycle: u32, index: i32, carry: Carry) -> Carry {
  if (cycle == 0u) {
    return shade_one(row, index, carry);
  }
  return shade_two(row, index, carry);
}

@compute @workgroup_size(${TILE}, ${TILE})
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
  let x = i32((pass_info.left << SHIFT) + id.x);
  let y = i32((pass_info.top << SHIFT) + id.y);
  if (x >= i32((pass_info.right + 1u) << SHIFT) || y >= i32((pass_info.bottom + 1u) << SHIFT)) {
    return;
  }
  sample_at(x, y);
  let columns = (pass_info.right - pass_info.left) / ${TILE}u + 1u;
  let bin = pass_info.bins + (group.y >> SHIFT) * columns + (group.x >> SHIFT);
  for (var entry = bins[bin]; entry < bins[bin + 1u]; entry++) {
    let draw = bins[entry] * DRAW_WORDS;
    let state = draws[draw] * STATE_WORDS;
    let cycle = (states[state + 1u] >> 20u) & 3u;
    if (cycle >= COPY) {
      let flat = span_of(draw, y >> SHIFT, 0u);
      if (flat.valid) {
        use_state(state);
        flat_pixel(draw, state, flat, cycle, x >> SHIFT, y >> SHIFT);
      }
      continue;
    }
    let span = span_of(draw, y, SHIFT);
    if (!span.valid) {
      continue;
    }
    use_state(state);
    let flip = draws[draw + 1u] != 0u;
    let right = span.right;
    let step = select(right - x, x - right, flip);
    let length = select(right - span.left, span.left - right, flip);
    if (step < 0 || step > length) {
      continue;
    }
    var carry: Carry;
    shade_pixel(row_of(draw, span, y, step), cycle, step, carry);
  }
}

@compute @workgroup_size(1)
fn sequential_main(@builtin(workgroup_id) group: vec3<u32>) {
  let y = i32((pass_info.top << SHIFT) + group.y);
  for (var index = pass_info.first; index < pass_info.first + pass_info.count; index++) {
    let draw = index * DRAW_WORDS;
    let span = span_of(draw, y, SHIFT);
    if (!span.valid) {
      continue;
    }
    let state = draws[draw] * STATE_WORDS;
    use_state(state);
    let cycle = (states[state + 1u] >> 20u) & 3u;
    let row = row_of(draw, span, y, 0x7FFFFFFF);
    var carry: Carry;
    for (var step = 0; step <= row.length; step++) {
      carry = shade_pixel(row, cycle, step, carry);
    }
  }
}

${loader}
${TEXTURE_WGSL}
${SHADE_WGSL}
`;

const LOADER = /* wgsl */ `
var<workgroup> work: array<u32, ${TMEM_WORDS}>;
var<workgroup> owner: array<atomic<u32>, ${TMEM_WORDS}>;

struct Store {
  indices: vec4<u32>,
  values: vec4<u32>,
}

fn store_targets(load: u32, s: i32, t: i32, qword: Qword) -> Store {
  let format = loads[load + 4u];
  let size = loads[load + 5u];
  let line = i32(loads[load + 6u]);
  let address = i32(loads[load + 7u]);
  let base = ((line * t) & 0x1FF) + address;
  var shorts = s >> 2u;
  if (size == 1u || format == YUV) {
    shorts = s >> 1u;
  } else if (size >= 2u) {
    shorts = s;
  }
  shorts &= 0x7FF;
  let odd = (t & 1) != 0;
  let flipped = ((shorts & 2) != 0) != odd;
  let first = ((base << 2u) + shorts) & 0x7FD;
  let upper = select(0u, UPPER, (first & 0x400) != 0);
  let swap = select(0, 2, odd);
  var indices: vec4<u32>;
  for (var bank = 0; bank < 4; bank++) {
    var index = 0u;
    for (var offset = 3; offset >= 0; offset--) {
      let candidate = ((first + offset) & 0x7FF) ^ swap;
      if ((candidate & 3) == bank) {
        index = u32(candidate & 0x3FF);
      }
    }
    indices[bank] = index;
  }
  let h = qword.high;
  let l = qword.low;
  var result: Store;
  if (format == YUV || (format == RGBA && size == 3u)) {
    var low0 = h >> 16u;
    var low1 = l >> 16u;
    var high0 = h & 0xFFFFu;
    var high1 = l & 0xFFFFu;
    if (format == YUV) {
      low0 = ((h >> 24u) << 8u) | ((h >> 8u) & 0xFFu);
      low1 = ((l >> 24u) << 8u) | ((l >> 8u) & 0xFFu);
      high0 = (((h >> 16u) & 0xFFu) << 8u) | (h & 0xFFu);
      high1 = (((l >> 16u) & 0xFFu) << 8u) | (l & 0xFFu);
    }
    let a = select(indices[0], indices[2], flipped);
    let b = select(indices[1], indices[3], flipped);
    result.indices = vec4<u32>(a, b, a | UPPER, b | UPPER);
    result.values = vec4<u32>(low0, low1, high0, high1);
  } else {
    result.indices = indices | vec4<u32>(upper);
    if (odd) {
      result.values = vec4<u32>(l >> 16u, l & 0xFFFFu, h >> 16u, h & 0xFFFFu);
    } else {
      result.values = vec4<u32>(h >> 16u, h & 0xFFFFu, l >> 16u, l & 0xFFFFu);
    }
  }
  return result;
}

fn read_short(address: u32) -> u32 {
  let masked = address & ADDRESS_MASK;
  if (masked + 2u > rdram_bytes()) {
    return 0u;
  }
  return halfword(masked);
}

fn read_word(address: u32) -> u32 {
  if ((address & 1u) == 0u) {
    return (read_short(address) << 16u) | read_short(address + 2u);
  }
  return (read8(address) << 24u) | (read8(address + 1u) << 16u) | (read8(address + 2u) << 8u) | read8(address + 3u);
}

fn load_field(load: u32, shift: u32) -> i32 {
  let word = select(loads[load + 10u], loads[load + 11u], shift >= 32u);
  return i32((word >> (shift & 31u)) & 0xFFFu);
}

@compute @workgroup_size(${LOAD_LANES})
fn load_main(@builtin(local_invocation_index) lane: u32) {
  let first = pass_info.first;
  for (var index = lane; index < TMEM_WORDS; index += LOAD_LANES) {
    work[index] = tmem[first * TMEM_WORDS + index];
    atomicStore(&owner[index], 0u);
  }
  workgroupBarrier();
  var sequence = 0u;
  for (var number = 0u; number < pass_info.count; number++) {
    let load = (first + number) * LOAD_WORDS;
    let kind = loads[load] & 0xFFu;
    let image_size = loads[load + 1u];
    let image_width = loads[load + 2u];
    let image_address = loads[load + 3u];
    let s_low = i32(loads[load + 8u]);
    let t_low = i32(loads[load + 9u]);
    let sl = load_field(load, 44u);
    let tl = load_field(load, 32u);
    let sh = load_field(load, 12u);
    let th = load_field(load, 0u);
    let tlut = kind == 2u;
    var bytes = 8u;
    var texels = 2;
    if (image_size == 1u) {
      texels = 8;
    } else if (image_size == 2u && tlut) {
      bytes = 2u;
      texels = 1;
    } else if (image_size == 2u) {
      texels = 4;
    }
    var first_row = tl & 0x3FF;
    var last_row = first_row;
    var start = sl;
    var end = sh;
    var step_s = (0x80 >> image_size) << 16u;
    var step_t = th << 8u;
    var coordinate_shift = 3u;
    if (kind != 1u) {
      first_row = tl >> 2u;
      last_row = th >> 2u;
      start = sl >> 2u;
      end = sh >> 2u;
      step_s = (0x200 >> image_size) << 16u;
      step_t = 0;
      coordinate_shift = select(5u, 3u, tlut);
    }
    let length = (end - start + 1) & 0xFFF;
    let per_row = u32((length + texels - 1) / texels);
    var rows = 0u;
    if (image_size != 0u && last_row >= first_row) {
      rows = u32(last_row - first_row + 1);
    }
    let total = rows * per_row;
    for (var round = 0u; round < total; round += LOAD_LANES) {
      let q = round + lane;
      let busy = q < total;
      let tag = sequence + q + 1u;
      var targets: Store;
      if (busy) {
        let row = first_row + i32(q / per_row);
        let column = i32(q % per_row);
        var row_t = (tl << 3u) + (row - (tl >> 2u)) * 0x20;
        if (kind == 1u) {
          row_t = tl << 3u;
        }
        let s = ((sl << 19u) & ~0x3FF) + column * (step_s & ~0x1F);
        let t = ((row_t << 16u) & ~0x3FF) + column * (step_t & ~0x1F);
        let texel = image_width * u32(row) + u32(start);
        let pointer = image_address + ((texel << image_size) >> 1u) + u32(column) * bytes;
        let ss = (signed16(s >> 16u) - (s_low << 3u)) >> coordinate_shift;
        let st = (signed16(t >> 16u) - (t_low << 3u)) >> coordinate_shift;
        var qword: Qword;
        if (tlut && image_size == 2u && (pointer & 1u) == 0u) {
          let short = read_short(pointer);
          qword = Qword((short << 16u) | short, (short << 16u) | short);
        } else {
          qword = Qword(read_word(pointer), read_word(pointer + 4u));
        }
        targets = store_targets(load, ss, st, qword);
        for (var i = 0u; i < 4u; i++) {
          atomicMax(&owner[targets.indices[i]], tag);
        }
      }
      workgroupBarrier();
      if (busy) {
        for (var i = 0u; i < 4u; i++) {
          if (atomicLoad(&owner[targets.indices[i]]) == tag) {
            work[targets.indices[i]] = targets.values[i];
          }
        }
      }
      workgroupBarrier();
    }
    sequence += total;
    if (loads[load] >= 0x100u) {
      let slot = (first + number + 1u) * TMEM_WORDS;
      for (var index = lane; index < TMEM_WORDS; index += LOAD_LANES) {
        tmem[slot + index] = work[index];
      }
    }
  }
}
`;

export const DRAW_SHADER = shader("read", "");
export const upscaledShader = (scale) => shader("read", "", Math.log2(scale));
export const LOAD_SHADER = shader("read_write", LOADER);

export const EXPAND_SHADER = /* wgsl */ `
struct Range {
  first: u32,
  count: u32,
  samples: u32,
  pad: u32,
}

@group(0) @binding(0) var<storage, read> rdram: array<u32>;
@group(0) @binding(1) var<storage, read> hidden: array<u32>;
@group(0) @binding(2) var<storage, read_write> upscaled: array<u32>;
@group(0) @binding(3) var<uniform> range: Range;

@compute @workgroup_size(256)
fn expand_main(@builtin(global_invocation_id) id: vec3<u32>) {
  if (id.x >= range.count) {
    return;
  }
  let halfword = range.first + id.x;
  let word = (rdram[halfword] & 0xFFFFu) | (hidden[halfword] << 16u);
  for (var sample = 0u; sample < range.samples; sample++) {
    upscaled[halfword * range.samples + sample] = word;
  }
}
`;
