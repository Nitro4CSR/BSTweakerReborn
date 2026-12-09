//! Device identity & location (6.9.2 `BlueStacksVMBaseDevice` / `BlueStacks5ArabicaVMDevice`).
//! Commands are verbatim copies of 6.9.2; see doc 03 §6.

use crate::{actions, Shell};

/// Property names per BlueStacks generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceProps {
    pub imei: &'static str,
    pub android_id: &'static str,
}

/// BlueStacks 5 (`BlueStacks5ArabicaVMDevice`).
pub const BS5: DeviceProps = DeviceProps { imei: "bst.imei_id", android_id: "bst.android_id" };
/// BlueStacks 4 (`BlueStacksVMBaseDevice`).
pub const BS4: DeviceProps = DeviceProps { imei: "persist.sys.devId", android_id: "ro.bst.device.android_id" };

pub const INIT_SH: &str = "/system/etc/init.sh";

/// `getprop <prop>` as root; returns the trimmed value (empty on error, like 6.9.2).
pub fn get_prop(sh: &dyn Shell, prop: &str) -> String {
    sh.root(&format!("getprop {prop}")).unwrap_or_default()
}

/// The shell commands of 6.9.2 `setProp(cmd, prop, value)` for a given `init.sh` match count.
/// Exposed separately so the logic can be tested against a copy of `init.sh` (`file`).
pub fn set_prop_commands(cmd: &str, prop: &str, value: &str, grep_count: &str, file: &str) -> Vec<String> {
    let mut v = Vec::new();
    if grep_count == "0" {
        // NB: 6.9.2 embeds a real newline inside the sed expression.
        v.push(format!("sed -i '1s/^/{cmd} {prop} {value}\n/' {file}"));
    } else {
        v.push(format!("sed -i 's/{cmd} {prop}.*/{cmd} {prop} {value}/g' {file}"));
    }
    v.push(format!("{cmd} {prop} {value}"));
    v
}

/// 6.9.2 `setProp`: persist `<cmd> <prop> <value>` in `init.sh` (insert as first line or replace),
/// then run it now. Success = the final command printed nothing. Requires a writable `/system`.
pub fn set_prop(sh: &dyn Shell, cmd: &str, prop: &str, value: &str) -> bool {
    set_prop_in(sh, cmd, prop, value, INIT_SH, true)
}

/// Same as [`set_prop`] but against `file`; `remount` controls the `/system` remount step.
pub fn set_prop_in(sh: &dyn Shell, cmd: &str, prop: &str, value: &str, file: &str, remount: bool) -> bool {
    let count = sh.root(&format!("cat {file} | grep -c '{prop}'")).unwrap_or_default();
    if remount {
        actions::remount_system(sh);
    }
    let cmds = set_prop_commands(cmd, prop, value, count.trim(), file);
    let (edit, apply) = (&cmds[0], &cmds[1]);
    let _ = sh.root(edit);
    sh.root(apply).map(|o| o.is_empty()).unwrap_or(false)
}

pub fn get_imei(sh: &dyn Shell, p: DeviceProps) -> String {
    get_prop(sh, p.imei)
}

pub fn get_android_id(sh: &dyn Shell, p: DeviceProps) -> String {
    get_prop(sh, p.android_id)
}

/// `SetIMEI`: non-empty value, `setprop <imei-prop> <value>` persisted in init.sh.
pub fn set_imei(sh: &dyn Shell, p: DeviceProps, value: &str) -> bool {
    !value.is_empty() && set_prop(sh, "setprop", p.imei, value)
}

/// `SetAndroidId`: `settings put secure android_id <v>` **and** `setprop <android-id-prop> <v>`, both persisted.
pub fn set_android_id(sh: &dyn Shell, p: DeviceProps, value: &str) -> bool {
    !value.is_empty() && set_prop(sh, "settings put secure", "android_id", value) && set_prop(sh, "setprop", p.android_id, value)
}

/// .NET `ToString("N14", en-US)` for |v| < 1000 (no group separators needed): 14 decimals.
pub fn format_n14(v: f64) -> String {
    format!("{v:.14}")
}

/// 6.9.2 `AnyVMDevice.SetGps` input handling: empty → 0, `,` → `.`, parse (invalid → 0).
pub fn parse_coord(s: &str) -> f64 {
    let s = if s.trim().is_empty() { "0".to_owned() } else { s.trim().replace(',', ".") };
    s.parse().unwrap_or(0.0)
}

pub const BS5_GPS_SERVICE: &str = "com.bluestacks.BstCommandProcessor/.BstCommandProcessorService";

pub fn gps_command_bs5(lat: f64, lon: f64) -> String {
    format!(
        "am startservice -n {BS5_GPS_SERVICE} -a setBstLocation --es latitude {} --es longitude {}",
        format_n14(lat),
        format_n14(lon)
    )
}

/// BS5 `SetGps` (root), success if the service intent is echoed back.
pub fn set_gps_bs5(sh: &dyn Shell, lat: f64, lon: f64) -> bool {
    sh.root(&gps_command_bs5(lat, lon))
        .map(|o| o.contains(&format!("act=setBstLocation cmp={BS5_GPS_SERVICE}")))
        .unwrap_or(false)
}

/// BS4 `SetGps` (broadcast), success on `Broadcast completed: result=0`.
pub fn set_gps_bs4(sh: &dyn Shell, lat: f64, lon: f64) -> bool {
    let c = format!("am broadcast -a android.action.BST_LOCATION_DATA -e latitude {} -e longitude {}", format_n14(lat), format_n14(lon));
    sh.root(&c).map(|o| o.contains("Broadcast completed: result=0")).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fake {
        log: RefCell<Vec<String>>,
        grep: &'static str,
    }
    impl Shell for Fake {
        fn root(&self, cmd: &str) -> Result<String, String> {
            self.log.borrow_mut().push(cmd.to_owned());
            Ok(if cmd.contains("grep -c") { self.grep.into() } else { String::new() })
        }
        fn user(&self, cmd: &str) -> Result<String, String> {
            self.root(cmd)
        }
    }

    #[test]
    fn set_prop_sequence_matches_692() {
        let f = Fake { log: RefCell::new(vec![]), grep: "0" };
        assert!(set_imei(&f, BS5, "490154203237518"));
        assert_eq!(
            *f.log.borrow(),
            vec![
                "cat /system/etc/init.sh | grep -c 'bst.imei_id'".to_string(),
                "mount -o remount,rw /system".into(),
                "sed -i '1s/^/setprop bst.imei_id 490154203237518\n/' /system/etc/init.sh".into(),
                "setprop bst.imei_id 490154203237518".into(),
            ]
        );
        let f = Fake { log: RefCell::new(vec![]), grep: "1" };
        assert!(set_prop(&f, "setprop", "bst.imei_id", "1"));
        assert_eq!(f.log.borrow()[2], "sed -i 's/setprop bst.imei_id.*/setprop bst.imei_id 1/g' /system/etc/init.sh");
    }

    #[test]
    fn empty_value_refused() {
        let f = Fake { log: RefCell::new(vec![]), grep: "0" };
        assert!(!set_imei(&f, BS5, ""));
        assert!(f.log.borrow().is_empty());
    }

    #[test]
    fn gps_format() {
        assert_eq!(parse_coord("52,52"), 52.52);
        assert_eq!(parse_coord(""), 0.0);
        assert_eq!(
            gps_command_bs5(52.52, -13.405),
            "am startservice -n com.bluestacks.BstCommandProcessor/.BstCommandProcessorService -a setBstLocation --es latitude 52.52000000000000 --es longitude -13.40500000000000"
        );
    }
}
