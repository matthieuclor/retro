const MAGIC: [u8; 8] = [0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];
const TYPE_SECTION: u8 = 1;
const IMPORT_SECTION: u8 = 2;
const FUNCTION_SECTION: u8 = 3;
const EXPORT_SECTION: u8 = 7;
const CODE_SECTION: u8 = 10;
const FUNCTION_TYPE: u8 = 0x60;
const FUNCTION_IMPORT: u8 = 0x00;
const TABLE_IMPORT: u8 = 0x01;
const MEMORY_IMPORT: u8 = 0x02;
const PRIVATE_LIMITS: [u8; 2] = [0, 0];
const SHARED_LIMITS: [u8; 5] = [3, 0, 0x80, 0x80, 0x04];
const FUNCTION_REFERENCE: u8 = 0x70;
const FUNCTION_EXPORT: u8 = 0x00;
const EMPTY_BLOCK: u8 = 0x40;
const SIMD_PREFIX: u8 = 0xFD;
const BLOCK_TYPE: u8 = 0;
const HELPER_TYPE: u8 = 1;
const HELPER: u32 = 0;
const INTERNAL_TYPE: u8 = 2;
const INTERNAL: u32 = 2;
const BLOCK: u8 = 1;

pub const EXPORT: &str = "run";
pub const FLOAT: &str = "float";
pub const RSP: &str = "rsp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    parameters: u32,
    result: Value,
    helper: &'static str,
    helper_parameters: u32,
    helper_result: Option<Value>,
}

pub const CPU_SHAPE: Shape = Shape {
    parameters: 8,
    result: Value::I32,
    helper: FLOAT,
    helper_parameters: 2,
    helper_result: Some(Value::I32),
};

pub const INTERNAL_SHAPE: Shape = Shape {
    parameters: 3,
    result: Value::I32,
    helper: FLOAT,
    helper_parameters: 2,
    helper_result: Some(Value::I32),
};

pub const RSP_SHAPE: Shape = Shape {
    parameters: 8,
    result: Value::I64,
    helper: RSP,
    helper_parameters: 4,
    helper_result: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    I32 = 0x7F,
    I64 = 0x7E,
    V128 = 0x7B,
}

pub mod simd {
    pub const I16X8_SPLAT: u32 = 0x10;
    pub const I16X8_EQ: u32 = 0x2D;
    pub const I16X8_NE: u32 = 0x2E;
    pub const I16X8_LT_S: u32 = 0x2F;
    pub const I16X8_LT_U: u32 = 0x30;
    pub const I16X8_GT_S: u32 = 0x31;
    pub const I16X8_GE_S: u32 = 0x35;
    pub const I16X8_GE_U: u32 = 0x36;
    pub const I32X4_LT_S: u32 = 0x39;
    pub const I32X4_GT_S: u32 = 0x3B;
    pub const V128_NOT: u32 = 0x4D;
    pub const V128_AND: u32 = 0x4E;
    pub const V128_ANDNOT: u32 = 0x4F;
    pub const V128_OR: u32 = 0x50;
    pub const V128_XOR: u32 = 0x51;
    pub const V128_BITSELECT: u32 = 0x52;
    pub const I16X8_BITMASK: u32 = 0x84;
    pub const I16X8_NARROW_I32X4_S: u32 = 0x85;
    pub const I16X8_NARROW_I32X4_U: u32 = 0x86;
    pub const I16X8_EXTEND_LOW_I8X16_U: u32 = 0x89;
    pub const I16X8_SHL: u32 = 0x8B;
    pub const I16X8_SHR_S: u32 = 0x8C;
    pub const I16X8_ADD: u32 = 0x8E;
    pub const I16X8_SUB: u32 = 0x91;
    pub const I16X8_SUB_SAT_S: u32 = 0x92;
    pub const I32X4_EXTEND_LOW_I16X8_S: u32 = 0xA7;
    pub const I32X4_EXTEND_HIGH_I16X8_S: u32 = 0xA8;
    pub const I32X4_EXTEND_LOW_I16X8_U: u32 = 0xA9;
    pub const I32X4_EXTEND_HIGH_I16X8_U: u32 = 0xAA;
    pub const I32X4_SHR_U: u32 = 0xAD;
    pub const I32X4_ADD: u32 = 0xAE;
    pub const I32X4_SUB: u32 = 0xB1;
    pub const I32X4_MUL: u32 = 0xB5;
    pub const I32X4_EXTMUL_LOW_I16X8_S: u32 = 0xBC;
    pub const I32X4_EXTMUL_HIGH_I16X8_S: u32 = 0xBD;
    pub const I32X4_EXTMUL_LOW_I16X8_U: u32 = 0xBE;
    pub const I32X4_EXTMUL_HIGH_I16X8_U: u32 = 0xBF;
    pub const I64X2_EXTEND_LOW_I32X4_S: u32 = 0xC7;
    pub const I64X2_EXTEND_HIGH_I32X4_S: u32 = 0xC8;
    pub const I64X2_SHL: u32 = 0xCB;
    pub const I64X2_SHR_S: u32 = 0xCC;
    pub const I64X2_ADD: u32 = 0xCE;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Block,
    Loop,
    If,
    Else,
    End,
    Br(u32),
    BrIf(u32),
    BrTable(u32),
    Return,
    CallHelper,
    CallInternal,
    ReturnCallIndirect,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    I32Load(u32),
    I64Load(u32),
    I32Load8S(u32),
    I32Load8U(u32),
    I32Load16U(u32),
    I32Store(u32),
    I64Store(u32),
    I32Store8(u32),
    I32Store16(u32),
    I32Const(i32),
    I64Const(i64),
    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32LeS,
    I32GeS,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GeS,
    I64GeU,
    I64LeS,
    I64GtS,
    I32Add,
    I32Sub,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Rotl,
    I32Rotr,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I32WrapI64,
    I64ExtendI32S,
    I64ExtendI32U,
    I32Extend16S,
    I32Load16S(u32),
    Simd(u32),
    V128Load(u32),
    V128Store(u32),
    V128Load64Zero(u32),
    V128Const([u8; 16]),
    I8x16Shuffle([u8; 16]),
    I16x8ExtractLaneU(u8),
    I16x8ReplaceLane(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    shape: Shape,
    locals: Vec<Value>,
    body: Vec<u8>,
    depth: u32,
}

impl Default for Function {
    fn default() -> Self {
        Self::new(CPU_SHAPE)
    }
}

impl Function {
    pub fn new(shape: Shape) -> Self {
        Self {
            shape,
            locals: Vec::new(),
            body: Vec::new(),
            depth: 0,
        }
    }

    pub fn local(&mut self, value: Value) -> u32 {
        self.locals.push(value);
        self.shape.parameters + self.locals.len() as u32 - 1
    }

    pub fn emit(&mut self, op: Op) -> &mut Self {
        match op {
            Op::Block | Op::Loop | Op::If => self.depth += 1,
            Op::End => self.depth -= 1,
            _ => {}
        }
        encode(&mut self.body, op);
        self
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    pub fn module(&self, shared: bool, internal: Option<&Function>) -> Vec<u8> {
        let mut module = MAGIC.to_vec();
        let shape = self.shape;
        let mut signatures = vec![
            (shape.parameters, Some(shape.result)),
            (shape.helper_parameters, shape.helper_result),
        ];
        signatures.extend(
            internal.map(|function| (function.shape.parameters, Some(function.shape.result))),
        );
        let mut types = vec![signatures.len() as u8];
        for (parameters, result) in signatures {
            types.push(FUNCTION_TYPE);
            unsigned(&mut types, parameters);
            types.extend((0..parameters).map(|_| Value::I32 as u8));
            types.extend(result.map_or(vec![0], |value| vec![1, value as u8]));
        }
        section(&mut module, TYPE_SECTION, types);
        let mut imports = vec![3];
        name(&mut imports, "env");
        name(&mut imports, "memory");
        imports.push(MEMORY_IMPORT);
        imports.extend_from_slice(if shared {
            &SHARED_LIMITS
        } else {
            &PRIVATE_LIMITS
        });
        name(&mut imports, "env");
        name(&mut imports, "table");
        imports.extend([TABLE_IMPORT, FUNCTION_REFERENCE, 0, 0]);
        name(&mut imports, "env");
        name(&mut imports, shape.helper);
        imports.extend([FUNCTION_IMPORT, HELPER_TYPE]);
        section(&mut module, IMPORT_SECTION, imports);
        let mut functions = vec![BLOCK_TYPE];
        functions.extend(internal.map(|_| INTERNAL_TYPE));
        functions.insert(0, functions.len() as u8);
        section(&mut module, FUNCTION_SECTION, functions);
        let mut exports = vec![1];
        name(&mut exports, EXPORT);
        exports.extend([FUNCTION_EXPORT, BLOCK]);
        section(&mut module, EXPORT_SECTION, exports);
        let mut code = vec![1 + u8::from(internal.is_some())];
        for function in std::iter::once(self).chain(internal) {
            let body = function.encoded_body();
            unsigned(&mut code, body.len() as u32);
            code.extend(body);
        }
        section(&mut module, CODE_SECTION, code);
        module
    }

    fn encoded_body(&self) -> Vec<u8> {
        let mut groups: Vec<(u32, Value)> = Vec::new();
        for &value in &self.locals {
            match groups.last_mut() {
                Some((count, last)) if *last == value => *count += 1,
                _ => groups.push((1, value)),
            }
        }
        let mut body = Vec::new();
        unsigned(&mut body, groups.len() as u32);
        for (count, value) in groups {
            unsigned(&mut body, count);
            body.push(value as u8);
        }
        body.extend(&self.body);
        encode(&mut body, Op::End);
        body
    }
}

fn encode(out: &mut Vec<u8>, op: Op) {
    match op {
        Op::Block => out.extend([0x02, EMPTY_BLOCK]),
        Op::Loop => out.extend([0x03, EMPTY_BLOCK]),
        Op::If => out.extend([0x04, EMPTY_BLOCK]),
        Op::Else => out.push(0x05),
        Op::End => out.push(0x0B),
        Op::Br(depth) => immediate(out, 0x0C, depth),
        Op::BrIf(depth) => immediate(out, 0x0D, depth),
        Op::BrTable(count) => {
            immediate(out, 0x0E, count);
            for depth in 0..count {
                unsigned(out, depth);
            }
            unsigned(out, 0);
        }
        Op::Return => out.push(0x0F),
        Op::CallHelper => immediate(out, 0x10, HELPER),
        Op::CallInternal => immediate(out, 0x10, INTERNAL),
        Op::ReturnCallIndirect => out.extend([0x13, BLOCK_TYPE, 0]),
        Op::Select => out.push(0x1B),
        Op::LocalGet(index) => immediate(out, 0x20, index),
        Op::LocalSet(index) => immediate(out, 0x21, index),
        Op::LocalTee(index) => immediate(out, 0x22, index),
        Op::I32Load(offset) => memory(out, 0x28, 2, offset),
        Op::I64Load(offset) => memory(out, 0x29, 3, offset),
        Op::I32Load8S(offset) => memory(out, 0x2C, 0, offset),
        Op::I32Load8U(offset) => memory(out, 0x2D, 0, offset),
        Op::I32Load16U(offset) => memory(out, 0x2F, 1, offset),
        Op::I32Store(offset) => memory(out, 0x36, 2, offset),
        Op::I64Store(offset) => memory(out, 0x37, 3, offset),
        Op::I32Store8(offset) => memory(out, 0x3A, 0, offset),
        Op::I32Store16(offset) => memory(out, 0x3B, 1, offset),
        Op::I32Const(value) => {
            out.push(0x41);
            signed(out, i64::from(value));
        }
        Op::I64Const(value) => {
            out.push(0x42);
            signed(out, value);
        }
        Op::I32Eqz => out.push(0x45),
        Op::I32Eq => out.push(0x46),
        Op::I32Ne => out.push(0x47),
        Op::I32LtS => out.push(0x48),
        Op::I32LtU => out.push(0x49),
        Op::I32GtS => out.push(0x4A),
        Op::I32LeS => out.push(0x4C),
        Op::I32GeS => out.push(0x4E),
        Op::I64Eqz => out.push(0x50),
        Op::I64Eq => out.push(0x51),
        Op::I64Ne => out.push(0x52),
        Op::I64LtS => out.push(0x53),
        Op::I64LtU => out.push(0x54),
        Op::I64GtS => out.push(0x55),
        Op::I64LeS => out.push(0x57),
        Op::I64GeS => out.push(0x59),
        Op::I64GeU => out.push(0x5A),
        Op::I32Add => out.push(0x6A),
        Op::I32Sub => out.push(0x6B),
        Op::I32DivS => out.push(0x6D),
        Op::I32DivU => out.push(0x6E),
        Op::I32RemS => out.push(0x6F),
        Op::I32RemU => out.push(0x70),
        Op::I32And => out.push(0x71),
        Op::I32Or => out.push(0x72),
        Op::I32Xor => out.push(0x73),
        Op::I32Shl => out.push(0x74),
        Op::I32ShrS => out.push(0x75),
        Op::I32ShrU => out.push(0x76),
        Op::I32Rotl => out.push(0x77),
        Op::I32Rotr => out.push(0x78),
        Op::I64Add => out.push(0x7C),
        Op::I64Sub => out.push(0x7D),
        Op::I64Mul => out.push(0x7E),
        Op::I64DivS => out.push(0x7F),
        Op::I64DivU => out.push(0x80),
        Op::I64RemS => out.push(0x81),
        Op::I64RemU => out.push(0x82),
        Op::I64And => out.push(0x83),
        Op::I64Or => out.push(0x84),
        Op::I64Xor => out.push(0x85),
        Op::I64Shl => out.push(0x86),
        Op::I64ShrS => out.push(0x87),
        Op::I64ShrU => out.push(0x88),
        Op::I32WrapI64 => out.push(0xA7),
        Op::I64ExtendI32S => out.push(0xAC),
        Op::I64ExtendI32U => out.push(0xAD),
        Op::I32Extend16S => out.push(0xC1),
        Op::I32Load16S(offset) => memory(out, 0x2E, 1, offset),
        Op::Simd(opcode) => simd(out, opcode),
        Op::V128Load(offset) => {
            simd(out, 0x00);
            unsigned(out, 0);
            unsigned(out, offset);
        }
        Op::V128Store(offset) => {
            simd(out, 0x0B);
            unsigned(out, 0);
            unsigned(out, offset);
        }
        Op::V128Load64Zero(offset) => {
            simd(out, 0x5D);
            unsigned(out, 0);
            unsigned(out, offset);
        }
        Op::V128Const(bytes) => {
            simd(out, 0x0C);
            out.extend(bytes);
        }
        Op::I8x16Shuffle(lanes) => {
            simd(out, 0x0D);
            out.extend(lanes);
        }
        Op::I16x8ExtractLaneU(lane) => {
            simd(out, 0x19);
            out.push(lane);
        }
        Op::I16x8ReplaceLane(lane) => {
            simd(out, 0x1A);
            out.push(lane);
        }
    }
}

fn simd(out: &mut Vec<u8>, opcode: u32) {
    out.push(SIMD_PREFIX);
    unsigned(out, opcode);
}

fn immediate(out: &mut Vec<u8>, opcode: u8, value: u32) {
    out.push(opcode);
    unsigned(out, value);
}

fn memory(out: &mut Vec<u8>, opcode: u8, align: u32, offset: u32) {
    out.push(opcode);
    unsigned(out, align);
    unsigned(out, offset);
}

fn section(module: &mut Vec<u8>, id: u8, content: Vec<u8>) {
    module.push(id);
    unsigned(module, content.len() as u32);
    module.extend(content);
}

fn name(out: &mut Vec<u8>, text: &str) {
    unsigned(out, text.len() as u32);
    out.extend(text.bytes());
}

fn unsigned(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn signed(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        let done = (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0);
        if done {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_leb128_integers() {
        let mut out = Vec::new();
        unsigned(&mut out, 624_485);
        signed(&mut out, -123_456);
        signed(&mut out, 63);
        signed(&mut out, 64);

        assert_eq!(out, [0xE5, 0x8E, 0x26, 0xC0, 0xBB, 0x78, 0x3F, 0xC0, 0x00]);
    }

    #[test]
    fn groups_consecutive_locals_of_the_same_type() {
        let mut function = Function::default();

        assert_eq!(function.local(Value::I32), 8);
        assert_eq!(function.local(Value::I32), 9);
        assert_eq!(function.local(Value::I64), 10);
        function.emit(Op::I32Const(1));

        assert_eq!(
            function.encoded_body(),
            [2, 2, 0x7F, 1, 0x7E, 0x41, 1, 0x0B]
        );
    }

    #[test]
    fn imports_a_shared_memory_on_request() {
        let function = Function::default();
        let imports = |shared: bool, limits: &[u8]| {
            function
                .module(shared, None)
                .windows(limits.len())
                .any(|window| window == limits)
        };

        assert!(imports(true, &[MEMORY_IMPORT, 3, 0, 0x80, 0x80, 4]));
        assert!(imports(false, &[MEMORY_IMPORT, 0, 0]));
    }

    #[test]
    fn tracks_the_depth_of_nested_blocks() {
        let mut function = Function::default();

        function.emit(Op::Block).emit(Op::Loop).emit(Op::If);
        assert_eq!(function.depth(), 3);
        function.emit(Op::Else).emit(Op::End).emit(Op::End);

        assert_eq!(function.depth(), 1);
    }
}
