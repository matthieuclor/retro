#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Interrupt,
    TlbModification,
    TlbMiss { store: bool },
    TlbInvalid { store: bool },
    AddressError { store: bool },
    Syscall,
    Breakpoint,
    ReservedInstruction,
    CoprocessorUnusable(u8),
    Overflow,
    Trap,
    FloatingPoint,
}

impl Exception {
    pub fn code(self) -> u64 {
        match self {
            Self::Interrupt => 0,
            Self::TlbModification => 1,
            Self::TlbMiss { store } | Self::TlbInvalid { store } => 2 + u64::from(store),
            Self::AddressError { store } => 4 + u64::from(store),
            Self::Syscall => 8,
            Self::Breakpoint => 9,
            Self::ReservedInstruction => 10,
            Self::CoprocessorUnusable(_) => 11,
            Self::Overflow => 12,
            Self::Trap => 13,
            Self::FloatingPoint => 15,
        }
    }

    pub fn translation(self) -> bool {
        matches!(
            self,
            Self::TlbMiss { .. } | Self::TlbInvalid { .. } | Self::TlbModification
        )
    }

    pub fn vector_offset(self, exception_level: bool) -> u64 {
        match self {
            Self::TlbMiss { .. } if !exception_level => 0,
            _ => 0x180,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_exception_to_its_code() {
        for (exception, code) in [
            (Exception::Interrupt, 0),
            (Exception::TlbMiss { store: false }, 2),
            (Exception::TlbMiss { store: true }, 3),
            (Exception::TlbModification, 1),
            (Exception::TlbInvalid { store: false }, 2),
            (Exception::TlbInvalid { store: true }, 3),
            (Exception::AddressError { store: false }, 4),
            (Exception::AddressError { store: true }, 5),
            (Exception::Syscall, 8),
            (Exception::Breakpoint, 9),
            (Exception::ReservedInstruction, 10),
            (Exception::CoprocessorUnusable(1), 11),
            (Exception::Overflow, 12),
            (Exception::Trap, 13),
            (Exception::FloatingPoint, 15),
        ] {
            assert_eq!(exception.code(), code, "{exception:?}");
        }
    }

    #[test]
    fn sends_tlb_refills_to_their_own_vector() {
        assert_eq!(Exception::TlbMiss { store: false }.vector_offset(false), 0);
        assert_eq!(
            Exception::TlbMiss { store: true }.vector_offset(true),
            0x180
        );
        assert_eq!(Exception::Syscall.vector_offset(false), 0x180);
        assert_eq!(
            Exception::TlbInvalid { store: false }.vector_offset(false),
            0x180
        );
    }
}
