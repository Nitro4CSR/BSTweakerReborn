//! BlueStacks installation lookup: `HKLM\SOFTWARE\BlueStacks<oem>` (64-bit view), doc 02 §1.

use bst_core::SharedFolder;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub oem: String,
    /// `InstallDir` — program files (`HD-Player.exe`, `HD-Adb.exe`, `BstkVMMgr.exe`).
    pub install_dir: PathBuf,
    /// `DataDir` — `...\Engine\`, one sub-directory per instance.
    pub data_dir: PathBuf,
    /// `UserDefinedDir` — holds `bluestacks.conf`.
    pub user_defined_dir: PathBuf,
    pub version: String,
}

impl Install {
    pub fn registry_key(oem: &str) -> String {
        format!(r"SOFTWARE\BlueStacks{oem}")
    }

    #[cfg(windows)]
    pub fn detect(oem: &str) -> io::Result<Self> {
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
        let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(Self::registry_key(oem), KEY_READ | KEY_WOW64_64KEY)?;
        let s = |name: &str| key.get_value::<String, _>(name).unwrap_or_default();
        let install_dir = s("InstallDir");
        if install_dir.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("BlueStacks{oem}: InstallDir missing")));
        }
        Ok(Self {
            oem: oem.to_owned(),
            install_dir: install_dir.into(),
            data_dir: s("DataDir").into(),
            user_defined_dir: s("UserDefinedDir").into(),
            version: s("Version"),
        })
    }

    #[cfg(not(windows))]
    pub fn detect(oem: &str) -> io::Result<Self> {
        Err(io::Error::new(io::ErrorKind::Unsupported, format!("BlueStacks{oem}: registry lookup needs Windows")))
    }

    /// Parsed `Version` value (`None` if the registry value is missing or garbage).
    pub fn parsed_version(&self) -> Option<crate::version::BsVersion> {
        crate::version::BsVersion::parse(&self.version)
    }

    /// Capability gates for this build. An unparsable version is treated as the newest known
    /// behaviour (new detection, patch mode), which is the safe side for anything after 5.10.
    pub fn caps(&self) -> crate::version::Caps {
        crate::version::Caps(self.parsed_version().unwrap_or(crate::version::BsVersion::new(u32::MAX, 0, 0, 0)))
    }

    pub fn conf_path(&self) -> PathBuf {
        self.user_defined_dir.join("bluestacks.conf")
    }
    pub fn hd_player(&self) -> PathBuf {
        self.install_dir.join("HD-Player.exe")
    }
    pub fn adb_exe(&self) -> PathBuf {
        self.install_dir.join("HD-Adb.exe")
    }
    pub fn vmmgr_exe(&self) -> PathBuf {
        self.install_dir.join("BstkVMMgr.exe")
    }
    /// `CurrentVmDataDir` = `DataDir\<vm>`.
    pub fn vm_data_dir(&self, vm: &str) -> PathBuf {
        self.data_dir.join(vm)
    }

    /// Windows side of a shared folder on BlueStacks 5.22. Not taken from VirtualBox: the player
    /// adds the shares at runtime (no `<SharedFolder>` in `.bstk`). Verified live (doc 07 §5.2).
    pub fn shared_folder_windows(&self, f: SharedFolder) -> Option<PathBuf> {
        match f {
            SharedFolder::BstSharedFolder => Some(self.data_dir.join("UserData").join("SharedFolder")),
            SharedFolder::InputMapper => Some(self.data_dir.join("UserData").join("InputMapper")),
            _ => None,
        }
    }

    /// Android side (`vboxsf` mounts). `Documents`/`Pictures` are mounted read-only on 5.22.
    pub fn shared_folder_android(f: SharedFolder) -> Option<&'static str> {
        Some(match f {
            SharedFolder::BstSharedFolder => "/mnt/windows/BstSharedFolder",
            SharedFolder::Documents => "/mnt/windows/Documents",
            SharedFolder::Pictures => "/mnt/windows/Pictures",
            SharedFolder::InputMapper => "/mnt/windows/InputMapper",
            _ => return None,
        })
    }

    /// 6.9.2 `IsVersionSupport` (prefix list, incl. the `"5.2"` quirk that also accepts 5.2x).
    pub fn is_version_supported_692(&self) -> bool {
        const P: [&str; 27] = [
            "4.150", "4.160", "4.170", "4.180", "4.190", "4.200", "4.205", "4.210", "4.215", "4.220", "4.230", "4.240",
            "4.250", "4.260", "4.270", "4.280", "5.0.", "5.1.", "5.2", "5.3", "5.4", "5.5", "5.6", "5.7", "5.8", "5.9", "5.10",
        ];
        P.iter().any(|p| self.version.starts_with(p))
    }
}
