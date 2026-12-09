//! VM-level contracts (`IAnyVM*` in 6.9.2). Traits will be added as backends are ported.

/// Result of ADB `host-serial:<serial>:get-state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdbState {
    #[default]
    Unknown,
    Offline,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DevicePropertyKey {
    Imei,
    AndroidId,
    Imsi,
    SimSerial,
    PhoneNumber,
    WifiSsid,
}

/// `on` = needs a running+connected VM, `both` = always available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevicePropertyState {
    On,
    Off,
    Both,
}

/// Shared-folder ids, same order as 6.9.2 (the order is used as a fallback preference).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedFolder {
    BstSharedFolder,
    Documents,
    Pictures,
    InputMapper,
    Download,
    Music,
    Picture,
    Movie,
    Applications,
    Misc,
    Others,
    Apps,
    Images,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmCreateParam {
    pub android_version: i32,
    pub arch: String,
}

impl Default for VmCreateParam {
    fn default() -> Self {
        Self { android_version: 71, arch: "x86".into() }
    }
}
