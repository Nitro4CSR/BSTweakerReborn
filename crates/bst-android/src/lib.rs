//! Guest-side helpers: shell command builders and procedures that run over a [`Shell`]
//! (replaces `BST.FileEx` *ExA classes, `Actions`, `BlueStacksVMBaseDevice`, …).
//! Spec: `re/docs/03-features.md`.

pub mod device;
pub mod fs;
pub mod random;

/// Root prefix used by BlueStacks images (`IAnyVMAdb.Su`).
pub const BSTK_SU: &str = "/system/xbin/bstk/su 0";

/// `RunAsRoot` command line; strips `busybox ` when the image has no busybox applets.
pub fn root_cmd(cmd: &str, specific_busybox: bool) -> String {
    let cmd = if specific_busybox { cmd.replace("busybox ", "") } else { cmd.to_owned() };
    format!("{BSTK_SU} {cmd}")
}

/// Something that can run guest shell commands (an instance over ADB, or a fake in tests).
pub trait Shell {
    /// `RunAsRoot`: output (trimmed) or an error message.
    fn root(&self, cmd: &str) -> Result<String, String>;
    /// `RunAsNoRoot`.
    fn user(&self, cmd: &str) -> Result<String, String>;
}

/// 6.9.2 `Actions` package helpers (commands and success checks copied verbatim).
pub mod actions {
    use super::Shell;

    /// `pm hide <pkg>` → success if output contains `hidden state: true`.
    pub fn hide(sh: &dyn Shell, pkg: &str) -> bool {
        sh.root(&format!("pm hide {pkg}")).map(|o| o.contains("hidden state: true")).unwrap_or(false)
    }

    /// `pm unhide <pkg>` → success if output contains `hidden state: false`.
    pub fn unhide(sh: &dyn Shell, pkg: &str) -> bool {
        sh.root(&format!("pm unhide {pkg}")).map(|o| o.contains("hidden state: false")).unwrap_or(false)
    }

    /// `mount -o remount,rw /system` (6.9.2 `FileExA.Remount`; output ignored).
    pub fn remount_system(sh: &dyn Shell) {
        let _ = sh.root("mount -o remount,rw /system");
    }
}

/// BlueStacks launcher package hidden by *Helpers → Hide Launcher* in 6.9.2 (BS5 ≤ 5.10).
/// **Does not exist on 5.22** (home is `com.uncube.launcher3`); see [`home_package`].
pub const BLUESTACKS_LAUNCHER: &str = "com.bluestacks.launcher";

/// Package exists for user 0 (`pm path` prints `package:<apk>`).
pub fn package_exists(sh: &dyn Shell, pkg: &str) -> bool {
    sh.root(&format!("pm path {pkg}")).map(|o| o.contains("package:")).unwrap_or(false)
}

/// Package of the current HOME activity
/// (`cmd package resolve-activity --brief -c android.intent.category.HOME -a android.intent.action.MAIN`,
/// last line `pkg/activity`).
pub fn home_package(sh: &dyn Shell) -> Option<String> {
    let out = sh
        .root("cmd package resolve-activity --brief -c android.intent.category.HOME -a android.intent.action.MAIN")
        .ok()?;
    let last = out.lines().last()?.trim();
    let pkg = last.split('/').next()?.trim();
    (!pkg.is_empty() && last.contains('/')).then(|| pkg.to_owned())
}

/// Launcher package for *Hide Launcher*: 6.9.2's package if installed, else the resolved HOME package.
/// (While the launcher is hidden HOME resolves elsewhere, so pass the remembered package to unhide.)
pub fn launcher_package(sh: &dyn Shell) -> Option<String> {
    if package_exists(sh, BLUESTACKS_LAUNCHER) {
        return Some(BLUESTACKS_LAUNCHER.to_owned());
    }
    home_package(sh).filter(|p| p != "android")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(fn(&str) -> String);
    impl Shell for Fake {
        fn root(&self, cmd: &str) -> Result<String, String> {
            Ok((self.0)(cmd))
        }
        fn user(&self, cmd: &str) -> Result<String, String> {
            self.root(cmd)
        }
    }

    #[test]
    fn launcher_on_522_resolves_home() {
        // 5.22: com.bluestacks.launcher missing, HOME = com.uncube.launcher3 (output seen in bench job 0023)
        let sh = Fake(|c| {
            if c.starts_with("pm path") {
                String::new()
            } else if c.starts_with("cmd package resolve-activity") {
                "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\ncom.uncube.launcher3/com.bluestacks.launcher.activity.HomeActivity".into()
            } else {
                String::new()
            }
        });
        assert_eq!(launcher_package(&sh).as_deref(), Some("com.uncube.launcher3"));
    }

    #[test]
    fn launcher_on_old_builds_keeps_692_package() {
        let sh = Fake(|c| if c.starts_with("pm path") { "package:/system/app/Launcher/Launcher.apk".into() } else { String::new() });
        assert_eq!(launcher_package(&sh).as_deref(), Some(BLUESTACKS_LAUNCHER));
    }
}
