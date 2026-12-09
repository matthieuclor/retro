const DIRECT_MASK: u32 = 0x1FFF_FFFF;

pub fn physical_address(address: u32) -> Option<u32> {
    match address {
        0x8000_0000..=0xBFFF_FFFF => Some(address & DIRECT_MASK),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_the_direct_segments() {
        assert_eq!(physical_address(0x8000_0400), Some(0x0000_0400));
        assert_eq!(physical_address(0x9FFF_FFFF), Some(0x1FFF_FFFF));
        assert_eq!(physical_address(0xA400_0040), Some(0x0400_0040));
        assert_eq!(physical_address(0xBFC0_07C0), Some(0x1FC0_07C0));
    }

    #[test]
    fn leaves_the_mapped_segments_to_the_tlb() {
        for address in [0x0000_0000, 0x7FFF_FFFF, 0xC000_0000, 0xFFFF_FFFF] {
            assert_eq!(physical_address(address), None, "{address:#010X}");
        }
    }
}
