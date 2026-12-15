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

fn axis_bits(state: u32, tile: u32, axis: u32) -> i32 {
  return (0xFFFF >> (16u - tile_word(state, tile, axis + 2u))) & 0x3FF;
}

fn axis_wrap(state: u32, tile: u32, axis: u32, coordinate: i32) -> i32 {
  return (coordinate >> min(tile_word(state, tile, axis + 2u), 10u)) & 1;
}

fn axis_shifted(state: u32, tile: u32, axis: u32, coordinate: i32) -> Shifted {
  let shifted = axis_shift(state, tile, axis, coordinate);
  return Shifted(shifted, (shifted >> 3u) >= i32(tile_word(state, tile, axis + 5u)));
}

fn axis_clamp(state: u32, tile: u32, axis: u32, coordinate: i32, maximum: bool) -> Clamped {
  let fraction = coordinate & 0x1F;
  let clamping = tile_word(state, tile, axis) != 0u;
  let mask = tile_word(state, tile, axis + 2u);
  if (!(clamping || mask == 0u)) {
    return Clamped(coordinate >> 5u, fraction);
  }
  if (maximum) {
    let high = i32(tile_word(state, tile, axis + 5u));
    let low = i32(tile_word(state, tile, axis + 4u));
    return Clamped(((high >> 2u) - (low >> 2u)) & 0x3FF, 0);
  }
  if ((coordinate & 0x10000) == 0) {
    return Clamped(coordinate >> 5u, fraction);
  }
  return Clamped(0, 0);
}

fn axis_coupled(state: u32, tile: u32, axis: u32, coordinate: i32, limit: i32) -> Coupled {
  if (tile_word(state, tile, axis + 2u) == 0u) {
    return Coupled(coordinate, 1);
  }
  let bits = axis_bits(state, tile, axis);
  let masked = axis_mask(state, tile, axis, coordinate);
  if (tile_word(state, tile, axis + 1u) == 0u) {
    return Coupled(masked, select(1, -(masked & limit), masked == bits));
  }
  let wrap = axis_wrap(state, tile, axis, coordinate);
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

fn tile_base(state: u32, tile: u32, t: i32) -> u32 {
  return tile_word(state, tile, 2u) * u32(t & 0xFF) + tile_word(state, tile, 3u);
}

fn byte_swap(t: i32) -> u32 {
  return select(0u, 4u, (t & 1) != 0);
}

fn word_swap(t: i32) -> u32 {
  return select(0u, 2u, (t & 1) != 0);
}

fn byte_address(state: u32, tile: u32, s: i32, t: i32) -> u32 {
  return ((tile_base(state, tile, t) << 3u) + u32(s)) ^ byte_swap(t);
}

fn nibble_address(state: u32, tile: u32, s: i32, t: i32) -> u32 {
  return (((tile_base(state, tile, t) << 4u) + u32(s)) >> 1u) ^ byte_swap(t);
}

fn word_address(state: u32, tile: u32, s: i32, t: i32) -> u32 {
  return ((tile_base(state, tile, t) << 2u) + u32(s)) ^ word_swap(t);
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

fn texel(state: u32, slot: u32, tile: u32, s: i32, t: i32, chroma: i32) -> vec4<i32> {
  let format = tile_word(state, tile, 0u);
  let size = tile_word(state, tile, 1u);
  if ((format == RGBA || format == 4u) && size == 0u) {
    let value = i32(tmem_nibble(slot, nibble_address(state, tile, s, t) & 0xFFFu, s));
    return vec4<i32>(value * 0x11);
  }
  if ((format == RGBA || format == COLOR_INDEX || format == 4u) && size == 1u) {
    return vec4<i32>(i32(tmem_byte(slot, byte_address(state, tile, s, t) & 0xFFFu)));
  }
  if (format == RGBA && size == 2u) {
    return rgba16(tmem_word(slot, word_address(state, tile, s, t) & 0x7FFu));
  }
  if (format == RGBA && size == 3u) {
    let index = word_address(state, tile, s, t) & 0x3FFu;
    let high = tmem_word(slot, index);
    let low = tmem_word(slot, index | UPPER);
    return vec4<i32>(i32(high >> 8u), i32(high & 0xFFu), i32(low >> 8u), i32(low & 0xFFu));
  }
  if (format == YUV && size < 2u) {
    var value = i32(tmem_byte(slot, byte_address(state, tile, s, t) & 0x7FFu));
    if (size == 0u) {
      value = (value & 0xF0) | (value >> 4u);
    }
    return vec4<i32>(value - 0x80, value - 0x80, value, value);
  }
  if (format == YUV) {
    let raw = (tile_base(state, tile, t) << 3u) + u32(s);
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
    let value = tmem_nibble(slot, nibble_address(state, tile, s, t) & 0xFFFu, s);
    return vec4<i32>(i32(((tile_word(state, tile, 4u) << 4u) & 0xFFu) | value));
  }
  if (format == INTENSITY_ALPHA && size == 0u) {
    let value = tmem_nibble(slot, nibble_address(state, tile, s, t) & 0xFFFu, s);
    let bits = value & 0xEu;
    let intensity = i32((bits << 4u) | (bits << 1u) | (bits >> 2u));
    return vec4<i32>(intensity, intensity, intensity, select(0, 0xFF, (value & 1u) != 0u));
  }
  if (format == INTENSITY_ALPHA && size == 1u) {
    let value = tmem_byte(slot, byte_address(state, tile, s, t) & 0xFFFu);
    let intensity = i32((value & 0xF0u) | (value >> 4u));
    return vec4<i32>(intensity, intensity, intensity, i32(value & 0xFu) * 0x11);
  }
  if (format == INTENSITY_ALPHA && size == 2u) {
    return ia16(tmem_word(slot, word_address(state, tile, s, t) & 0x7FFu));
  }
  return pair16(tmem_word(slot, word_address(state, tile, s, t) & 0x7FFu));
}

fn palette_index(state: u32, slot: u32, tile: u32, s: i32, t: i32) -> u32 {
  let format = tile_word(state, tile, 0u);
  let size = tile_word(state, tile, 1u);
  let byte = tmem_byte(slot, byte_address(state, tile, s, t) & 0x7FFu);
  if (format == YUV && size == 0u) {
    return byte >> 4u;
  }
  if (format == YUV || size == 1u) {
    return byte;
  }
  if (size == 0u) {
    return (tile_word(state, tile, 4u) << 4u) | tmem_nibble(slot, nibble_address(state, tile, s, t) & 0x7FFu, s);
  }
  return tmem_word(slot, word_address(state, tile, s, t) & 0x3FFu) >> 8u;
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
  texels: array<vec4<i32>, 4>,
}

fn quad(state: u32, slot: u32, tile: u32, s: i32, sd_in: i32, t: i32, td_in: i32, upper: bool, upper_rg: bool) -> Quad {
  let tlut = flag(state, 47u);
  let filtered = flag(state, 45u);
  let sd = select(0, sd_in, filtered);
  let td = select(0, td_in, filtered);
  let next = (t & 0xFF) + td;
  let columns = array<i32, 4>(0, 1, 0, 1);
  let rows = array<i32, 4>(t, t, next, next);
  let format = tile_word(state, tile, 0u);
  let yuv = format == YUV;
  let packed = yuv && tile_word(state, tile, 1u) < 2u;
  var result: Quad;
  if (!tlut && !yuv) {
    for (var index = 0; index < 4; index++) {
      result.texels[index] = texel(state, slot, tile, s + sd * columns[index], rows[index], 0);
    }
    return result;
  }
  if (!tlut) {
    for (var index = 0; index < 4; index++) {
      let offset = sd * columns[index];
      if (packed) {
        result.texels[index] = texel(state, slot, tile, s + offset * 2, rows[index], 0);
      } else {
        result.texels[index] = texel(state, slot, tile, s + offset, rows[index], offset);
      }
    }
    if (!packed) {
      return result;
    }
  } else {
    let step = select(sd, sd * 2, yuv);
    let intensity = flag(state, 46u);
    for (var bank = 0; bank < 4; bank++) {
      let index = palette_index(state, slot, tile, s + step * columns[bank], rows[bank]);
      result.texels[bank] = lookup(slot, index, u32(bank), upper_rg, intensity);
    }
  }
  if (upper != upper_rg) {
    let original = result.texels;
    for (var bank = 0; bank < 4; bank++) {
      result.texels[bank].z = original[3 - bank].z;
      result.texels[bank].w = original[3 - bank].w;
    }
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

fn interpolate(c: vec4<i32>, s: i32, t: i32, upper: bool, center: bool, converting: bool, factors: vec3<i32>) -> i32 {
  let middle = ((~c.w + c.x) << 6u) + 0xC0;
  if (!converting) {
    if (center) {
      return c.w + ((((c.y + c.z) << 6u) - (c.w << 7u) + middle) >> 8u);
    }
    if (upper) {
      return c.w + (((0x20 - s) * (c.z - c.w) + (0x20 - t) * (c.y - c.w) + 0x10) >> 5u);
    }
    return c.x + ((s * (c.y - c.x) + t * (c.z - c.x) + 0x10) >> 5u);
  }
  if (center) {
    return factors.z + ((factors.x * (c.z - c.w) + factors.y * (c.y - c.w) + middle) >> 8u);
  }
  if (upper) {
    return factors.z + ((factors.x * (c.z - c.w) + factors.y * (c.y - c.w) + 0x80) >> 8u);
  }
  return factors.z + ((factors.x * (c.y - c.x) + factors.y * (c.z - c.x) + 0x80) >> 8u);
}

fn sample(state: u32, slot: u32, coordinates: vec2<i32>, index: u32, cycle: u32, previous: vec4<i32>) -> vec4<i32> {
  let tile = index & 7u;
  let s_shift = axis_shifted(state, tile, AXIS_S, coordinates.x);
  let t_shift = axis_shifted(state, tile, AXIS_T, coordinates.y);
  let s = axis_relative(state, tile, AXIS_S, s_shift.value);
  let t = axis_relative(state, tile, AXIS_T, t_shift.value);
  let bilerp = flag(state, select(43u, 42u, cycle == 1u));
  let converting = cycle == 1u && flag(state, 41u);
  let signed = vec4<i32>(signed9(previous.x), signed9(previous.y), signed9(previous.z), previous.w);
  if (!(flag(state, 45u) || flag(state, 47u))) {
    let ss = axis_mask(state, tile, AXIS_S, axis_clamp(state, tile, AXIS_S, s, s_shift.maximum).value);
    let tt = axis_mask(state, tile, AXIS_T, axis_clamp(state, tile, AXIS_T, t, t_shift.maximum).value);
    if (bilerp) {
      if (converting) {
        return vec4<i32>(previous.z);
      }
      let value = texel(state, slot, tile, ss, tt, 0);
      return vec4<i32>(value.x & 0x1FF, value.y & 0x1FF, value.z, value.w);
    }
    var value = signed;
    if (!converting) {
      value = texel(state, slot, tile, ss, tt, 0);
    }
    let color = convert_color(state, value, value.z);
    return vec4<i32>(color.x & 0x1FF, color.y & 0x1FF, color.z & 0x1FF, value.z & 0x1FF);
  }
  let s_clamped = axis_clamp(state, tile, AXIS_S, s, s_shift.maximum);
  let t_clamped = axis_clamp(state, tile, AXIS_T, t, t_shift.maximum);
  let s_coupled = axis_coupled(state, tile, AXIS_S, s_clamped.value, 0x3FF);
  let t_coupled = axis_coupled(state, tile, AXIS_T, t_clamped.value, 0xFF);
  let s_fraction = s_clamped.fraction;
  let t_fraction = t_clamped.fraction;
  let upper = ((s_fraction + t_fraction) & 0x20) != 0;
  var rg_fraction = s_fraction;
  if (tile_word(state, tile, 0u) == YUV) {
    rg_fraction = (s_fraction >> 1u) | ((s_coupled.value & 1) << 4u);
  }
  let upper_rg = ((rg_fraction + t_fraction) & 0x20) != 0;
  var texels: Quad;
  if (bilerp || !converting) {
    texels = quad(state, slot, tile, s_coupled.value, s_coupled.next, t_coupled.value, t_coupled.next, upper, upper_rg);
  } else {
    for (var i = 0; i < 4; i++) {
      texels.texels[i] = signed;
    }
  }
  var color: vec4<i32>;
  if (bilerp) {
    let mid = flag(state, 44u) && t_fraction == 0x10;
    let fractions = vec4<i32>(rg_fraction, rg_fraction, s_fraction, s_fraction);
    let uppers = vec4<bool>(upper_rg, upper_rg, upper, upper);
    for (var channel = 0; channel < 4; channel++) {
      let c = vec4<i32>(texels.texels[0][channel], texels.texels[1][channel], texels.texels[2][channel], texels.texels[3][channel]);
      let fraction = fractions[channel];
      color[channel] = interpolate(c, fraction, t_fraction, uppers[channel], mid && fraction == 0x10, converting, signed.xyz);
    }
  } else {
    let rg = select(texels.texels[0], texels.texels[3], upper_rg);
    let ba = select(texels.texels[0], texels.texels[3], upper);
    color = convert_color(state, rg, ba.z);
  }
  return color & vec4<i32>(0x1FF);
}

fn texel_at(state: u32, slot: u32, coordinates: vec2<i32>, index: u32, cycle: u32, previous: vec4<i32>) -> vec4<i32> {
  return sample(state, slot, vec2<i32>(saturate(coordinates.x), saturate(coordinates.y)), index, cycle, previous);
}
`;
