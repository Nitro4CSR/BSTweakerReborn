//! BlueStacks 5 instance model and 6.9.2 naming rules (doc 02 §3).

use crate::conf::BlueStacksConf;
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub name: String,
    pub display_name: Option<String>,
    pub adb_port: Option<u16>,
}

/// Engine families. 6.9.2 knows Nougat/Pie/Rvc; `Tiramisu` (Android 13, BS 5.22.0+) is new (doc 13 §3).
pub const ENGINE_FAMILIES: [&str; 4] = ["Nougat", "Pie", "Rvc", "Tiramisu"];

/// Android generation of an instance, from its engine name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidGen {
    /// Android 7.1 (`Nougat32` / `Nougat64`).
    Nougat,
    /// Android 9 (`Pie64`).
    Pie,
    /// Android 11 (`Rvc64`).
    Rvc,
    /// Android 13 (`Tiramisu64`), BlueStacks 5.22.0+.
    Tiramisu,
    /// `BClaw`: "OpenClaw AI Runtime" image (5.22.2xx, needs Hyper-V off, registered with `BstkVMMgr registervm`).
    AiRuntime,
    Unknown,
}

impl AndroidGen {
    pub fn from_name(name: &str) -> Self {
        if name.starts_with("Tiramisu") {
            Self::Tiramisu
        } else if name.starts_with("BClaw") {
            Self::AiRuntime
        } else if name.contains("Nougat") {
            Self::Nougat
        } else if name.contains("Pie") {
            Self::Pie
        } else if name.contains("Rvc") {
            Self::Rvc
        } else {
            Self::Unknown
        }
    }
    pub fn api_level(self) -> Option<u32> {
        match self {
            Self::Nougat => Some(25),
            Self::Pie => Some(28),
            Self::Rvc => Some(30),
            Self::Tiramisu => Some(33),
            Self::AiRuntime | Self::Unknown => None,
        }
    }
}

/// `(?<=Nougat|Pie|Rvc)(\d+)` in 6.9.2, extended with `Tiramisu`; default 32.
pub fn bitness_from_name(name: &str) -> u32 {
    for p in ENGINE_FAMILIES {
        let mut start = 0;
        while let Some(i) = name[start..].find(p) {
            let after = start + i + p.len();
            let digits: String = name[after..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse() {
                return v;
            }
            start = after;
        }
    }
    32
}

/// Master (image) of an instance: the name before the first `_` (`Rvc64_4` → `Rvc64`). Masters keep the shared
/// `Root.vhd` and the `Data_orig.*` template (doc 13 §6).
pub fn master_name(name: &str) -> &str {
    name.split('_').next().unwrap_or(name)
}

/// `_(\d{1,3})` (first match), default 0. Used for `Root_<index>` file names.
pub fn index_from_name(name: &str) -> u32 {
    let b = name.as_bytes();
    for (i, _) in name.match_indices('_') {
        let digits: String = b[i + 1..].iter().take(3).take_while(|c| c.is_ascii_digit()).map(|&c| c as char).collect();
        if !digits.is_empty() {
            return digits.parse().unwrap_or(0);
        }
    }
    0
}

impl Instance {
    pub fn from_conf(conf: &BlueStacksConf, name: &str) -> Self {
        // 6.9.2 reads `status.adb_port` and only uses it when > 0.
        let adb_port = conf
            .instance_value(name, "status.adb_port")
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|p| *p > 0);
        Self {
            name: name.to_owned(),
            display_name: conf.instance_value(name, "display_name").map(str::to_owned),
            adb_port,
        }
    }

    pub fn bitness(&self) -> u32 {
        bitness_from_name(&self.name)
    }

    pub fn index(&self) -> u32 {
        index_from_name(&self.name)
    }

    pub fn android(&self) -> AndroidGen {
        AndroidGen::from_name(&self.name)
    }

    /// Master instance (`<Family><b>` exactly, e.g. `Rvc64`, `Tiramisu64`).
    pub fn is_master(&self) -> bool {
        let b = self.bitness();
        ENGINE_FAMILIES.iter().any(|f| self.name == format!("{f}{b}"))
    }

    /// Grid title as 6.9.2: `"<display_name> <tag>[ *]"`, or the raw name without display_name.
    /// 6.9.2 falls through to `(R)` for anything that is not Nougat/Pie; Android 13 gets `(T)` instead.
    pub fn title(&self) -> String {
        let Some(dn) = &self.display_name else { return self.name.clone() };
        let tag = match self.android() {
            AndroidGen::Nougat => format!("N {}", self.bitness()),
            AndroidGen::Pie => "Pie".to_owned(),
            AndroidGen::Tiramisu => "(T)".to_owned(),
            AndroidGen::AiRuntime => "(AI)".to_owned(),
            AndroidGen::Rvc | AndroidGen::Unknown => "(R)".to_owned(),
        };
        let star = if self.is_master() { " *" } else { "" };
        format!("{dn} {tag}{star}")
    }

    /// BS5 `_nxt` `IsSpecificBusybox`: image without busybox applets → strip `"busybox "` from commands.
    /// 6.9.2 is true for every 64-bit name that is not Pie/Rvc, which would include `Tiramisu64`.
    /// Treated like Rvc until verified on a live Android 13 instance (doc 13 §4, open item).
    pub fn specific_busybox(&self) -> bool {
        self.bitness() == 64 && matches!(self.android(), AndroidGen::Nougat | AndroidGen::Unknown)
    }

    /// ADB endpoint of this instance (`127.0.0.1:<status.adb_port>`).
    pub fn adb(&self) -> Option<bst_adb::AdbDevice> {
        self.adb_port.map(|p| bst_adb::AdbDevice::new("127.0.0.1", p))
    }

    /// 6.9.2 `RunAsRoot`: `/system/xbin/bstk/su 0 <cmd>` through the shell service.
    pub fn run_as_root(&self, cmd: &str) -> Result<String, bst_adb::AdbError> {
        let dev = self.adb().ok_or_else(|| bst_adb::AdbError::Protocol(format!("{}: no adb port", self.name)))?;
        dev.shell(&bst_android::root_cmd(cmd, self.specific_busybox()), None)
    }

    /// Whole script as root: `bstk/su 0 sh -c '<script>'` (every command of a chain elevated, unlike
    /// `run_as_root`, bug 27). `timeout` = max silence while reading the output (long copies).
    pub fn run_root_script(&self, script: &str, timeout: Option<std::time::Duration>) -> Result<String, bst_adb::AdbError> {
        let dev = self.adb().ok_or_else(|| bst_adb::AdbError::Protocol(format!("{}: no adb port", self.name)))?;
        let script = if self.specific_busybox() { script.replace("busybox ", "") } else { script.to_owned() };
        dev.shell(&format!("{} sh -c {}", bst_android::BSTK_SU, bst_android::fs::quote(&script)), timeout)
    }

    /// 6.9.2 `RunAsNoRoot`.
    pub fn run_as_user(&self, cmd: &str) -> Result<String, bst_adb::AdbError> {
        let dev = self.adb().ok_or_else(|| bst_adb::AdbError::Protocol(format!("{}: no adb port", self.name)))?;
        let cmd = if self.specific_busybox() { cmd.replace("busybox ", "") } else { cmd.to_owned() };
        dev.shell(&cmd, None)
    }

    /// Sort key of the VM list: display name (raw name if missing).
    pub fn sort_name(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }
}

/// Approximation of .NET `string.CompareTo` (culture-aware): case-insensitive first, then lower before upper.
pub fn compare_display(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
}

impl bst_android::Shell for Instance {
    fn root(&self, cmd: &str) -> Result<String, String> {
        self.run_as_root(cmd).map_err(|e| e.to_string())
    }
    fn user(&self, cmd: &str) -> Result<String, String> {
        self.run_as_user(cmd).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(name: &str, dn: Option<&str>) -> Instance {
        Instance { name: name.into(), display_name: dn.map(Into::into), adb_port: None }
    }

    #[test]
    fn naming() {
        assert_eq!(bitness_from_name("Rvc64_4"), 64);
        assert_eq!(bitness_from_name("Nougat32"), 32);
        assert_eq!(bitness_from_name("Android"), 32);
        assert_eq!(index_from_name("Rvc64_4"), 4);
        assert_eq!(index_from_name("Rvc64_123"), 123);
        assert_eq!(index_from_name("Rvc64"), 0);
        assert_eq!(bitness_from_name("Tiramisu64_3"), 64);
        assert_eq!(index_from_name("Tiramisu64_3"), 3);
        assert_eq!(AndroidGen::from_name("Tiramisu64").api_level(), Some(33));
        assert_eq!(AndroidGen::from_name("Nougat64_2"), AndroidGen::Nougat);
        assert_eq!(AndroidGen::from_name("BClaw"), AndroidGen::AiRuntime);
        assert_eq!(master_name("Rvc64_4"), "Rvc64");
        assert_eq!(master_name("Tiramisu64"), "Tiramisu64");
    }

    #[test]
    fn masters_and_busybox() {
        assert!(inst("Tiramisu64", None).is_master());
        assert!(!inst("Tiramisu64_1", None).is_master());
        assert!(inst("Nougat64", None).is_master());
        assert!(inst("Nougat64", None).specific_busybox());
        assert!(!inst("Nougat32", None).specific_busybox());
        assert!(!inst("Rvc64_4", None).specific_busybox());
        assert!(!inst("Tiramisu64", None).specific_busybox());
    }

    #[test]
    fn titles() {
        assert_eq!(inst("Rvc64", Some("#1 MEGA NSB")).title(), "#1 MEGA NSB (R) *");
        assert_eq!(inst("Rvc64_4", Some("#5 Shifting")).title(), "#5 Shifting (R)");
        assert_eq!(inst("Pie64_2", Some("Game")).title(), "Game Pie");
        assert_eq!(inst("Nougat32", Some("BlueStacks")).title(), "BlueStacks N 32 *");
        assert_eq!(inst("Rvc64_1", None).title(), "Rvc64_1");
        assert_eq!(inst("Tiramisu64", Some("A13")).title(), "A13 (T) *");
        assert_eq!(inst("Tiramisu64_2", Some("A13 b")).title(), "A13 b (T)");
    }

    #[test]
    fn adb_port_from_status() {
        let c = BlueStacksConf::parse("bst.instance.Rvc64_4.android_id=\"x\"\nbst.instance.Rvc64_4.status.adb_port=\"5595\"\n");
        assert_eq!(Instance::from_conf(&c, "Rvc64_4").adb_port, Some(5595));
        let c = BlueStacksConf::parse("bst.instance.A.status.adb_port=\"0\"\n");
        assert_eq!(Instance::from_conf(&c, "A").adb_port, None);
    }
}
