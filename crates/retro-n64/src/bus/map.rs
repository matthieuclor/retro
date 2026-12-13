#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interface {
    Sp,
    Dp,
    Mi,
    Vi,
    Ai,
    Pi,
    Ri,
    Si,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Rdram(usize),
    RdramRegisters,
    Dmem(usize),
    Imem(usize),
    Register(Interface, usize),
    CartridgeSave(usize),
    CartridgeRom(usize),
    PifRam(usize),
    OpenBus,
    Unmapped,
}

const RSP_MEMORY_SIZE: u32 = 0x1000;

pub fn decode(address: u32) -> Target {
    match address {
        0x0000_0000..=0x03EF_FFFF => Target::Rdram(address as usize),
        0x03F0_0000..=0x03FF_FFFF => Target::RdramRegisters,
        0x0400_0000..=0x0403_FFFF => rsp_memory(address - 0x0400_0000),
        0x0404_0000..=0x040B_FFFF => {
            let offset = address - 0x0404_0000;
            let group = (offset >> 18) & 1;
            Target::Register(Interface::Sp, (group * 8 + (offset & 0x1F) / 4) as usize)
        }
        0x0410_0000..=0x041F_FFFF => register(Interface::Dp, address, 0x20),
        0x0430_0000..=0x043F_FFFF => register(Interface::Mi, address, 0x10),
        0x0440_0000..=0x044F_FFFF => register(Interface::Vi, address, 0x40),
        0x0450_0000..=0x045F_FFFF => register(Interface::Ai, address, 0x20),
        0x0460_0000..=0x046F_FFFF => register(Interface::Pi, address, 0x40),
        0x0470_0000..=0x047F_FFFF => register(Interface::Ri, address, 0x20),
        0x0480_0000..=0x048F_FFFF => register(Interface::Si, address, 0x40),
        0x0500_0000..=0x07FF_FFFF => Target::OpenBus,
        0x0800_0000..=0x0FFF_FFFF => Target::CartridgeSave((address - 0x0800_0000) as usize),
        0x1000_0000..=0x1FBF_FFFF => Target::CartridgeRom((address - 0x1000_0000) as usize),
        0x1FC0_07C0..=0x1FC0_07FF => Target::PifRam((address - 0x1FC0_07C0) as usize),
        _ => Target::Unmapped,
    }
}

fn rsp_memory(offset: u32) -> Target {
    let local = (offset % RSP_MEMORY_SIZE) as usize;
    if offset & RSP_MEMORY_SIZE == 0 {
        Target::Dmem(local)
    } else {
        Target::Imem(local)
    }
}

fn register(interface: Interface, address: u32, bytes: u32) -> Target {
    Target::Register(interface, ((address % bytes) / 4) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_every_area_of_the_physical_map() {
        for (address, target) in [
            (0x0000_0318, Target::Rdram(0x318)),
            (0x03EF_FFFF, Target::Rdram(0x03EF_FFFF)),
            (0x03F0_0004, Target::RdramRegisters),
            (0x03F8_0004, Target::RdramRegisters),
            (0x0400_0040, Target::Dmem(0x40)),
            (0x0400_1000, Target::Imem(0)),
            (0x0400_2010, Target::Dmem(0x10)),
            (0x0403_FFFC, Target::Imem(0xFFC)),
            (0x0404_0010, Target::Register(Interface::Sp, 4)),
            (0x0404_0030, Target::Register(Interface::Sp, 4)),
            (0x0408_0000, Target::Register(Interface::Sp, 8)),
            (0x0408_0004, Target::Register(Interface::Sp, 9)),
            (0x0410_000C, Target::Register(Interface::Dp, 3)),
            (0x0430_0008, Target::Register(Interface::Mi, 2)),
            (0x0430_0018, Target::Register(Interface::Mi, 2)),
            (0x0440_0034, Target::Register(Interface::Vi, 13)),
            (0x0450_0004, Target::Register(Interface::Ai, 1)),
            (0x0460_0010, Target::Register(Interface::Pi, 4)),
            (0x0470_000C, Target::Register(Interface::Ri, 3)),
            (0x0480_0018, Target::Register(Interface::Si, 6)),
            (0x1000_0000, Target::CartridgeRom(0)),
            (0x1FBF_FFFF, Target::CartridgeRom(0x0FBF_FFFF)),
            (0x1FC0_07C0, Target::PifRam(0)),
            (0x1FC0_07FF, Target::PifRam(0x3F)),
            (0x040C_0000, Target::Unmapped),
            (0x0490_0000, Target::Unmapped),
            (0x0800_0000, Target::CartridgeSave(0)),
            (0x0FFF_FFFF, Target::CartridgeSave(0x07FF_FFFF)),
            (0x0500_0508, Target::OpenBus),
            (0x07FF_FFFF, Target::OpenBus),
            (0x04FF_FFFF, Target::Unmapped),
            (0x1FC0_0000, Target::Unmapped),
            (0x8000_0000, Target::Unmapped),
        ] {
            assert_eq!(decode(address), target, "{address:#010X}");
        }
    }
}
