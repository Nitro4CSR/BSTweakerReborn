//! Headless runner / test driver.
//!
//! The full `BSTweakerConsole.exe` replacement (monitors + HTTP API) comes with `bst-engine`;
//! for now this exposes the BlueStacks 5 backend for testing on a real install.

use bst_bluestacks::{BlueStacks5, RunState};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
usage: bst-cli [--oem _nxt] <command>
  info                 install paths and version
  list                 instances (name, title, adb port, running)
  status <vm>          running state of one instance
  start <vm> [--wait]  start HD-Player --instance <vm> (wait up to 120 s for the pipe)
  stop <vm> [--wait]   send the stop frame (wait up to 30 s until gone)
  watch [seconds]      print running-state changes every second (default 60 s)
  monitor [seconds]    run the engine monitors (running + ADB connected + adb server), print events
  shell <vm> [--root] <cmd...>   run a shell command through ADB (root = /system/xbin/bstk/su 0)
  adb-server [status|restart]    state of the adb server (HD-Adb)
  device <vm>                    read IMEI and Android ID
  set-imei <vm> <value|random>   set IMEI (6.9.2 method; runtime-only on 5.22)
  set-android-id <vm> <v|random> set Android ID (6.9.2 method; runtime-only on 5.22)
  gps <vm> <lat> <lon> | gps <vm> random   set location
  launcher <vm> hide|unhide [pkg]  Helpers -> Hide Launcher (resolves the real launcher on 5.22)
  set-android-id-conf <vm> <hex16>  persistent Android ID via bluestacks.conf (instance stopped; next boot)
  random imei|android-id|gps     print generated values (no device access)
  init-sh-test <vm>              run the init.sh edit logic on a temp copy (safe)
  conf get <key> | conf set <key> <value>   read/write bluestacks.conf (set: all instances must be stopped)
  fm <vm> ls <dir> | push <win-path> <dir> | pull <android-path> <win-dir> | mkdir|rm <path>   File Manager backend
  reset-data <vm> [--yes]        Factory Reset the 5.22 way (Data_orig template + sethduuid); prints the plan without --yes
  compact <vm> [--yes]           compact the data disk (BstkVMMgr modifymedium --compact); prints the plan without --yes
  zero-fill <vm>                 Helpers -> Prepare: fill free space in /data with zeros (instance running)
  root <vm> | unroot <vm>        root/un-root a patch-mode instance (BlueStacks-Root-GUI method; instance stopped, BlueStacks closed)
  unroot-engine                  restore HD-Player.exe / HD-MultiInstanceManager.exe from .prepatch.bak
  root-check <vm>                read-only: report engine-patch state and the guest-su entries in Data.vhdx
  fetch-assets                   download the Xposed Installer apk from F-Droid into the Utils folder
  xposed <vm> patch|unpatch      Xposed for Nougat 7.1: flip the boot.oat check (instance running and rooted)
  xposed <vm> install|flash      Xposed Installer apk / framework zip (needs the Utils folder's assets next to the exe)
  serve [seconds] [port]         HTTP API (doc 05) with the engine monitors, key `key`, 127.0.0.1:8888 by default";

fn state_str(s: RunState) -> String {
    format!("{} (pipe={} mutex={})", if s.is_running() { "RUNNING" } else { "stopped" }, s.pipe, s.mutex)
}

fn run(args: &[String]) -> Result<(), String> {
    let mut args = args.to_vec();
    let mut oem = BlueStacks5::DEFAULT_OEM.to_owned();
    if let Some(i) = args.iter().position(|a| a == "--oem") {
        oem = args.get(i + 1).cloned().ok_or("--oem needs a value")?;
        args.drain(i..=i + 1);
    }
    let wait = args.iter().any(|a| a == "--wait");
    let root = args.iter().any(|a| a == "--root");
    let yes = args.iter().any(|a| a == "--yes");
    args.retain(|a| a != "--wait" && a != "--root" && a != "--yes");
    let cmd = args.first().map(String::as_str).ok_or(USAGE)?;
    let bs = BlueStacks5::detect(&oem).map_err(|e| format!("BlueStacks{oem} not found: {e}"))?;
    let vm_arg = || args.get(1).cloned().ok_or_else(|| format!("{cmd}: missing <vm>\n{USAGE}"));

    match cmd {
        "info" => {
            let i = &bs.install;
            println!("oem              {}", i.oem);
            let caps = i.caps();
            println!("version          {}  (6.9.2 IsVersionSupport: {})", i.version, i.is_version_supported_692());
            println!("tested by 6.9.2  {}", caps.officially_supported_by_692());
            println!("android 13       {}", caps.android13());
            println!("patch mode       {}  (integrity check + su whitelist, su in Data.vhdx)", caps.patch_mode());
            println!("creatable        {}", caps.creatable_engines().join(", "));
            let others: Vec<_> = BlueStacks5::detect_all().into_iter().map(|b| b.install.oem).filter(|o| *o != i.oem).collect();
            if !others.is_empty() {
                println!("other installs   {}", others.join(", "));
            }
            println!("install_dir      {}", i.install_dir.display());
            println!("data_dir         {}", i.data_dir.display());
            println!("user_defined_dir {}", i.user_defined_dir.display());
            println!("conf             {}", i.conf_path().display());
        }
        "list" => {
            let list = bs.list().map_err(|e| format!("bluestacks.conf: {e}"))?;
            let states = bs.run_states(list.iter().map(|i| i.name.as_str()));
            println!("{:<12} {:<28} {:>6}  STATE", "NAME", "TITLE", "ADB");
            for (inst, (_, st)) in list.iter().zip(states) {
                let port = inst.adb_port.map(|p| p.to_string()).unwrap_or_else(|| "-".into());
                println!("{:<12} {:<28} {:>6}  {}", inst.name, inst.title(), port, state_str(st));
            }
        }
        "status" => println!("{}", state_str(bs.run_state(&vm_arg()?))),
        "start" => {
            let vm = vm_arg()?;
            if bs.run_state(&vm).is_running() {
                println!("{vm} already running");
                return Ok(());
            }
            bs.start(&vm).map_err(|e| format!("start {vm}: {e}"))?;
            println!("started HD-Player --instance {vm}");
            if wait {
                let t = std::time::Instant::now();
                let s = bst_bluestacks::runtime::wait_for(&vm, &oem, Duration::from_secs(120), |s| s.pipe);
                println!("after {:.1}s: {}", t.elapsed().as_secs_f32(), state_str(s));
            }
        }
        "stop" => {
            let vm = vm_arg()?;
            bs.stop(&vm).map_err(|e| format!("stop {vm}: {e}"))?;
            println!("stop frame sent to {vm}");
            if wait {
                let t = std::time::Instant::now();
                let s = bst_bluestacks::runtime::wait_for(&vm, &oem, Duration::from_secs(30), |s| !s.is_running());
                println!("after {:.1}s: {}", t.elapsed().as_secs_f32(), state_str(s));
            }
        }
        "watch" => {
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
            let names: Vec<String> = bs.list().map_err(|e| e.to_string())?.into_iter().map(|i| i.name).collect();
            let mut last: Vec<Option<bool>> = vec![None; names.len()];
            for tick in 0..secs {
                let states = bs.run_states(names.iter().map(String::as_str));
                for (k, (vm, st)) in states.iter().enumerate() {
                    if last[k] != Some(st.is_running()) {
                        println!("[{tick:>4}s] {vm:<12} {}", state_str(*st));
                        last[k] = Some(st.is_running());
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        "monitor" => {
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
            let engine = bst_engine::Engine::new(bs);
            let rx = engine.subscribe();
            engine.load().map_err(|e| e.to_string())?;
            let _mon = engine.spawn_monitors(Duration::from_millis(bst_engine::MONITOR_INTERVAL_MS));
            let t0 = std::time::Instant::now();
            while t0.elapsed() < Duration::from_secs(secs) {
                if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
                    println!("[{:>6.1}s] {ev:?}", t0.elapsed().as_secs_f32());
                }
            }
            for r in engine.rows() {
                println!("{:<10} running={} connected={} busy={} primary={} adb={:?}", r.name, r.is_running, r.is_connected, r.is_busy, r.is_primary, r.adb_port);
            }
        }
        "shell" => {
            let vm = vm_arg()?;
            let cmd = args.get(2..).map(|a| a.join(" ")).filter(|c| !c.is_empty()).ok_or("shell: missing <cmd>")?;
            let conf = bs.load_conf().map_err(|e| e.to_string())?;
            let inst = bst_bluestacks::Instance::from_conf(&conf, &vm);
            let dev = inst.adb().ok_or_else(|| format!("{vm}: no status.adb_port in bluestacks.conf"))?;
            if !dev.ensure_connected() {
                return Err(format!("{vm}: adb {} not reachable (instance running and booted?)", dev.serial()));
            }
            let out = if root { inst.run_as_root(&cmd) } else { inst.run_as_user(&cmd) };
            println!("{}", out.map_err(|e| e.to_string())?);
        }
        "adb-server" => {
            let srv = bst_adb::AdbServer::new(bs.install.adb_exe());
            if args.get(1).map(String::as_str) == Some("restart") {
                println!("restart: {:?}", srv.restart());
            }
            println!("adb server on port {}: {}", srv.port, match srv.version() { Ok(v) => format!("running, version {v}"), Err(e) => format!("not running ({e})") });
        }
        "set-android-id-conf" => {
            let vm = vm_arg()?;
            let v = args.get(2).cloned().ok_or("set-android-id-conf <vm> <16 hex digits>|random")?;
            let v = if v == "random" { bst_android::random::android_id().to_ascii_lowercase() } else { v };
            let engine = bst_engine::Engine::new(bs);
            engine.load().map_err(|e| e.to_string())?;
            if !engine.set_android_id_persistent(&vm, &v) {
                return Err(format!("{vm}: refused (instance running, bad value, or conf not writable)"));
            }
            println!("{vm}: android_id -> {v} (applies at next start)");
        }
        "random" => match args.get(1).map(String::as_str) {
            Some("imei") => println!("{}", bst_android::random::imei()),
            Some("android-id") => println!("{}", bst_android::random::android_id()),
            Some("gps") => {
                let (a, b) = bst_android::random::gps();
                println!("{} {}", bst_android::device::format_n14(a), bst_android::device::format_n14(b));
            }
            _ => return Err("random imei|android-id|gps".into()),
        },
        "device" | "set-imei" | "set-android-id" | "gps" | "launcher" => {
            let vm = vm_arg()?;
            let (engine, rx) = connected_engine(bs, &vm)?;
            let arg = |i: usize| args.get(i).cloned().ok_or_else(|| format!("{cmd}: missing argument\n{USAGE}"));
            let ok = match cmd {
                "device" => {
                    println!("IMEI       {}", engine.get_imei(&vm).unwrap_or_default());
                    println!("Android ID {}", engine.get_android_id(&vm).unwrap_or_default());
                    true
                }
                "set-imei" => {
                    let v = arg(2)?;
                    let v = if v == "random" { bst_android::random::imei() } else { v };
                    engine.set_imei(&vm, &v)
                }
                "set-android-id" => {
                    let v = arg(2)?;
                    let v = if v == "random" { bst_android::random::android_id() } else { v };
                    engine.set_android_id(&vm, &v)
                }
                "gps" => {
                    let (la, lo) = if arg(2)? == "random" {
                        let (a, b) = bst_android::random::gps();
                        (bst_android::device::format_n14(a), bst_android::device::format_n14(b))
                    } else {
                        (arg(2)?, arg(3)?)
                    };
                    engine.set_gps(&vm, &la, &lo)
                }
                _ => match arg(2)?.as_str() {
                    "hide" => match engine.launcher_hide(&vm) {
                        Some(p) => {
                            println!("hidden {p} (unhide with: launcher {vm} unhide {p})");
                            true
                        }
                        None => false,
                    },
                    "unhide" => engine.launcher_unhide(&vm, args.get(3).map(String::as_str)),
                    _ => return Err("launcher <vm> hide|unhide [package]".into()),
                },
            };
            for ev in rx.try_iter() {
                if let bst_engine::Event::Log(m) = ev {
                    println!("log: {m}");
                }
            }
            if !ok {
                return Err(format!("{cmd} failed"));
            }
        }
        "conf" => {
            let key = args.get(2).ok_or("conf get|set <key> [value]")?;
            match args.get(1).map(String::as_str) {
                Some("get") => println!("{}", bs.load_conf().map_err(|e| e.to_string())?.get(key).unwrap_or("<unset>")),
                Some("set") => {
                    let val = args.get(3).ok_or("conf set <key> <value>")?;
                    let names: Vec<String> = bs.list().map_err(|e| e.to_string())?.into_iter().map(|i| i.name).collect();
                    if let Some((vm, _)) = bs.run_states(names.iter().map(String::as_str)).into_iter().find(|(_, s)| s.is_running()) {
                        return Err(format!("refusing to write bluestacks.conf while {vm} is running (BlueStacks rewrites it)"));
                    }
                    let mut c = bs.load_conf().map_err(|e| e.to_string())?;
                    let old = c.get(key).unwrap_or("<unset>").to_owned();
                    c.set(key, val);
                    if c.is_dirty() {
                        c.save().map_err(|e| e.to_string())?;
                    }
                    println!("{key}: {old} -> {val}");
                }
                _ => return Err("conf get|set <key> [value]".into()),
            }
        }
        "init-sh-test" => {
            use bst_android::Shell;
            let vm = vm_arg()?;
            let (engine, _rx) = connected_engine(bs, &vm)?;
            let inst = engine.instance(&vm).ok_or("no such instance")?;
            let tmp = "/data/local/tmp/bst_initsh_test.sh";
            println!("copy: {:?}", inst.root(&format!("cp /system/etc/init.sh {tmp} && wc -l {tmp}")));
            for (round, val) in [(1, "first"), (2, "second")] {
                let ok = bst_android::device::set_prop_in(&inst, "setprop", "bst.reborn_test", val, tmp, false);
                println!("round {round} (value {val}): result={ok}");
                println!("  grep: {:?}", inst.root(&format!("grep -n 'bst.reborn_test' {tmp}")));
                println!("  getprop: {:?}", inst.root("getprop bst.reborn_test"));
            }
            println!("head: {:?}", inst.root(&format!("head -3 {tmp}")));
            println!("diff lines vs original: {:?}", inst.root(&format!("wc -l {tmp} /system/etc/init.sh")));
            println!("cleanup: {:?}", inst.root(&format!("rm -f {tmp}; setprop bst.reborn_test ''")));
        }
        "fm" => {
            // fm <vm> ls <dir> | push <win-path> <dir> | pull <android-path> <win-dir> | mkdir|rm <path>
            use bst_engine::fm::{self, CopyJob, Item, Progress, Source};
            let vm = vm_arg()?;
            let a = |i: usize| args.get(i).cloned().ok_or_else(|| format!("fm: missing argument\n{USAGE}"));
            let engine = bst_engine::Engine::new(bs.clone());
            engine.load().map_err(|e| e.to_string())?;
            engine.mark_connected(&vm, true);
            let src = Source::Vm(vm.clone());
            let prog = Progress::default();
            let item = |source: &Source, path: &str| -> Result<Item, String> {
                let parent = match source {
                    Source::Windows => std::path::Path::new(path).parent().map(|p| p.display().to_string()).unwrap_or_default(),
                    Source::Vm(_) => bst_android::fs::parent(path),
                };
                fm::list(&engine, source, &parent)?
                    .into_iter()
                    .find(|i| i.full.trim_end_matches(['/', '\\']) == path.trim_end_matches(['/', '\\']))
                    .ok_or_else(|| format!("{path}: not found"))
            };
            match a(2)?.as_str() {
                "ls" => {
                    for e in fm::list(&engine, &src, &a(3)?)? {
                        println!("{:<10} {:>6} {:>6} {:>10}  {}", e.attr.unwrap_or_default(), e.owner.unwrap_or(0), e.group.unwrap_or(0), e.len, e.name);
                    }
                }
                "push" | "pull" => {
                    let push = a(2)? == "push";
                    let (from, to) = if push { (Source::Windows, src.clone()) } else { (src.clone(), Source::Windows) };
                    let it = item(&from, &a(3)?)?;
                    let job = CopyJob { engine: &engine, from, to, overwrite: true, prog: &prog };
                    let st = job.run(&[it], &a(4)?)?;
                    println!("copied {} skipped {}", st.copied, st.skipped);
                }
                "mkdir" => fm::create_dir(&engine, &src, &a(3)?)?,
                "rm" => fm::delete(&engine, &src, &[a(3)?])?,
                other => return Err(format!("fm: unknown sub-command {other}")),
            }
            println!("ok");
        }
        "reset-data" => {
            let vm = vm_arg()?;
            let plan = bst_bluestacks::disks::plan_data_reset(&bs.install, &vm)?;
            println!("target   {}", plan.target.display());
            println!("template {}", plan.template.display());
            println!("uuid     {}", plan.uuid);
            if plan.drops_su_patch {
                println!("WARNING  {} exists: the reset removes the Root-GUI guest-su patch (re-run Root-GUI afterwards)", bst_bluestacks::disks::SUROOT_SIDECAR);
            }
            if !yes {
                println!("dry run: all apps, accounts and settings of {vm} would be erased. Re-run with --yes to do it.");
                return Ok(());
            }
            if bs.run_state(&vm).is_running() {
                return Err(format!("{vm} is running; stop it first"));
            }
            #[cfg(windows)]
            bst_bluestacks::disks::execute_data_reset(&bs.install, &plan, |s| println!("... {s}"))?;
            #[cfg(not(windows))]
            return Err("needs Windows".into());
            #[cfg(windows)]
            println!("done");
        }
        "compact" => {
            let vm = vm_arg()?;
            let disk = bst_bluestacks::disks::data_disk(&bs.install, &vm).ok_or_else(|| format!("{vm}: no data disk"))?;
            let size = std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0);
            println!("disk {} ({:.2} GiB)", disk.display(), size as f64 / (1u64 << 30) as f64);
            println!("cmd  BstkVMMgr.exe {}", bst_bluestacks::disks::compact_args(&disk).join(" "));
            if !yes {
                println!("dry run. Re-run with --yes to compact.");
                return Ok(());
            }
            if bs.run_state(&vm).is_running() {
                return Err(format!("{vm} is running; stop it first"));
            }
            #[cfg(windows)]
            {
                let out = bst_bluestacks::disks::compact(&bs.install, &disk)?;
                let after = std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0);
                println!("{}", out.trim());
                println!("done: {:.2} GiB -> {:.2} GiB", size as f64 / (1u64 << 30) as f64, after as f64 / (1u64 << 30) as f64);
            }
            #[cfg(not(windows))]
            return Err("needs Windows".into());
        }
        "xposed" => {
            let vm = vm_arg()?;
            let sub = args.get(2).map(String::as_str).unwrap_or("");
            let (engine, _rx) = connected_engine(bs, &vm)?;
            let want64 = bst_bluestacks::instance::bitness_from_name(&vm) == 64;
            let p = |l: &str| println!("  {l}");
            let lines = match sub {
                "patch" => engine.xposed_patch(&vm, true, p),
                "unpatch" => engine.xposed_patch(&vm, false, p),
                "install" => engine.xposed_install(&vm, p),
                "flash" => engine.xposed_flash(&vm, want64, p),
                _ => return Err("usage: xposed <vm> patch|unpatch|install|flash".into()),
            }?;
            for l in lines {
                println!("{l}");
            }
        }
        "fetch-assets" => {
            let p = bst_engine::xposed::fetch_installer(|l| println!("  {l}"))?;
            println!("ready: {}", p.display());
            println!("note: the Xposed framework zips (xposed-v89-sdk25-x86*.zip) have no stable download and do not");
            println!("      work on BlueStacks 5.22 (read-only /system); drop them in Utils\\ only for older builds.");
        }
        "root-check" => {
            let vm = vm_arg()?;
            for name in ["HD-Player.exe", "HD-MultiInstanceManager.exe"] {
                let exe = bs.install.install_dir.join(name);
                let specs: &[&bst_bluestacks::patch_exe::PatchSpec] = if name.starts_with("HD-Player") {
                    &[&bst_bluestacks::patch_exe::UNLOCK_PLAYER, &bst_bluestacks::patch_exe::DISK_INTEGRITY_CALL]
                } else {
                    &[&bst_bluestacks::patch_exe::ROOT_RESET_NOP]
                };
                let states: Vec<String> = specs.iter().map(|sp| format!("{}={:?}", sp.name, bst_bluestacks::patch_exe::is_file_patched(&exe, sp))).collect();
                println!("{name}: {}", states.join(", "));
            }
            match bst_bluestacks::root::su_disk(&bs.install, &vm) {
                Some(disk) => {
                    println!("su disk: {}", disk.display());
                    let entries = bst_bluestacks::patch_su::scan(&disk, |_| {})?;
                    println!("gated su entries: {}", entries.len());
                    for (off, patched, is64) in entries {
                        println!("  su@0x{off:X} {} {}", if patched { "PATCHED" } else { "unpatched" }, if is64 { "64" } else { "32" });
                    }
                }
                None => println!("no Data.vhdx/Root.vhd for {vm}"),
            }
        }
        "root" | "unroot" => {
            let vm = vm_arg()?;
            let engine = bst_engine::Engine::new(bs);
            engine.load().map_err(|e| e.to_string())?;
            let p = |l: &str| println!("  {l}");
            let lines = if cmd == "root" { engine.root_instance(&vm, p) } else { engine.unroot_instance(&vm, p) }?;
            for l in lines {
                println!("{l}");
            }
        }
        "unroot-engine" => {
            let engine = bst_engine::Engine::new(bs);
            engine.load().map_err(|e| e.to_string())?;
            for l in engine.unroot_engine(|l| println!("  {l}"))? {
                println!("{l}");
            }
        }
        "zero-fill" => {
            let vm = vm_arg()?;
            let (engine, _rx) = connected_engine(bs, &vm)?;
            let t0 = std::time::Instant::now();
            let ok = engine.zero_fill(&vm);
            println!("zero-fill {vm}: {ok} ({:.1} s)", t0.elapsed().as_secs_f32());
            if !ok {
                return Err("zero-fill failed".into());
            }
        }
        "serve" => {
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
            let mut cfg = bst_engine::web::WebConfig::default();
            if let Some(p) = args.get(2).and_then(|s| s.parse().ok()) {
                cfg.port = p;
            }
            let engine = bst_engine::Engine::new(bs);
            let rx = engine.subscribe();
            engine.load().map_err(|e| e.to_string())?;
            let _mon = engine.spawn_monitors(Duration::from_millis(bst_engine::MONITOR_INTERVAL_MS));
            let web = engine.start_web_server(cfg).map_err(|e| format!("bind: {e}"))?;
            println!("listening: {} prefixes {:?}", web.config.link("<vm>"), web.prefixes());
            let t0 = std::time::Instant::now();
            while t0.elapsed() < Duration::from_secs(secs) {
                if let Ok(bst_engine::Event::Log(m)) = rx.recv_timeout(Duration::from_millis(200)) {
                    println!("[{:>6.1}s] {m}", t0.elapsed().as_secs_f32());
                }
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// Engine with the list loaded and `vm` connected over ADB (no monitor thread needed).
fn connected_engine(bs: BlueStacks5, vm: &str) -> Result<(bst_engine::Engine, std::sync::mpsc::Receiver<bst_engine::Event>), String> {
    let engine = bst_engine::Engine::new(bs);
    engine.load().map_err(|e| e.to_string())?;
    let rx = engine.subscribe();
    let inst = engine.instance(vm).ok_or_else(|| format!("{vm}: unknown instance"))?;
    let dev = inst.adb().ok_or_else(|| format!("{vm}: no adb port"))?;
    if !dev.ensure_connected() {
        return Err(format!("{vm}: adb {} not reachable (instance running and booted?)", dev.serial()));
    }
    engine.mark_connected(vm, true);
    Ok((engine, rx))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
