use retro_n64::{Bus, Cpu, Recompiler, Rsp};

use crate::{AccessoryKind, Emulator, Status};

fn emulator<'a>(handle: *mut Emulator) -> &'a mut Emulator {
    unsafe { &mut *handle }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_new() -> *mut Emulator {
    Box::into_raw(Box::default())
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_rom(handle: *mut Emulator, length: usize) -> *mut u8 {
    emulator(handle).rom_buffer(length).as_mut_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_load(handle: *mut Emulator) -> bool {
    emulator(handle).load()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_gpu(handle: *mut Emulator, enabled: bool) {
    emulator(handle).set_gpu(enabled);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_stream(handle: *mut Emulator) -> *const u8 {
    emulator(handle).stream().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_stream_size(handle: *mut Emulator) -> usize {
    emulator(handle).stream().len()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_write_back(handle: *mut Emulator, executed: u64, start: usize) {
    emulator(handle).write_back(executed, start);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_game(handle: *mut Emulator) -> u64 {
    emulator(handle).game()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_transfer(handle: *mut Emulator, length: usize) -> *mut u8 {
    emulator(handle).transfer_buffer(length).as_mut_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_save(handle: *mut Emulator) -> *const u8 {
    emulator(handle).save().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_save_size(handle: *mut Emulator) -> usize {
    emulator(handle).save().len()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_load_save(handle: *mut Emulator) {
    emulator(handle).load_save();
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_pak(handle: *mut Emulator, port: usize) -> *const u8 {
    emulator(handle).pak(port).as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_pak_size(handle: *mut Emulator, port: usize) -> usize {
    emulator(handle).pak(port).len()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_accessory(handle: *mut Emulator, port: usize, kind: u32) {
    emulator(handle).set_accessory(port, AccessoryKind::from_code(kind));
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_rumbling(handle: *mut Emulator, port: usize) -> bool {
    emulator(handle).rumbling(port)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_input(
    handle: *mut Emulator,
    port: usize,
    pressed: u32,
    x: f32,
    y: f32,
    c_x: f32,
    c_y: f32,
) {
    emulator(handle).set_input(port, pressed, [x, y, c_x, c_y]);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_run_frame(handle: *mut Emulator) -> Status {
    emulator(handle).run_frame()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_poll_frame(handle: *mut Emulator) {
    emulator(handle).poll_frame();
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_settle_frame(handle: *mut Emulator) {
    emulator(handle).settle_frame();
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_frame(handle: *mut Emulator) -> *const u8 {
    emulator(handle)
        .frame()
        .map_or(std::ptr::null(), |frame| frame.pixels.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_width(handle: *mut Emulator) -> usize {
    emulator(handle).frame().map_or(0, |frame| frame.width)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_height(handle: *mut Emulator) -> usize {
    emulator(handle).frame().map_or(0, |frame| frame.height)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_audio(handle: *mut Emulator) -> *const f32 {
    emulator(handle).audio().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_audio_frames(handle: *mut Emulator) -> usize {
    emulator(handle).audio().len() / 2
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_output_rate(handle: *mut Emulator, rate: u32) {
    emulator(handle).set_output_rate(rate);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_field_rate(handle: *mut Emulator) -> f64 {
    emulator(handle).field_rate()
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_jit_float(cpu: *mut Cpu, word: u32) -> u32 {
    Recompiler::float(unsafe { &mut *cpu }, word)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_jit_rsp(rsp: *mut Rsp, bus: *mut Bus, word: u32, pc: u32) {
    Recompiler::rsp(unsafe { &mut *rsp }, unsafe { &mut *bus }, word, pc);
}
