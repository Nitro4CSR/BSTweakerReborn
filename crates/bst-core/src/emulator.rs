//! Emulator flavours. Integer values are identical to 6.9.2 because they are persisted in
//! `%LOCALAPPDATA%\BSTweaker\settings.json` and used for ordering comparisons in the UI.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum Emulator {
    Null = -1,
    BlueStacks4 = 1,
    BlueStacks4_64 = 2,
    BlueStacks4Msi2 = 3,
    BlueStacks4_64HyperV = 4,
    BlueStacks4Lollipop = 5,
    BlueStacks5Arabica = 6,
    BlueStacks5Nxt = 7,
    BlueStacks5NxtHyperV = 8,
    Memu7 = 11,
    LdPlayer3 = 21,
    LdPlayer4 = 22,
    LdPlayer64 = 23,
    Nox6 = 31,
}

impl Emulator {
    /// All values in declaration order (the order 6.9.2 scans when the saved emulator is missing).
    pub const ALL: [Emulator; 14] = [
        Emulator::Null,
        Emulator::BlueStacks4,
        Emulator::BlueStacks4_64,
        Emulator::BlueStacks4Msi2,
        Emulator::BlueStacks4_64HyperV,
        Emulator::BlueStacks4Lollipop,
        Emulator::BlueStacks5Arabica,
        Emulator::BlueStacks5Nxt,
        Emulator::BlueStacks5NxtHyperV,
        Emulator::Memu7,
        Emulator::LdPlayer3,
        Emulator::LdPlayer4,
        Emulator::LdPlayer64,
        Emulator::Nox6,
    ];

    pub fn from_i32(v: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|e| *e as i32 == v)
    }

    /// Registry/OEM suffix used by the BlueStacks backends (`SOFTWARE\BlueStacks<oem>`).
    pub fn bluestacks_oem(self) -> Option<&'static str> {
        Some(match self {
            Emulator::BlueStacks4 => "",
            Emulator::BlueStacks4_64 => "_bgp64",
            Emulator::BlueStacks4_64HyperV => "_bgp64_hyperv",
            Emulator::BlueStacks4Msi2 => "_msi2",
            Emulator::BlueStacks4Lollipop => "_bgp_lollipop",
            Emulator::BlueStacks5Arabica => "_arabica",
            Emulator::BlueStacks5Nxt | Emulator::BlueStacks5NxtHyperV => "_nxt",
            _ => return None,
        })
    }

    /// `emulator < Memu7` in the original UI code.
    pub fn is_bluestacks(self) -> bool {
        self > Emulator::Null && self < Emulator::Memu7
    }

    pub fn is_bluestacks5(self) -> bool {
        matches!(
            self,
            Emulator::BlueStacks5Arabica | Emulator::BlueStacks5Nxt | Emulator::BlueStacks5NxtHyperV
        )
    }

    /// Entries of the Settings → Emulator combo, in display order.
    pub fn selector_list() -> &'static [(Emulator, &'static str)] {
        &[
            (Emulator::BlueStacks5Nxt, "BlueStacks 5"),
            (Emulator::BlueStacks5NxtHyperV, "BlueStacks 5 (Hyper-V)"),
            (Emulator::BlueStacks4, "BlueStacks 4"),
            (Emulator::BlueStacks4_64, "BlueStacks 4 64-bit"),
            (Emulator::BlueStacks4_64HyperV, "BlueStacks 4 64-bit (Hyper-V)"),
            (Emulator::BlueStacks4Lollipop, "BlueStacks 4 Lollipop"),
            (Emulator::BlueStacks4Msi2, "MSI App Player"),
            (Emulator::Memu7, "MEmu 7"),
            (Emulator::Nox6, "Nox 6"),
            (Emulator::LdPlayer3, "LDPlayer 3"),
            (Emulator::LdPlayer4, "LDPlayer 4"),
            (Emulator::LdPlayer64, "LDPlayer 4 64-bit"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_match_692() {
        assert_eq!(Emulator::BlueStacks5Nxt as i32, 7);
        assert_eq!(Emulator::from_i32(31), Some(Emulator::Nox6));
        assert!(Emulator::BlueStacks5NxtHyperV.is_bluestacks());
        assert!(!Emulator::Memu7.is_bluestacks());
        assert_eq!(Emulator::BlueStacks5Nxt.bluestacks_oem(), Some("_nxt"));
    }
}
