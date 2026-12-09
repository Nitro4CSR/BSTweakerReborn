//! BlueStacks 4/5 backends (replaces `BST.VmBlueStacksBase` + flavour DLLs).
//! Spec: `re/docs/02-bluestacks-backends.md`, 5.22 notes: `re/docs/07-bluestacks-5.22.md`.
//!
//! Implemented so far: BlueStacks 5 (`_nxt`) install lookup, `bluestacks.conf` editing, instance
//! discovery/titles, running detection, start and stop.

pub mod conf;
pub mod disks;
pub mod install;
pub mod patch_disk;
pub mod patch_exe;
pub mod patch_su;
pub mod instance;
pub mod root;
pub mod runtime;
pub mod version;

pub use conf::BlueStacksConf;
pub use install::Install;
pub use instance::Instance;
pub use runtime::RunState;
pub use version::{BsVersion, Caps};

use std::io;

/// One BlueStacks 5 installation (`BlueStacks5ArabicaVMMain("_nxt")` in 6.9.2).
#[derive(Debug, Clone)]
pub struct BlueStacks5 {
    pub install: Install,
}

impl BlueStacks5 {
    pub const DEFAULT_OEM: &'static str = "_nxt";
    /// BlueStacks 5 registry suffixes seen in the wild: global, MSI App Player, China (doc 13 §2).
    /// 6.9.2 only knew `_nxt` (and `_msi5` through the MSI flavour).
    pub const KNOWN_OEMS: [&'static str; 3] = ["_nxt", "_msi5", "_nxt_cn"];

    /// Every BlueStacks 5 install found on this machine, in `KNOWN_OEMS` order.
    pub fn detect_all() -> Vec<Self> {
        Self::KNOWN_OEMS.iter().filter_map(|o| Self::detect(o).ok()).collect()
    }

    pub fn detect(oem: &str) -> io::Result<Self> {
        Ok(Self { install: Install::detect(oem)? })
    }

    pub fn oem(&self) -> &str {
        &self.install.oem
    }

    pub fn load_conf(&self) -> io::Result<BlueStacksConf> {
        BlueStacksConf::load(self.install.conf_path())
    }

    /// 6.9.2 `GetList()`: make sure `bst.enable_adb_access=1` (writes the conf only if needed),
    /// then return all instances sorted by display name.
    pub fn list(&self) -> io::Result<Vec<Instance>> {
        let mut conf = self.load_conf()?;
        if conf.get("bst.enable_adb_access").and_then(|v| v.parse::<i32>().ok()) != Some(1) {
            conf.set("bst.enable_adb_access", "1");
            conf.save()?;
        }
        Ok(Self::instances_from(&conf))
    }

    pub fn instances_from(conf: &BlueStacksConf) -> Vec<Instance> {
        let mut v: Vec<Instance> = conf.instance_names().iter().map(|n| Instance::from_conf(conf, n)).collect();
        v.sort_by(|a, b| instance::compare_display(a.sort_name(), b.sort_name()));
        v
    }

    pub fn run_state(&self, vm: &str) -> RunState {
        runtime::run_state(vm, self.oem(), None)
    }

    /// Running state for many instances with a single pipe scan (what the 1 s monitor uses).
    pub fn run_states<'a>(&self, vms: impl IntoIterator<Item = &'a str>) -> Vec<(String, RunState)> {
        let pipes = runtime::list_pipes().unwrap_or_default();
        vms.into_iter().map(|vm| (vm.to_owned(), runtime::run_state(vm, self.oem(), Some(&pipes)))).collect()
    }

    pub fn start(&self, vm: &str) -> io::Result<()> {
        runtime::start(&self.install, vm)
    }

    pub fn stop(&self, vm: &str) -> io::Result<()> {
        runtime::stop(vm, self.oem())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_by_display_name() {
        let c = BlueStacksConf::parse(concat!(
            "bst.instance.Rvc64_1.android_id=\"a\"\nbst.instance.Rvc64_1.display_name=\"#2 b\"\n",
            "bst.instance.Rvc64.android_id=\"b\"\nbst.instance.Rvc64.display_name=\"#1 a\"\n",
        ));
        let names: Vec<_> = BlueStacks5::instances_from(&c).into_iter().map(|i| i.name).collect();
        assert_eq!(names, vec!["Rvc64", "Rvc64_1"]);
    }
}
