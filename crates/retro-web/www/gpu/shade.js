export const SHADE_WGSL = /* wgsl */ `
const DEPTH: u32 = 4u;
const DEPTH_MAX: u32 = 0x3FFFFu;
const MAGIC = array<i32, 16>(0, 6, 1, 7, 4, 2, 5, 3, 3, 5, 2, 4, 7, 1, 6, 0);
const BAYER = array<i32, 16>(0, 4, 1, 5, 4, 0, 5, 1, 3, 7, 2, 6, 7, 3, 6, 2);
const EXPONENT_SHIFTS = array<u32, 8>(6u, 5u, 4u, 3u, 2u, 1u, 0u, 0u);
const EXPONENT_ADDS = array<u32, 8>(0x00000u, 0x20000u, 0x30000u, 0x38000u, 0x3C000u, 0x3E000u, 0x3F000u, 0x3F800u);

struct Read {
  color: vec3<i32>,
  alpha: i32,
  coverage: u32,
}

struct Carry {
  combined: vec4<i32>,
  memory: Read,
  past_slope: i32,
}

struct Coverage {
  count: u32,
  center: bool,
  offset_x: i32,
  offset_y: i32,
}

struct Inputs {
  combined: vec4<i32>,
  texel0: vec4<i32>,
  texel1: vec4<i32>,
  shade: vec4<i32>,
  noise: i32,
  lod_fraction: i32,
}

struct Row {
  draw: u32,
  state: u32,
  span: u32,
  slot: u32,
  y: i32,
  right: i32,
  direction: i32,
  length: i32,
  span_length: i32,
  values: array<i32, 8>,
  step: array<i32, 8>,
  correct_x: array<i32, 8>,
  correct_y: array<i32, 8>,
  slope: u32,
  encoded: u32,
  following: bool,
  start: vec3<i32>,
  tile: u32,
  levels: u32,
  below: vec3<i32>,
}

struct Shift {
  first: i32,
  second: i32,
}

struct Outcome {
  passed: bool,
  blend: bool,
  wrapped: bool,
}

struct Latches {
  pixel: vec4<i32>,
  shade_alpha: i32,
  blended: vec3<i32>,
  memory: Read,
  shift: Shift,
  past_shift: Shift,
  past_slope: i32,
  count: u32,
}

struct Level {
  tile: u32,
  magnify: bool,
  distant: bool,
  fraction: i32,
}

struct Signals {
  long: bool,
  middle: bool,
  short: bool,
  end: bool,
  before_end: bool,
  next: bool,
}

struct Positions {
  first: vec3<i32>,
  second: vec3<i32>,
}

fn field(state: u32, shift: u32, mask: u32) -> u32 {
  if (shift >= 32u) {
    return (modes.y >> (shift - 32u)) & mask;
  }
  return (modes.x >> shift) & mask;
}

fn blender_select(state: u32, cycle: u32, input: u32) -> u32 {
  return field(state, 30u - 4u * input - 2u * cycle, 3u);
}

fn stage_word(state: u32, stage: u32, index: u32) -> u32 {
  return states[state + 14u + stage * 8u + index];
}

fn state_color(state: u32, offset: u32) -> vec4<i32> {
  return vec4<i32>(i32(states[state + offset]), i32(states[state + offset + 1u]), i32(states[state + offset + 2u]), i32(states[state + offset + 3u]));
}

fn uses_combined(state: u32, stage: u32) -> bool {
  for (var index = 0u; index < 4u; index++) {
    if (stage_word(state, stage, index) == 0u) {
      return true;
    }
  }
  return stage_word(state, stage, 4u) == 0u || stage_word(state, stage, 5u) == 0u || stage_word(state, stage, 7u) == 0u;
}

fn uses_lod_fraction(state: u32, stage: u32) -> bool {
  return stage_word(state, stage, 2u) == 13u || stage_word(state, stage, 6u) == 0u;
}

fn uses_texel1(state: u32, stage: u32) -> bool {
  for (var index = 0u; index < 4u; index++) {
    if (stage_word(state, stage, index) == 2u || stage_word(state, stage, 4u + index) == 2u) {
      return true;
    }
  }
  return stage_word(state, stage, 2u) == 9u;
}

fn extend9(value: i32) -> i32 {
  let masked = value & 0x1FF;
  let negative = ((masked & (masked << 1u)) << 23u) >> 31u;
  return masked | (negative & ~0x1FF);
}

fn clamp8(value: i32) -> i32 {
  switch ((value >> 7u) & 3) {
    case 0, 1: {
      return value & 0xFF;
    }
    case 2: {
      return 0xFF;
    }
    default: {
      return 0;
    }
  }
}

fn equation(a: i32, b: i32, c: i32, d: i32) -> i32 {
  let factor = ((c & 0x1FF) << 23u) >> 23u;
  return (extend9(a) - extend9(b)) * factor + (extend9(d) << 8u) + 0x80;
}

fn alpha_input(state: u32, inputs: Inputs, code: u32) -> i32 {
  switch code {
    case 0u: { return inputs.combined.w; }
    case 1u: { return inputs.texel0.w; }
    case 2u: { return inputs.texel1.w; }
    case 3u: { return i32(states[state + 33u]); }
    case 4u: { return inputs.shade.w; }
    case 5u: { return i32(states[state + 37u]); }
    case 6u: { return 0x100; }
    default: { return 0; }
  }
}

fn rgb_common(state: u32, inputs: Inputs, code: u32) -> vec4<i32> {
  switch code {
    case 0u: { return inputs.combined; }
    case 1u: { return inputs.texel0; }
    case 2u: { return inputs.texel1; }
    case 3u: { return state_color(state, 30u); }
    case 4u: { return inputs.shade; }
    default: { return state_color(state, 34u); }
  }
}

fn rgb_a(state: u32, inputs: Inputs, code: u32) -> vec4<i32> {
  if (code < 6u) {
    return rgb_common(state, inputs, code);
  }
  if (code == 6u) {
    return vec4<i32>(0x100);
  }
  if (code == 7u) {
    return vec4<i32>(inputs.noise);
  }
  return vec4<i32>(0);
}

fn rgb_b(state: u32, inputs: Inputs, code: u32) -> vec4<i32> {
  if (code < 6u) {
    return rgb_common(state, inputs, code);
  }
  if (code == 6u) {
    return state_color(state, 38u);
  }
  if (code == 7u) {
    return vec4<i32>(i32(states[state + 46u]));
  }
  return vec4<i32>(0);
}

fn rgb_c(state: u32, inputs: Inputs, code: u32) -> vec4<i32> {
  if (code < 6u) {
    return rgb_common(state, inputs, code);
  }
  if (code == 6u) {
    return state_color(state, 42u);
  }
  if (code <= 12u) {
    return vec4<i32>(alpha_input(state, inputs, code - 7u));
  }
  if (code == 13u) {
    return vec4<i32>(inputs.lod_fraction);
  }
  if (code == 14u) {
    return vec4<i32>(i32(states[state + 48u]));
  }
  if (code == 15u) {
    return vec4<i32>(i32(states[state + 47u]));
  }
  return vec4<i32>(0);
}

fn rgb_d(state: u32, inputs: Inputs, code: u32) -> vec4<i32> {
  if (code < 6u) {
    return rgb_common(state, inputs, code);
  }
  if (code == 6u) {
    return vec4<i32>(0x100);
  }
  return vec4<i32>(0);
}

fn alpha_c(state: u32, inputs: Inputs, code: u32) -> i32 {
  if (code == 0u) {
    return inputs.lod_fraction;
  }
  if (code == 6u) {
    return i32(states[state + 48u]);
  }
  if (code == 7u) {
    return 0;
  }
  return alpha_input(state, inputs, code);
}

fn evaluate(state: u32, stage: u32, inputs: Inputs) -> vec4<i32> {
  let a = rgb_a(state, inputs, stage_word(state, stage, 0u));
  let b = rgb_b(state, inputs, stage_word(state, stage, 1u));
  let c = rgb_c(state, inputs, stage_word(state, stage, 2u));
  let d = rgb_d(state, inputs, stage_word(state, stage, 3u));
  var result: vec4<i32>;
  for (var channel = 0; channel < 3; channel++) {
    result[channel] = equation(a[channel], b[channel], c[channel], d[channel]) & 0x1FFFF;
  }
  let alpha = equation(
    alpha_input(state, inputs, stage_word(state, stage, 4u)),
    alpha_input(state, inputs, stage_word(state, stage, 5u)),
    alpha_c(state, inputs, stage_word(state, stage, 6u)),
    alpha_input(state, inputs, stage_word(state, stage, 7u)),
  ) >> 8u;
  result.w = alpha & 0x1FF;
  return result;
}

fn key_alpha(state: u32, color: vec4<i32>) -> i32 {
  var result = 0x7FFFFFFF;
  for (var channel = 0u; channel < 3u; channel++) {
    var value = (color[channel] << 15u) >> 15u;
    if (value > 0) {
      value = select(-value, 0x10 - value, (value & 0xF) == 8);
    }
    result = min(result, (i32(states[state + 57u + channel]) << 4u) + value);
  }
  return clamp(result, 0, 0xFF);
}

fn saturated_alpha(alpha: i32) -> i32 {
  return select(alpha, 0xFF, (alpha & 0x100) != 0);
}

fn combine_first(state: u32, inputs: ptr<function, Inputs>, latches: ptr<function, Latches>, alpha_dither: i32, count: u32) -> i32 {
  let raw = evaluate(state, 0u, *inputs);
  var alpha = clamp8(raw.w);
  if (alpha == 0xFF) {
    alpha = 0x100;
  }
  if (!flag(state, 13u)) {
    alpha = saturated_alpha(alpha + alpha_dither);
  } else if (flag(state, 12u)) {
    alpha = min((alpha * i32(count) + 4) >> 3u, 0xFF);
  } else {
    alpha = min(i32(count << 5u), 0xFF);
  }
  (*inputs).combined = vec4<i32>(raw.x >> 8u, raw.y >> 8u, raw.z >> 8u, raw.w);
  (*latches).shade_alpha = saturated_alpha((*inputs).shade.w + alpha_dither);
  return alpha;
}

fn combine_final(state: u32, inputs: ptr<function, Inputs>, latches: ptr<function, Latches>, alpha_dither: i32) {
  let raw = evaluate(state, 1u, *inputs);
  let key = flag(state, 40u);
  var pixel: vec4<i32>;
  pixel.w = clamp8(raw.w);
  if (pixel.w == 0xFF) {
    pixel.w = 0x100;
  }
  var source = vec4<i32>(raw.x >> 8u, raw.y >> 8u, raw.z >> 8u, raw.w >> 8u);
  if (key) {
    source = rgb_a(state, *inputs, stage_word(state, 1u, 0u));
  }
  pixel.x = clamp8(source.x);
  pixel.y = clamp8(source.y);
  pixel.z = clamp8(source.z);
  (*inputs).combined = vec4<i32>(raw.x >> 8u, raw.y >> 8u, raw.z >> 8u, raw.w);
  let scaled = (pixel.w * i32((*latches).count) + 4) >> 3u;
  let times_alpha = flag(state, 12u);
  if (times_alpha) {
    (*latches).count = u32((scaled >> 5u) & 0xF);
  }
  if (flag(state, 13u)) {
    pixel.w = min(select(i32((*latches).count << 5u), scaled, times_alpha), 0xFF);
  } else if (key) {
    pixel.w = key_alpha(state, raw);
  } else {
    pixel.w = saturated_alpha(pixel.w + alpha_dither);
  }
  (*latches).pixel = pixel;
  (*latches).shade_alpha = saturated_alpha((*inputs).shade.w + alpha_dither);
}

fn noise_needed(state: u32, cycle: u32) -> bool {
  var needed = stage_word(state, 1u, 0u) == 7u;
  if (cycle == 1u) {
    needed = needed || stage_word(state, 0u, 0u) == 7u;
  }
  return needed || field(state, 36u, 3u) == 2u;
}

struct Dither {
  color: i32,
  alpha: i32,
  noise: i32,
}

fn dither_at(state: u32, cycle: u32, x: i32, y: i32) -> Dither {
  let frame = states[state + 203u];
  var noise_value = 0;
  if (noise_needed(state, cycle)) {
    noise_value = ((noise(x, y, frame, 0u) & 7) << 6u) | 0x20;
  }
  let row = select(y, y >> 1u, states[state + 6u] != 0u);
  let mode = field(state, 36u, 0xFu);
  let index = u32(((row & 3) << 2u) | (x & 3));
  let rgb_mode = mode >> 2u;
  let alpha_mode = mode & 3u;
  let pattern = select(MAGIC[index], BAYER[index], (rgb_mode & 1u) != 0u);
  var color = 7;
  switch rgb_mode {
    case 0u: { color = MAGIC[index]; }
    case 1u: { color = BAYER[index]; }
    case 2u: { color = noise(x, y, frame, 1u); }
    default: {}
  }
  var alpha = 0;
  switch alpha_mode {
    case 0u: { alpha = pattern; }
    case 1u: { alpha = ~pattern & 7; }
    case 2u: { alpha = (noise_value >> 6u) & 7; }
    default: {}
  }
  return Dither(color, alpha, noise_value);
}

fn coverage_mask(span: u32, flip: bool, x: i32) -> u32 {
  let left = i32(spans[span + 1u]);
  let right = i32(spans[span + 2u]);
  let start = select(left, right, flip);
  let end = select(right, left, flip);
  var mask = 0xFFu;
  let invalid = spans[span + 12u];
  for (var line = 0u; line < 4u; line++) {
    let bits = 0x0Au >> (line & 1u);
    let shift = select(0u, 4u, line < 2u);
    let shifted = bits << shift;
    if (((invalid >> line) & 1u) != 0u) {
      mask &= ~shifted;
      continue;
    }
    let major = i32(spans[span + 4u + line]);
    let minor = i32(spans[span + 8u + line]);
    let major_pixel = major >> 3u;
    let minor_pixel = minor >> 3u;
    var first = minor_pixel;
    var second = major_pixel;
    var inner = (0x0Fu >> u32(((minor & 7) + 1) >> 1u)) & bits;
    var outer = (0xF0u >> u32(((major & 7) + 1) >> 1u)) & bits;
    if (flip) {
      first = major_pixel;
      second = minor_pixel;
      inner = (0x0Fu >> u32(((major & 7) + 1) >> 1u)) & bits;
      outer = (0xF0u >> u32(((minor & 7) + 1) >> 1u)) & bits;
    }
    if (x >= start && x <= first) {
      mask &= ~shifted;
    }
    if (x >= second && x <= end) {
      mask &= ~shifted;
    }
    if (second > first) {
      if (x == first) {
        mask |= inner << shift;
      }
      if (x == second) {
        mask |= outer << shift;
      }
    } else if (second == first && x == first) {
      mask |= (inner & outer) << shift;
    }
  }
  return mask & 0xFFu;
}

fn decode_coverage(mask: u32) -> Coverage {
  let expanded = (mask & 0x05u) | ((mask & 0x5Au) << 4u) | ((mask & 0xA0u) << 8u);
  var rows = 0u;
  for (var row = 0u; row < 4u; row++) {
    if ((expanded & (0xF000u >> (row * 4u))) != 0u) {
      rows |= 1u << row;
    }
  }
  var offset_y = 0u;
  if (rows != 0u) {
    offset_y = countTrailingZeros(rows);
  }
  let columns = (expanded & (0xF000u >> (offset_y * 4u))) >> ((offset_y ^ 3u) * 4u);
  var offset_x = 0u;
  if (columns != 0u) {
    offset_x = countLeadingZeros(columns) - 28u;
  }
  return Coverage(countOneBits(mask), (mask & 0x80u) != 0u, i32(offset_x), i32(offset_y));
}

fn correct_shade(row: Row, values: array<i32, 8>, coverage: Coverage) -> vec4<i32> {
  var result: vec4<i32>;
  for (var channel = 0u; channel < 4u; channel++) {
    var corrected = values[channel] >> 16u;
    if (coverage.count != 8u) {
      let sum = coverage.offset_x * row.correct_x[channel] + coverage.offset_y * row.correct_y[channel];
      corrected = (((values[channel] >> 14u) << 2u) + sum) >> 4u;
    }
    result[channel] = clamp8(corrected & 0x1FF);
  }
  return result;
}

fn correct_depth(row: Row, value: i32, coverage: Coverage) -> u32 {
  let z = (value >> 10u) & 0x3FFFFF;
  var corrected = z >> 3u;
  if (coverage.count != 8u) {
    let sum = coverage.offset_x * row.correct_x[DEPTH] + coverage.offset_y * row.correct_y[DEPTH];
    corrected = ((z << 2u) + sum) >> 5u;
  }
  switch ((corrected & 0x60000) >> 17u) {
    case 0, 1: { return u32(corrected & 0x3FFFF); }
    case 2: { return DEPTH_MAX; }
    default: { return 0u; }
  }
}

fn encode_slope(value: u32) -> u32 {
  var result = 0u;
  if ((value & 0xFF00u) != 0u) { result += 8u; }
  if ((value & 0xF0F0u) != 0u) { result += 4u; }
  if ((value & 0xCCCCu) != 0u) { result += 2u; }
  if ((value & 0xAAAAu) != 0u) { result += 1u; }
  return result;
}

fn compress_depth(z: u32) -> u32 {
  let masked = z & DEPTH_MAX;
  let leading = min(countLeadingZeros(~masked << 14u), 7u);
  let shift = EXPONENT_SHIFTS[leading];
  var mantissa = (masked << (2u - shift)) & 0x1FFCu;
  if (shift >= 2u) {
    mantissa = (masked >> (shift - 2u)) & 0x1FFCu;
  }
  return (leading << 13u) | mantissa;
}

fn decompress_depth(stored: u32) -> u32 {
  let value = stored >> 2u;
  let index = (value >> 11u) & 7u;
  return (((value & 0x7FFu) << EXPONENT_SHIFTS[index]) + EXPONENT_ADDS[index]) & DEPTH_MAX;
}

fn highest(value: u32) -> u32 {
  if (value == 0u) {
    return 0u;
  }
  return 1u << (31u - countLeadingZeros(value));
}

fn read16(index: u32) -> vec2<u32> {
  let address = (index * 2u) & ADDRESS_MASK;
  if (address + 2u > rdram_bytes()) {
    return vec2<u32>(0u);
  }
  let value = halfword(address);
  var bits = hidden[address >> 1u];
  if (bits == CLEAN) {
    bits = (value & 1u) * 3u;
  }
  return vec2<u32>(value, bits);
}

fn read32(index: u32) -> u32 {
  let address = (index * 4u) & ADDRESS_MASK;
  if (address + 4u > rdram_bytes()) {
    return 0u;
  }
  return (halfword(address) << 16u) | halfword(address + 2u);
}

fn read_color(state: u32, pixel: u32, previous: vec3<i32>) -> Read {
  let enabled = flag(state, 6u);
  let address = states[state + 8u];
  let size = states[state + 10u];
  let full = Read(previous, 0xE0, 7u);
  if (size == 0u) {
    return Read(vec3<i32>(0), 0xE0, 7u);
  }
  if (!enabled) {
    return full;
  }
  if (size == 1u) {
    return Read(vec3<i32>(i32(read8(address + pixel))), 0xE0, 7u);
  }
  if (size == 2u) {
    let read = read16((address >> 1u) + pixel);
    let value = i32(read.x);
    var color = vec3<i32>(value >> 8u);
    var coverage = u32((value >> 5u) & 7);
    if (states[state + 11u] == RGBA) {
      color = vec3<i32>((value >> 8u) & 0xF8, (value & 0x7C0) >> 3u, (value & 0x3E) << 2u);
      coverage = (u32(value & 1) << 2u) | read.y;
    }
    return Read(color, i32(coverage << 5u), coverage);
  }
  let value = read32((address >> 2u) + pixel);
  return Read(vec3<i32>(i32(value >> 24u), i32((value >> 16u) & 0xFFu), i32((value >> 8u) & 0xFFu)), i32(value & 0xE0u), (value >> 5u) & 7u);
}

fn write_color(state: u32, pixel: u32, color: vec3<i32>, coverage: u32) {
  let address = states[state + 8u];
  let r = u32(color.x);
  let g = u32(color.y);
  let b = u32(color.z);
  switch states[state + 10u] {
    case 0u: {
      write8(address + pixel, 0u);
    }
    case 1u: {
      let byte = address + pixel;
      write8(byte, select(r, g, (byte & 1u) != 0u));
    }
    case 2u: {
      let index = (address >> 1u) + pixel;
      if (states[state + 11u] == RGBA) {
        let value = ((r & ~7u) << 8u) | ((g & ~7u) << 3u) | ((b & ~7u) >> 2u);
        write16(index, (value | (coverage >> 2u)) & 0xFFFFu, coverage & 3u);
      } else {
        write16(index, ((r << 8u) | (coverage << 5u)) & 0xFFFFu, 0u);
      }
    }
    default: {
      let value = (r << 24u) | (g << 16u) | (b << 8u) | (coverage << 5u);
      write32((address >> 2u) + pixel, value, select(0u, 3u, (g & 1u) != 0u), 0u);
    }
  }
}

fn final_coverage(destination: u32, blend: bool, coverage: u32, memory: u32) -> u32 {
  switch destination {
    case 0u: {
      var sum = coverage - 1u;
      if (blend) {
        sum = coverage + memory;
      }
      return select(sum & 7u, 7u, (sum & 8u) != 0u);
    }
    case 1u: { return (coverage + memory) & 7u; }
    case 2u: { return 7u; }
    default: { return memory; }
  }
}

fn depth_shift(encoded: i32, source: i32) -> Shift {
  return Shift(clamp(encoded - source, 0, 4), clamp(source - encoded, 0, 4));
}

fn depth_test(state: u32, row: Row, latches: ptr<function, Latches>, pixel: u32, z: u32, memory_coverage: u32) -> Outcome {
  let wrapped = ((memory_coverage + (*latches).count) & 8u) != 0u;
  let encoded = i32(row.encoded);
  let antialias = flag(state, 3u);
  let force = flag(state, 14u);
  if (!flag(state, 4u)) {
    let second = select(0xF - encoded, 4, encoded < 0xB);
    (*latches).shift = Shift(0, second);
    (*latches).past_shift = (*latches).shift;
    (*latches).past_slope = 0xF;
    return Outcome(true, force || (!wrapped && antialias), wrapped);
  }
  let read = read16((states[state + 12u] >> 1u) + pixel);
  let stored = read.x;
  let raw = i32(((stored & 3u) << 2u) | read.y);
  (*latches).shift = depth_shift(encoded, raw);
  (*latches).past_shift = depth_shift(encoded, (*latches).past_slope);
  (*latches).past_slope = raw;
  let old = decompress_depth(stored);
  let exponent = stored >> 13u;
  var memory_slope = 1u << (((stored & 3u) << 2u) | read.y);
  var coplanar = false;
  if (exponent < 3u) {
    if (memory_slope == 0x8000u) {
      coplanar = true;
      memory_slope = 0xFFFFu;
    } else {
      memory_slope = max(memory_slope << 1u, 16u >> exponent);
    }
  }
  let unshifted = highest(row.slope | memory_slope);
  let slope = unshifted << 3u;
  let farther = coplanar || z + slope >= old;
  let nearer = coplanar || i32(z) - i32(slope) <= i32(old);
  let front = z < old;
  let maximum = old == DEPTH_MAX;
  var passed = false;
  switch field(state, 10u, 3u) {
    case 0u: {
      passed = maximum || select(nearer, front, wrapped);
    }
    case 1u: {
      if (front && farther && wrapped) {
        let shift = encode_slope(unshifted & 0xFFFFu);
        let factor = ((old >> shift) - (z >> shift)) & 0xFu;
        (*latches).count = ((factor * (*latches).count) >> 3u) & 0xFu;
        passed = true;
      } else {
        passed = maximum || select(nearer, front, wrapped);
      }
    }
    case 2u: {
      passed = front || maximum;
    }
    default: {
      passed = farther && nearer && !maximum;
    }
  }
  return Outcome(passed, force || (!wrapped && antialias && farther), wrapped);
}

fn alpha_test(state: u32, alpha: i32, x: i32, y: i32) -> bool {
  if (!flag(state, 0u)) {
    return true;
  }
  var threshold = i32(states[state + 52u]);
  if (flag(state, 1u)) {
    threshold = noise(x, y, states[state + 203u], 2u) & 0xFF;
  }
  return alpha >= threshold;
}

fn blender_color(state: u32, latches: Latches, cycle: u32, input: u32) -> vec3<i32> {
  switch blender_select(state, cycle, input) {
    case 0u: {
      if (cycle == 0u) {
        return latches.pixel.xyz;
      }
      return latches.blended;
    }
    case 1u: { return latches.memory.color; }
    case 2u: { return state_color(state, 49u).xyz; }
    default: { return state_color(state, 53u).xyz; }
  }
}

struct Factors {
  first: i32,
  second: i32,
  memory: bool,
}

fn factors(state: u32, latches: Latches, cycle: u32) -> Factors {
  var first = 0;
  switch blender_select(state, cycle, 1u) {
    case 0u: { first = latches.pixel.w; }
    case 1u: { first = i32(states[state + 56u]); }
    case 2u: { first = latches.shade_alpha; }
    default: {}
  }
  let input = blender_select(state, cycle, 3u);
  var second = 0;
  switch input {
    case 0u: { second = ~first & 0xFF; }
    case 1u: { second = latches.memory.alpha; }
    case 2u: { second = 0xFF; }
    default: {}
  }
  return Factors(first, second, input == 1u);
}

fn blend_divide(numerator_in: i32, sum: i32) -> i32 {
  let divisor = sum & 0xF;
  let inverse = ~divisor & 0xF;
  let numerator = numerator_in & 0x7FF;
  var result = 0;
  var partial = (inverse + (numerator >> 8u) + 1) & 7;
  for (var bit = 0u; bit < 8u; bit++) {
    let next = (numerator >> (7u - bit)) & 1;
    var total = divisor + (partial << 1u) + next;
    if ((result & (0x100 >> bit)) != 0) {
      total = inverse + (partial << 1u) + next + 1;
    }
    partial = total & 7;
    if ((total & 0x10) != 0) {
      result |= 1 << (7u - bit);
    }
  }
  return result;
}

fn blend(first: vec3<i32>, second: vec3<i32>, weights: Factors, shift: Shift, divided: bool) -> vec3<i32> {
  var a = weights.first >> 3u;
  var b = weights.second >> 3u;
  if (weights.memory) {
    a = (a >> u32(shift.first)) & 0x3C;
    b = (b >> u32(shift.second)) | 3;
  }
  let sum = ((a & ~3) + (b & ~3) + 4) >> 2u;
  var output: vec3<i32>;
  for (var channel = 0; channel < 3; channel++) {
    let total = first[channel] * a + second[channel] * (b + 1);
    if (divided) {
      output[channel] = blend_divide(total >> 2u, sum);
    } else {
      output[channel] = (total >> 5u) & 0xFF;
    }
  }
  return output;
}

fn dither_color(mode: u32, color: vec3<i32>, value: i32) -> vec3<i32> {
  var output = color;
  for (var channel = 0u; channel < 3u; channel++) {
    var threshold = value;
    if (mode == 2u) {
      threshold = (value >> (3u * channel)) & 7;
    }
    let component = output[channel];
    let raised = select((component & 0xF8) + 8, 255, component > 247);
    if (threshold < (component & 7)) {
      output[channel] = raised;
    }
  }
  return output;
}

fn blend_cycle(state: u32, latches: Latches, cycle: u32, color_dither: i32, outcome: Outcome, shift: Shift) -> vec3<i32> {
  var color: vec3<i32>;
  if (!flag(state, 7u) || outcome.wrapped) {
    let reject = blender_select(state, cycle, 1u) == 0u && blender_select(state, cycle, 3u) == 0u && latches.pixel.w >= 0xFF;
    if (!outcome.blend || reject) {
      color = blender_color(state, latches, cycle, 0u);
    } else {
      color = blend(
        blender_color(state, latches, cycle, 0u),
        blender_color(state, latches, cycle, 2u),
        factors(state, latches, cycle),
        shift,
        !flag(state, 14u),
      );
    }
  } else {
    color = blender_color(state, latches, cycle, 2u);
  }
  let mode = field(state, 38u, 3u);
  if (mode == 3u) {
    return color;
  }
  return dither_color(mode, color, color_dither);
}

fn write_pixel(state: u32, row: Row, latches: Latches, pixel: u32, color: vec3<i32>, outcome: Outcome, memory_coverage: u32, z: u32) {
  let coverage = final_coverage(field(state, 8u, 3u), outcome.blend, latches.count, memory_coverage);
  write_color(state, pixel, color, coverage);
  if (flag(state, 5u)) {
    let index = (states[state + 12u] >> 1u) + pixel;
    write16(index, (compress_depth(z) | (row.encoded >> 2u)) & 0xFFFFu, row.encoded & 3u);
  }
}

fn delta_of(current: i32, next: i32) -> i32 {
  let difference = ((next << 15u) >> 15u) - ((current << 15u) >> 15u);
  if ((difference & 0x20000) != 0) {
    return ~difference & 0x1FFFF;
  }
  return difference;
}

fn detail_of(current: vec2<i32>, next: vec2<i32>, previous: i32) -> i32 {
  let largest = max(max(delta_of(current.x, next.x), delta_of(current.y, next.y)), previous);
  let far = select(0, 0x4000, (largest & 0x1C000) != 0);
  return (largest & 0x7FFF) | far;
}

fn is_clamped(value: vec2<i32>) -> bool {
  return ((value.x | value.y) & 0x60000) != 0;
}

fn level_of(state: u32, valid: bool, lod: i32, levels: u32) -> Level {
  let sharpen = flag(state, 49u);
  let plain = !sharpen && !flag(state, 50u);
  let sharpened = select(0, 0x100, sharpen);
  if (valid && (lod & 0x4000) == 0 && lod < 32) {
    let distant = levels == 0u;
    var fraction = 0;
    if (!plain) {
      fraction = (max(lod, i32(states[state + 202u])) << 3u) | sharpened;
    } else if (distant) {
      fraction = 0xFF;
    }
    return Level(0u, true, distant, fraction);
  }
  if (valid && (lod & 0x4000) == 0) {
    let tile = firstLeadingBit(max(u32((lod >> 5u) & 0xFF), 1u));
    let distant = levels == 0u || (lod & 0x6000) != 0 || tile >= levels;
    var fraction = ((lod << 3u) >> tile) & 0xFF;
    if (plain && distant) {
      fraction = 0xFF;
    }
    return Level(tile, false, distant, fraction);
  }
  return Level(0u, false, true, 0xFF);
}

fn lod_one(state: u32, current: vec2<i32>, other: vec2<i32>, levels: u32) -> Level {
  let valid = !is_clamped(current) && !is_clamped(other);
  return level_of(state, valid, detail_of(current, other, 0), levels);
}

fn lod_two(state: u32, current: vec2<i32>, first: vec2<i32>, second: vec2<i32>, levels: u32) -> Level {
  let valid = !is_clamped(current) && !is_clamped(first) && !is_clamped(second);
  return level_of(state, valid, detail_of(current, second, detail_of(current, first, 0)), levels);
}

fn base_tile(primitive: u32, level: Level, levels: u32) -> u32 {
  return primitive + select(level.tile, levels, level.distant);
}

fn level_tile(state: u32, primitive: u32, level: Level, levels: u32) -> u32 {
  let detail = flag(state, 50u) && !level.magnify;
  return (base_tile(primitive, level, levels) + select(0u, 1u, detail)) & 7u;
}

fn level_second(state: u32, primitive: u32, level: Level, levels: u32) -> u32 {
  let first = level_tile(state, primitive, level, levels);
  let base = base_tile(primitive, level, levels);
  var second = first + 1u;
  if (flag(state, 50u)) {
    second = base + select(2u, 1u, level.distant || level.magnify);
  } else if (level.distant || (!flag(state, 49u) && level.magnify)) {
    second = first;
  }
  return second & 7u;
}

fn offset3(base: vec3<i32>, step: vec3<i32>, factor: i32) -> vec3<i32> {
  return base + step * factor;
}

fn current_positions(position: vec3<i32>, step: vec3<i32>, following: bool, start: vec3<i32>, signals: Signals) -> Positions {
  if (following && signals.end && signals.long) {
    return Positions(start, offset3(start, step, 1));
  }
  if (following) {
    let back = (signals.before_end && signals.long) || (signals.end && signals.middle);
    return Positions(offset3(position, step, 1), offset3(position, step, select(2, -1, back)));
  }
  return Positions(offset3(position, step, 1), offset3(position, step, 2));
}

fn next_positions(position: vec3<i32>, step: vec3<i32>, following: bool, start: vec3<i32>, signals: Signals) -> Positions {
  if (following && signals.next) {
    if (signals.long) {
      return Positions(offset3(start, step, 1), offset3(start, step, 2));
    }
    if (signals.middle) {
      return Positions(start, offset3(start, step, 1));
    }
    return Positions(offset3(position, step, 1), offset3(position, step, select(2, -1, signals.short)));
  }
  return current_positions(position, step, following, start, signals);
}

fn values_at(row: Row, index: i32) -> array<i32, 8> {
  var values = row.values;
  for (var channel = 0u; channel < 8u; channel++) {
    values[channel] = values[channel] + row.step[channel] * index;
  }
  return values;
}

fn texture_of(values: array<i32, 8>) -> vec3<i32> {
  return vec3<i32>(values[5], values[6], values[7]);
}

fn texture_step(row: Row) -> vec3<i32> {
  return vec3<i32>(row.step[5], row.step[6], row.step[7]);
}

fn signals_at(row: Row, index: i32) -> Signals {
  let long = row.span_length > 7;
  return Signals(long, row.span_length == 7, row.span_length == 6, index == row.length, index + 1 == row.length, false);
}

fn signals_shifted(row: Row, index: i32) -> Signals {
  let long = row.span_length > 7;
  return Signals(long, row.span_length == 7, row.span_length == 6, index + 1 == row.length, index + 2 == row.length, index == row.length);
}

fn pixel_of(state: u32, x: i32, y: i32) -> u32 {
  return u32(i32(states[state + 9u]) * y + x);
}

fn coverage_at(row: Row, index: i32) -> Coverage {
  if (index > row.length) {
    return decode_coverage(0u);
  }
  return decode_coverage(coverage_mask(row.span, draws[row.draw + 1u] != 0u, row.right + index * row.direction));
}

fn one_cycle_level(row: Row, ahead: vec2<i32>, far: vec3<i32>) -> Level {
  return lod_one(row.state, ahead, divide_position(row.state, far), row.levels);
}

fn shade_one(row: Row, index: i32, carry: Carry) -> Carry {
  let state = row.state;
  let x = row.right + index * row.direction;
  let y = row.y;
  let values = values_at(row, index);
  let step = texture_step(row);
  let position = texture_of(values);
  let around = current_positions(position, step, row.following, row.start, signals_at(row, index));
  let ahead = divide_position(state, around.first);
  let current = divide_position(state, position);
  let complete = uses_texel1(state, 1u);
  let enabled = flag(state, 48u);
  let detailed = enabled || uses_lod_fraction(state, 1u);
  var inputs: Inputs;
  inputs.combined = carry.combined;
  if (complete) {
    if (index == 0) {
      var tile = row.tile;
      if (detailed) {
        let level = one_cycle_level(row, ahead, around.second);
        inputs.lod_fraction = level.fraction;
        if (enabled) {
          tile = level_tile(state, row.tile, level, row.levels);
        }
      }
      inputs.texel0 = texel_at(state, row.slot, current, tile, 0u, vec4<i32>(0));
    } else {
      let previous = texture_of(values_at(row, index - 1));
      let before = current_positions(previous, step, row.following, row.start, signals_at(row, index - 1));
      var tile = row.tile;
      if (detailed) {
        let next = next_positions(offset3(previous, step, 1), step, row.following, row.start, signals_shifted(row, index - 1));
        let level = one_cycle_level(row, divide_position(state, next.first), next.second);
        inputs.lod_fraction = level.fraction;
        if (enabled) {
          tile = level_tile(state, row.tile, level, row.levels);
        }
      }
      inputs.texel0 = texel_at(state, row.slot, divide_position(state, before.first), tile, 0u, vec4<i32>(0));
    }
    var next_tile = row.tile;
    if (detailed && enabled) {
      let next = next_positions(offset3(position, step, 1), step, row.following, row.start, signals_shifted(row, index));
      next_tile = level_tile(state, row.tile, one_cycle_level(row, divide_position(state, next.first), next.second), row.levels);
    }
    inputs.texel1 = texel_at(state, row.slot, ahead, next_tile, 0u, vec4<i32>(0));
  } else {
    var tile = row.tile;
    if (detailed) {
      let level = one_cycle_level(row, ahead, around.second);
      inputs.lod_fraction = level.fraction;
      if (enabled) {
        tile = level_tile(state, row.tile, level, row.levels);
      }
    }
    inputs.texel0 = texel_at(state, row.slot, current, tile, 0u, vec4<i32>(0));
  }
  let coverage = coverage_at(row, index);
  inputs.shade = correct_shade(row, values, coverage);
  let z = correct_depth(row, values[DEPTH], coverage);
  let dither = dither_at(state, 0u, x, y);
  inputs.noise = dither.noise;
  var latches: Latches;
  latches.count = coverage.count;
  combine_final(state, &inputs, &latches, dither.alpha);
  let pixel = pixel_of(state, x, y);
  let read = read_color(state, pixel, carry.memory.color);
  latches.memory = read;
  latches.past_slope = carry.past_slope;
  let outcome = depth_test(state, row, &latches, pixel, z, read.coverage);
  if (outcome.passed && alpha_test(state, latches.pixel.w, x, y)) {
    let shown = select(coverage.center, latches.count != 0u, flag(state, 3u));
    if (shown) {
      let color = blend_cycle(state, latches, 0u, dither.color, outcome, latches.shift);
      write_pixel(state, row, latches, pixel, color, outcome, read.coverage, z);
    }
  }
  return Carry(inputs.combined, read, latches.past_slope);
}

struct Next {
  first: vec4<i32>,
  second: vec4<i32>,
  fraction: i32,
}

fn two_cycle_level(row: Row, current: vec2<i32>, position: vec3<i32>) -> Level {
  let next = divide_position(row.state, offset3(position, texture_step(row), 1));
  let below = divide_position(row.state, offset3(position, row.below, 1));
  return lod_two(row.state, current, next, below, row.levels);
}

struct Fetch {
  first: vec2<i32>,
  tile: u32,
  second: vec2<i32>,
  second_tile: u32,
  cycle: u32,
  fraction: i32,
}

fn two_cycle_initial(row: Row) -> Fetch {
  let state = row.state;
  let enabled = flag(state, 48u);
  let detailed = enabled || uses_lod_fraction(state, 0u) || uses_lod_fraction(state, 1u);
  let position = texture_of(row.values);
  let current = divide_position(state, position);
  var tile = row.tile;
  var second = (row.tile + 1u) & 7u;
  var fraction = 0;
  if (detailed) {
    let level = two_cycle_level(row, current, position);
    fraction = level.fraction;
    if (enabled) {
      tile = level_tile(state, row.tile, level, row.levels);
      second = level_second(state, row.tile, level, row.levels);
    }
  }
  return Fetch(current, tile, current, second, 1u, fraction);
}

fn two_cycle_next(row: Row, index: i32) -> Fetch {
  let state = row.state;
  let enabled = flag(state, 48u);
  let detailed = enabled || uses_lod_fraction(state, 0u) || uses_lod_fraction(state, 1u);
  let step = texture_step(row);
  let advanced = offset3(texture_of(values_at(row, index)), step, 1);
  let ahead = divide_position(state, advanced);
  var tile = row.tile;
  var fraction = 0;
  if (row.following && index == row.length && row.span_length >= 3) {
    let second = divide_position(state, row.start);
    let under = divide_position(state, offset3(row.start, row.below, 1));
    var last = row.tile;
    if (detailed) {
      let level = lod_one(state, second, under, row.levels);
      fraction = level.fraction;
      if (enabled) {
        tile = level_tile(state, row.tile, level, row.levels);
        let beside = divide_position(state, offset3(row.start, step, 1));
        last = level_tile(state, row.tile, lod_two(state, second, under, beside, row.levels), row.levels);
      }
    }
    return Fetch(ahead, tile, second, last, 0u, fraction);
  }
  var second_tile = (row.tile + 1u) & 7u;
  if (detailed) {
    let level = two_cycle_level(row, ahead, advanced);
    fraction = level.fraction;
    if (enabled) {
      tile = level_tile(state, row.tile, level, row.levels);
      second_tile = level_second(state, row.tile, level, row.levels);
    }
  }
  return Fetch(ahead, tile, ahead, second_tile, 1u, fraction);
}

fn two_cycle_fetch(row: Row, index: i32) -> Fetch {
  if (index < 0) {
    return two_cycle_initial(row);
  }
  return two_cycle_next(row, index);
}

fn fetch_texels(row: Row, fetch: Fetch) -> Next {
  let first = texel_at(row.state, row.slot, fetch.first, fetch.tile, 0u, vec4<i32>(0));
  return Next(first, texel_at(row.state, row.slot, fetch.second, fetch.second_tile, fetch.cycle, first), fetch.fraction);
}

fn shade_two(row: Row, index: i32, carry: Carry) -> Carry {
  let state = row.state;
  let x = row.right + index * row.direction;
  let y = row.y;
  var pair: array<Next, 2>;
  for (var k = 0; k < 2; k++) {
    pair[k] = fetch_texels(row, two_cycle_fetch(row, index - 1 + k));
  }
  let previous = pair[0];
  let next = pair[1];
  let values = values_at(row, index);
  let coverage = coverage_at(row, index);
  let shade = correct_shade(row, values, coverage);
  let earlier = dither_at(state, 1u, select(x - row.direction, x, index == 0), y);
  var latches: Latches;
  var inputs: Inputs;
  inputs.combined = carry.combined;
  inputs.texel0 = previous.first;
  inputs.texel1 = previous.second;
  inputs.shade = shade;
  inputs.lod_fraction = previous.fraction;
  inputs.noise = earlier.noise;
  combine_first(state, &inputs, &latches, earlier.alpha, coverage.count);
  let dither = dither_at(state, 1u, x, y);
  inputs.noise = dither.noise;
  inputs.texel0 = previous.second;
  inputs.texel1 = next.first;
  let z = correct_depth(row, values[DEPTH], coverage);
  latches.count = coverage.count;
  combine_final(state, &inputs, &latches, dither.alpha);
  let pixel = pixel_of(state, x, y);
  let read = read_color(state, pixel, carry.memory.color);
  latches.past_slope = carry.past_slope;
  var outcome = depth_test(state, row, &latches, pixel, z, read.coverage);
  let shown = select(coverage.center, latches.count > 0u, flag(state, 3u));
  outcome.passed = outcome.passed && shown;
  if (outcome.passed) {
    latches.memory = carry.memory;
    latches.blended = blend(
      blender_color(state, latches, 0u, 0u),
      blender_color(state, latches, 0u, 2u),
      factors(state, latches, 0u),
      latches.past_shift,
      false,
    );
  }
  latches.memory = read;
  let following = values_at(row, index + 1);
  let next_coverage = coverage_at(row, index + 1);
  inputs.shade = correct_shade(row, following, next_coverage);
  inputs.texel0 = next.first;
  inputs.texel1 = next.second;
  inputs.lod_fraction = next.fraction;
  let combined = inputs.combined;
  let alpha = combine_first(state, &inputs, &latches, dither.alpha, next_coverage.count);
  if (outcome.passed && alpha_test(state, alpha, x, y)) {
    let color = blend_cycle(state, latches, 1u, dither.color, outcome, latches.shift);
    write_pixel(state, row, latches, pixel, color, outcome, read.coverage, z);
  }
  return Carry(combined, read, latches.past_slope);
}

fn row_of(draw: u32, span: u32, y: i32) -> Row {
  var row: Row;
  let state = draws[draw] * STATE_WORDS;
  row.draw = draw;
  row.state = state;
  row.span = span;
  row.slot = draws[draw + 35u];
  row.y = y;
  let flip = draws[draw + 1u] != 0u;
  row.direction = select(-1, 1, flip);
  let left = i32(spans[span + 1u]);
  let right = i32(spans[span + 2u]);
  let unclipped = i32(spans[span + 3u]);
  row.right = right;
  for (var channel = 0u; channel < 8u; channel++) {
    let step = i32(draws[draw + 8u + channel]);
    row.step[channel] = select(-step, step, flip);
    row.correct_x[channel] = i32(draws[draw + 16u + channel]);
    row.correct_y[channel] = i32(draws[draw + 24u + channel]);
    row.values[channel] = i32(spans[span + 13u + channel]);
  }
  row.slope = draws[draw + 7u];
  if (flag(state, 2u)) {
    row.step[DEPTH] = 0;
    row.correct_x[DEPTH] = 0;
    row.correct_y[DEPTH] = 0;
    row.slope = states[state + 61u];
    row.values[DEPTH] = i32(states[state + 60u]);
  }
  row.encoded = encode_slope(row.slope);
  var skipped = unclipped - right;
  row.length = right - left;
  if (flip) {
    row.length = left - right;
    skipped = right - unclipped;
  }
  skipped &= 0xFFF;
  for (var channel = 0u; channel < 8u; channel++) {
    row.values[channel] = row.values[channel] + row.step[channel] * skipped;
  }
  row.span_length = row.length + skipped;
  let first = i32(draws[draw + 2u]);
  let rows = i32(draws[draw + 3u]);
  let next = span + SPAN_WORDS;
  row.following = y + 1 < first + rows && spans[next] != 0u;
  if (row.following) {
    row.start = vec3<i32>(i32(spans[next + 18u]), i32(spans[next + 19u]), i32(spans[next + 20u]));
  }
  row.tile = draws[draw + 5u];
  row.levels = draws[draw + 6u];
  row.below = vec3<i32>(i32(draws[draw + 32u]), i32(draws[draw + 33u]), i32(draws[draw + 34u]));
  return row;
}
`;
