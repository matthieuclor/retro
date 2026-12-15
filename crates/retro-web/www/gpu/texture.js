export const TEXTURE_WGSL = /* wgsl */ `
struct Clamped {
  value: i32,
  fraction: i32,
}

struct Coupled {
  value: i32,
  next: i32,
}

struct Shifted {
  value: i32,
  maximum: bool,
}

fn axis_bits(axis: Axis) -> i32 {
  return (0xFFFF >> (16u - axis.mask)) & 0x3FF;
}

fn axis_wrap(axis: Axis, coordinate: i32) -> i32 {
  return (coordinate >> min(axis.mask, 10u)) & 1;
}

fn axis_shifted(axis: Axis, coordinate: i32) -> Shifted {
  let shifted = axis_shift(axis, coordinate);
  return Shifted(shifted, (shifted >> 3u) >= axis.high);
}

fn axis_clamp(axis: Axis, coordinate: i32, maximum: bool) -> Clamped {
  let fraction = coordinate & 0x1F;
  if (!(axis.clamp || axis.mask == 0u)) {
    return Clamped(coordinate >> 5u, fraction);
  }
  if (maximum) {
    return Clamped(((axis.high >> 2u) - (axis.low >> 2u)) & 0x3FF, 0);
  }
  if ((coordinate & 0x10000) == 0) {
    return Clamped(coordinate >> 5u, fraction);
  }
  return Clamped(0, 0);
}

fn axis_coupled(axis: Axis, coordinate: i32, limit: i32) -> Coupled {
  if (axis.mask == 0u) {
    return Coupled(coordinate, 1);
  }
  let bits = axis_bits(axis);
  let masked = axis_mask(axis, coordinate);
  if (!axis.mirror) {
    return Coupled(masked, select(1, -(masked & limit), masked == bits));
  }
  let wrap = axis_wrap(axis, coordinate);
  return Coupled(masked, select(1 - (wrap << 1u), 0, ((masked - wrap) & bits) == bits));
}

fn tmem_byte(slot: u32, address: u32) -> u32 {
  let word = tmem_word(slot, address >> 1u);
  return select(word >> 8u, word & 0xFFu, (address & 1u) != 0u);
}

fn tmem_nibble(slot: u32, address: u32, s: i32) -> u32 {
  let byte = tmem_byte(slot, address);
  return select(byte >> 4u, byte & 0xFu, (s & 1) != 0);
}

fn tile_base(tile: TileInfo, t: i32) -> u32 {
  return tile.line * u32(t & 0xFF) + tile.address;
}

fn byte_swap(t: i32) -> u32 {
  return select(0u, 4u, (t & 1) != 0);
}

fn word_swap(t: i32) -> u32 {
  return select(0u, 2u, (t & 1) != 0);
}

fn byte_address(tile: TileInfo, s: i32, t: i32) -> u32 {
  return ((tile_base(tile, t) << 3u) + u32(s)) ^ byte_swap(t);
}

fn nibble_address(tile: TileInfo, s: i32, t: i32) -> u32 {
  return (((tile_base(tile, t) << 4u) + u32(s)) >> 1u) ^ byte_swap(t);
}

fn word_address(tile: TileInfo, s: i32, t: i32) -> u32 {
  return ((tile_base(tile, t) << 2u) + u32(s)) ^ word_swap(t);
}

fn replicate5(value: u32) -> i32 {
  return i32((value << 3u) | ((value >> 2u) & 7u));
}

fn rgba16(color: u32) -> vec4<i32> {
  return vec4<i32>(
    replicate5(color >> 11u),
    replicate5((color >> 6u) & 0x1Fu),
    replicate5((color >> 1u) & 0x1Fu),
    select(0, 0xFF, (color & 1u) != 0u),
  );
}

fn ia16(color: u32) -> vec4<i32> {
  let intensity = i32(color >> 8u);
  return vec4<i32>(intensity, intensity, intensity, i32(color & 0xFFu));
}

fn pair16(color: u32) -> vec4<i32> {
  let high = i32(color >> 8u);
  let low = i32(color & 0xFFu);
  return vec4<i32>(high, low, high, low);
}

fn texel(slot: u32, tile: TileInfo, s: i32, t: i32, chroma: i32) -> vec4<i32> {
  let format = tile.format;
  let size = tile.size;
  if ((format == RGBA || format == 4u) && size == 0u) {
    let value = i32(tmem_nibble(slot, nibble_address(tile, s, t) & 0xFFFu, s));
    return vec4<i32>(value * 0x11);
  }
  if ((format == RGBA || format == COLOR_INDEX || format == 4u) && size == 1u) {
    return vec4<i32>(i32(tmem_byte(slot, byte_address(tile, s, t) & 0xFFFu)));
  }
  if (format == RGBA && size == 2u) {
    return rgba16(tmem_word(slot, word_address(tile, s, t) & 0x7FFu));
  }
  if (format == RGBA && size == 3u) {
    let index = word_address(tile, s, t) & 0x3FFu;
    let high = tmem_word(slot, index);
    let low = tmem_word(slot, index | UPPER);
    return vec4<i32>(i32(high >> 8u), i32(high & 0xFFu), i32(low >> 8u), i32(low & 0xFFu));
  }
  if (format == YUV && size < 2u) {
    var value = i32(tmem_byte(slot, byte_address(tile, s, t) & 0x7FFu));
    if (size == 0u) {
      value = (value & 0xF0) | (value >> 4u);
    }
    return vec4<i32>(value - 0x80, value - 0x80, value, value);
  }
  if (format == YUV) {
    let raw = (tile_base(tile, t) << 3u) + u32(s);
    let shifted = raw + u32(chroma);
    let colors = tmem_word(slot, ((shifted >> 1u) ^ word_swap(t)) & 0x3FFu);
    let u = i32(colors >> 8u) - 0x80;
    let v = i32(colors & 0xFFu) - 0x80;
    let luma = ((raw ^ byte_swap(t)) & 0x7FFu) | 0x800u;
    if (size == 2u || (s & 1) != 0) {
      let y = i32(tmem_byte(slot, luma));
      return vec4<i32>(u, v, y, y);
    }
    let y = tmem_word(slot, (((raw >> 1u) ^ word_swap(t)) & 0x3FFu) | UPPER);
    let high = i32(y >> 8u);
    return vec4<i32>(u, v, high, (high & 0xF) | i32(y & 0xF0u));
  }
  if (format == COLOR_INDEX && size == 0u) {
    let value = tmem_nibble(slot, nibble_address(tile, s, t) & 0xFFFu, s);
    return vec4<i32>(i32(((tile.palette << 4u) & 0xFFu) | value));
  }
  if (format == INTENSITY_ALPHA && size == 0u) {
    let value = tmem_nibble(slot, nibble_address(tile, s, t) & 0xFFFu, s);
    let bits = value & 0xEu;
    let intensity = i32((bits << 4u) | (bits << 1u) | (bits >> 2u));
    return vec4<i32>(intensity, intensity, intensity, select(0, 0xFF, (value & 1u) != 0u));
  }
  if (format == INTENSITY_ALPHA && size == 1u) {
    let value = tmem_byte(slot, byte_address(tile, s, t) & 0xFFFu);
    let intensity = i32((value & 0xF0u) | (value >> 4u));
    return vec4<i32>(intensity, intensity, intensity, i32(value & 0xFu) * 0x11);
  }
  if (format == INTENSITY_ALPHA && size == 2u) {
    return ia16(tmem_word(slot, word_address(tile, s, t) & 0x7FFu));
  }
  return pair16(tmem_word(slot, word_address(tile, s, t) & 0x7FFu));
}

fn palette_index(slot: u32, tile: TileInfo, s: i32, t: i32) -> u32 {
  let format = tile.format;
  let size = tile.size;
  let byte = tmem_byte(slot, byte_address(tile, s, t) & 0x7FFu);
  if (format == YUV && size == 0u) {
    return byte >> 4u;
  }
  if (format == YUV || size == 1u) {
    return byte;
  }
  if (size == 0u) {
    return (tile.palette << 4u) | tmem_nibble(slot, nibble_address(tile, s, t) & 0x7FFu, s);
  }
  return tmem_word(slot, word_address(tile, s, t) & 0x3FFu) >> 8u;
}

fn lookup(slot: u32, index: u32, bank: u32, swap: bool, intensity: bool) -> vec4<i32> {
  let entry = ((index << 2u) | bank) ^ select(0u, 3u, swap);
  let color = tmem_word(slot, UPPER | (entry & 0x3FFu));
  if (intensity) {
    return ia16(color);
  }
  return rgba16(color);
}

struct Quad {
  a: vec4<i32>,
  b: vec4<i32>,
  c: vec4<i32>,
  d: vec4<i32>,
}

fn swap_upper(quad: Quad) -> Quad {
  return Quad(
    vec4<i32>(quad.a.xy, quad.d.zw),
    vec4<i32>(quad.b.xy, quad.c.zw),
    vec4<i32>(quad.c.xy, quad.b.zw),
    vec4<i32>(quad.d.xy, quad.a.zw),
  );
}

fn quad(state: u32, slot: u32, tile: TileInfo, s: i32, sd_in: i32, t: i32, td_in: i32, upper: bool, upper_rg: bool) -> Quad {
  let tlut = flag(state, 47u);
  let filtered = flag(state, 45u);
  let sd = select(0, sd_in, filtered);
  let td = select(0, td_in, filtered);
  let next = (t & 0xFF) + td;
  let yuv = tile.format == YUV;
  let packed = yuv && tile.size < 2u;
  if (!tlut && !yuv) {
    return Quad(texel(slot, tile, s, t, 0), texel(slot, tile, s + sd, t, 0), texel(slot, tile, s, next, 0), texel(slot, tile, s + sd, next, 0));
  }
  var result: Quad;
  if (!tlut) {
    if (packed) {
      result = Quad(texel(slot, tile, s, t, 0), texel(slot, tile, s + sd * 2, t, 0), texel(slot, tile, s, next, 0), texel(slot, tile, s + sd * 2, next, 0));
    } else {
      return Quad(texel(slot, tile, s, t, 0), texel(slot, tile, s + sd, t, sd), texel(slot, tile, s, next, 0), texel(slot, tile, s + sd, next, sd));
    }
  } else {
    let step = select(sd, sd * 2, yuv);
    let intensity = flag(state, 46u);
    result = Quad(
      lookup(slot, palette_index(slot, tile, s, t), 0u, upper_rg, intensity),
      lookup(slot, palette_index(slot, tile, s + step, t), 1u, upper_rg, intensity),
      lookup(slot, palette_index(slot, tile, s, next), 2u, upper_rg, intensity),
      lookup(slot, palette_index(slot, tile, s + step, next), 3u, upper_rg, intensity),
    );
  }
  if (upper != upper_rg) {
    return swap_upper(result);
  }
  return result;
}

fn signed9(value: i32) -> i32 {
  return (value << 23u) >> 23u;
}

fn convert_color(state: u32, uv: vec4<i32>, y: i32) -> vec4<i32> {
  let k0 = i32(states[state + 198u]);
  let k1 = i32(states[state + 199u]);
  let k2 = i32(states[state + 200u]);
  let k3 = i32(states[state + 201u]);
  return vec4<i32>(
    y + ((k0 * uv.y + 0x80) >> 8u),
    y + ((k1 * uv.x + k2 * uv.y + 0x80) >> 8u),
    y + ((k3 * uv.x + 0x80) >> 8u),
    y,
  );
}

fn interpolate(q: Quad, s: vec4<i32>, t: i32, upper: vec4<bool>, center: vec4<bool>, converting: bool, factors: vec3<i32>) -> vec4<i32> {
  let x = q.a;
  let y = q.b;
  let z = q.c;
  let w = q.d;
  let middle = ((~w + x) << vec4<u32>(6u)) + vec4<i32>(0xC0);
  if (!converting) {
    let centered = w + ((((y + z) << vec4<u32>(6u)) - (w << vec4<u32>(7u)) + middle) >> vec4<u32>(8u));
    let high = w + (((vec4<i32>(0x20) - s) * (z - w) + vec4<i32>(0x20 - t) * (y - w) + vec4<i32>(0x10)) >> vec4<u32>(5u));
    let low = x + ((s * (y - x) + vec4<i32>(t) * (z - x) + vec4<i32>(0x10)) >> vec4<u32>(5u));
    return select(select(low, high, upper), centered, center);
  }
  let fx = vec4<i32>(factors.x);
  let fy = vec4<i32>(factors.y);
  let upper_sum = fx * (z - w) + fy * (y - w);
  let rounded = select(fx * (y - x) + fy * (z - x), upper_sum, upper) + vec4<i32>(0x80);
  let total = select(rounded, upper_sum + middle, center);
  return vec4<i32>(factors.z) + (total >> vec4<u32>(8u));
}

fn sample(state: u32, slot: u32, coordinates: vec2<i32>, index: u32, cycle: u32, previous: vec4<i32>) -> vec4<i32> {
  let tile = tile_info(state, index & 7u);
  let s_shift = axis_shifted(tile.s, coordinates.x);
  let t_shift = axis_shifted(tile.t, coordinates.y);
  let s = axis_relative(tile.s, s_shift.value);
  let t = axis_relative(tile.t, t_shift.value);
  let bilerp = flag(state, select(43u, 42u, cycle == 1u));
  let converting = cycle == 1u && flag(state, 41u);
  let signed = vec4<i32>(signed9(previous.x), signed9(previous.y), signed9(previous.z), previous.w);
  if (!(flag(state, 45u) || flag(state, 47u))) {
    let ss = axis_mask(tile.s, axis_clamp(tile.s, s, s_shift.maximum).value);
    let tt = axis_mask(tile.t, axis_clamp(tile.t, t, t_shift.maximum).value);
    if (bilerp) {
      if (converting) {
        return vec4<i32>(previous.z);
      }
      let value = texel(slot, tile, ss, tt, 0);
      return vec4<i32>(value.x & 0x1FF, value.y & 0x1FF, value.z, value.w);
    }
    var value = signed;
    if (!converting) {
      value = texel(slot, tile, ss, tt, 0);
    }
    let color = convert_color(state, value, value.z);
    return vec4<i32>(color.x & 0x1FF, color.y & 0x1FF, color.z & 0x1FF, value.z & 0x1FF);
  }
  let s_clamped = axis_clamp(tile.s, s, s_shift.maximum);
  let t_clamped = axis_clamp(tile.t, t, t_shift.maximum);
  let s_coupled = axis_coupled(tile.s, s_clamped.value, 0x3FF);
  let t_coupled = axis_coupled(tile.t, t_clamped.value, 0xFF);
  let s_fraction = s_clamped.fraction;
  let t_fraction = t_clamped.fraction;
  let upper = ((s_fraction + t_fraction) & 0x20) != 0;
  var rg_fraction = s_fraction;
  if (tile.format == YUV) {
    rg_fraction = (s_fraction >> 1u) | ((s_coupled.value & 1) << 4u);
  }
  let upper_rg = ((rg_fraction + t_fraction) & 0x20) != 0;
  var texels = Quad(signed, signed, signed, signed);
  if (bilerp || !converting) {
    texels = quad(state, slot, tile, s_coupled.value, s_coupled.next, t_coupled.value, t_coupled.next, upper, upper_rg);
  }
  var color: vec4<i32>;
  if (bilerp) {
    let mid = flag(state, 44u) && t_fraction == 0x10;
    let fractions = vec4<i32>(rg_fraction, rg_fraction, s_fraction, s_fraction);
    let uppers = vec4<bool>(upper_rg, upper_rg, upper, upper);
    let centers = vec4<bool>(mid) & (fractions == vec4<i32>(0x10));
    color = interpolate(texels, fractions, t_fraction, uppers, centers, converting, signed.xyz);
  } else {
    let rg = select(texels.a, texels.d, upper_rg);
    let ba = select(texels.a, texels.d, upper);
    color = convert_color(state, rg, ba.z);
  }
  return color & vec4<i32>(0x1FF);
}

fn texel_at(state: u32, slot: u32, coordinates: vec2<i32>, index: u32, cycle: u32, previous: vec4<i32>) -> vec4<i32> {
  return sample(state, slot, vec2<i32>(saturate(coordinates.x), saturate(coordinates.y)), index, cycle, previous);
}
`;
