//! BlueStacks version parsing and capability gates for builds after 5.10 (doc 13).
//!
//! 6.9.2 only had a string-prefix whitelist (`IsVersionSupport`). The port keeps that for
//! display, but every behaviour that differs between versions asks a `Caps` gate instead.

use std::cmp::Ordering;
use std::fmt;

/// `major.minor.build.revision`, e.g. `5.22.262.1001`. Missing parts are 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BsVersion(pub [u32; 4]);

impl BsVersion {
    pub const fn new(a: u32, b: u32, c: u32, d: u32) -> Self {
        Self([a, b, c, d])
    }

    /// Lenient: takes up to four dot-separated numeric parts, stops at the first non-digit
    /// in a part (`"5.22.150.1014 beta"` → 5.22.150.1014). `None` if the first part is not a number.
    pub fn parse(s: &str) -> Option<Self> {
        let mut out = [0u32; 4];
        let mut it = s.trim().split('.');
        for (i, slot) in out.iter_mut().enumerate() {
            let Some(part) = it.next() else { break };
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.parse() {
                Ok(v) => *slot = v,
                Err(_) if i == 0 => return None,
                Err(_) => break,
            }
            if digits.len() != part.len() {
                break;
            }
        }
        Some(Self(out))
    }

    pub fn major(self) -> u32 {
        self.0[0]
    }
    pub fn minor(self) -> u32 {
        self.0[1]
    }
}

impl Ord for BsVersion {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.cmp(&o.0)
    }
}
impl PartialOrd for BsVersion {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl fmt::Display for BsVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}

/// Version milestones (doc 13 §1). Exact builds where known, otherwise the first public minor.
pub mod milestones {
    use super::BsVersion;
    /// Last release officially supported by BSTweaker 6.9.2.
    pub const LAST_692: BsVersion = BsVersion::new(5, 10, u32::MAX, u32::MAX);
    /// Android 11 (Rvc64) instances under Hyper-V.
    pub const RVC_HYPERV: BsVersion = BsVersion::new(5, 12, 0, 0);
    /// No admin rights required for install/run.
    pub const NO_ADMIN: BsVersion = BsVersion::new(5, 20, 0, 0);
    /// Android 13 (`Tiramisu64`) beta engine.
    pub const ANDROID_13: BsVersion = BsVersion::new(5, 22, 0, 0);
    /// Disk-integrity check, su whitelist, live su inside `Data.vhdx` (Root-GUI `PATCH_MIN_VERSION`).
    pub const PATCH_MODE: BsVersion = BsVersion::new(5, 22, 150, 1014);
    /// New Nougat64 and Android 11 instances can no longer be created (existing ones still run).
    pub const NO_NEW_N64_RVC: BsVersion = BsVersion::new(5, 22, 288, 0);
}

/// What a given BlueStacks 5 build supports / requires. All checks are `>=` a milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps(pub BsVersion);

impl Caps {
    /// Within what 6.9.2 was released and tested against.
    pub fn officially_supported_by_692(self) -> bool {
        self.0 <= milestones::LAST_692
    }
    /// Running detection: `Local\<datadir>/<vm>.bstk` mutex is gone, use `bst_plr_<vm><oem>` pipe/mutex.
    /// Verified absent on 5.22.262; the exact build that dropped it is unknown, so the new method is
    /// used for everything after 5.10 and the old one is kept as a fallback (doc 07 §5).
    pub fn player_ipc_detection(self) -> bool {
        self.0 > milestones::LAST_692
    }
    pub fn android13(self) -> bool {
        self.0 >= milestones::ANDROID_13
    }
    /// Root via `enable_root_access` alone no longer works: the engine verifies `Root.vhd` and su
    /// checks a whitelist + developer mode. 6.9.2's Root tab (disk R/W toggle, su copy) must not be
    /// offered on these builds without an external patch (doc 12).
    pub fn patch_mode(self) -> bool {
        self.0 >= milestones::PATCH_MODE
    }
    /// The su that actually runs lives in `Data.vhdx` (bind-mounted at `/system/xbin`), not `Root.vhd`.
    pub fn su_in_data_disk(self) -> bool {
        self.patch_mode()
    }
    /// Engines the MIM still offers for *new* instances.
    pub fn creatable_engines(self) -> &'static [&'static str] {
        if self.0 >= milestones::NO_NEW_N64_RVC {
            &["Nougat32", "Pie64", "Tiramisu64"]
        } else if self.android13() {
            &["Nougat32", "Nougat64", "Pie64", "Rvc64", "Tiramisu64"]
        } else {
            &["Nougat32", "Nougat64", "Pie64", "Rvc64"]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_order() {
        assert_eq!(BsVersion::parse("5.22.262.1001"), Some(BsVersion::new(5, 22, 262, 1001)));
        assert_eq!(BsVersion::parse("5.10"), Some(BsVersion::new(5, 10, 0, 0)));
        assert_eq!(BsVersion::parse(" 5.22.150.1014 beta"), Some(BsVersion::new(5, 22, 150, 1014)));
        assert_eq!(BsVersion::parse("5.9.600x.1"), Some(BsVersion::new(5, 9, 600, 0)));
        assert_eq!(BsVersion::parse(""), None);
        assert_eq!(BsVersion::parse("x"), None);
        // numeric, not string, comparison: 5.9 < 5.10 < 5.22
        assert!(BsVersion::new(5, 9, 0, 0) < BsVersion::new(5, 10, 0, 0));
        assert!(BsVersion::new(5, 10, 0, 0) < BsVersion::new(5, 22, 0, 0));
        assert_eq!(BsVersion::new(5, 22, 262, 1001).to_string(), "5.22.262.1001");
    }

    #[test]
    fn caps() {
        let c = |s| Caps(BsVersion::parse(s).unwrap());
        assert!(c("5.10.220.1008").officially_supported_by_692());
        assert!(!c("5.10.220.1008").player_ipc_detection());
        assert!(!c("5.11.1.1").officially_supported_by_692());
        assert!(c("5.11.1.1").player_ipc_detection());
        assert!(!c("5.21.0.0").android13());
        assert!(c("5.22.0.1").android13());
        assert!(!c("5.22.150.1013").patch_mode());
        assert!(c("5.22.150.1014").patch_mode());
        assert!(c("5.22.262.1001").su_in_data_disk());
        assert!(c("5.22.262.1001").creatable_engines().contains(&"Rvc64"));
        assert!(!c("5.22.291.0").creatable_engines().contains(&"Rvc64"));
        assert!(!c("5.20.0.0").creatable_engines().contains(&"Tiramisu64"));
    }
}
