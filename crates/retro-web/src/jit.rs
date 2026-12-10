use std::cell::Cell;

use retro_n64::{Bus, Cpu, Engine, Machine, Rsp, RspMachine};

type Block = extern "C" fn(
    *mut Cpu,
    *mut u8,
    *const u8,
    *const u32,
    *const u32,
    u32,
    u32,
    *const Cell<u64>,
) -> u32;

type RspBlock =
    extern "C" fn(*mut Rsp, *mut Bus, *mut u8, *mut u64, *mut u32, u32, u32, u32) -> u64;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn jit_compile(module: *const u8, length: usize) -> u32;
    fn jit_release(function: u32);
}

pub struct Browser;

impl Engine for Browser {
    fn compile(&mut self, module: &[u8]) -> Option<u32> {
        let function = unsafe { jit_compile(module.as_ptr(), module.len()) };
        (function != 0).then_some(function)
    }

    fn release(&mut self, function: u32) {
        unsafe { jit_release(function) }
    }

    fn call(&mut self, function: u32, entry: u32, machine: Machine<'_>, budget: u32) -> u32 {
        let block = unsafe { std::mem::transmute::<usize, Block>(function as usize) };
        block(
            machine.cpu,
            machine.rdram,
            machine.code.as_ptr(),
            machine.directory.as_ptr(),
            machine.functions.as_ptr(),
            budget,
            entry,
            machine.fences.as_ptr(),
        )
    }

    fn call_rsp(&mut self, function: u32, entry: u32, machine: RspMachine<'_>, budget: u32) -> u64 {
        let block = unsafe { std::mem::transmute::<usize, RspBlock>(function as usize) };
        block(
            machine.rsp,
            machine.bus,
            machine.bytes,
            machine.entries,
            machine.length,
            machine.stride,
            budget,
            entry,
        )
    }

    fn shares_memory(&self) -> bool {
        true
    }
}
