//! Guest-`su` patch inside an instance's disk, ported 1:1 from BlueStacks-Root-GUI `su_patch.py` +
//! `su_patch_offline.py` (GPL-3.0, v3.12.3). Credit: RobThePCGuy.
//!
//! On 5.22.150.1014+ the guest `su` grants root only to a signed whitelist; its one escape is
//! `isDeveloperMode()`. We rewrite that function to `mov al,1 ; ret` (always developer mode), so `su`
//! grants root to every app. The function is located by the string `"isDeveloperMode: Function started."`
//! referenced by a RIP-relative `lea`, so it is build-independent. Enable records the original bytes to a
//! `<disk>.suroot.json` sidecar; Disable restores from it. The instance MUST be shut down.

use crate::patch_disk::{open_disk, Disk};
use std::path::{Path, PathBuf};

const DEVMODE_STRING: &[u8] = b"isDeveloperMode: Function started.\x00";
/// `mov al,1 ; ret`.
const PATCH: [u8; 3] = [0xB0, 0x01, 0xC3];
/// 64-bit prologue `push rbx ; lea ...`.
const PROLOGUE64: [u8; 3] = [0x53, 0x48, 0x8D];
const RIP_LEA_MODRM: [u8; 8] = [0x05, 0x0D, 0x15, 0x1D, 0x25, 0x2D, 0x35, 0x3D];
const MAX_SCAN_BACK: u64 = 0x200000;
const MAX_ELF: usize = 0x200000;

/// ELF PT_LOAD segment `(p_vaddr, p_offset, p_filesz)`.
type Seg = (u64, u64, u64);

/// A9 static-64 fallback entry signature (fragmented static su where the string/function can't correlate).
const FALLBACK_SIG: [Option<u8>; 11] = [
    Some(0x53), Some(0x48), Some(0x8D), Some(0x3D), Some(0xA8), Some(0x66), Some(0x0E), Some(0x00), Some(0x31), Some(0xC0), Some(0xE8),
];

fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| from + p)
}

fn rfind_bytes(hay: &[u8], needle: &[u8], lo: usize, hi: usize) -> Option<usize> {
    let hi = hi.min(hay.len());
    if needle.len() > hi || lo > hi - needle.len() {
        return None;
    }
    (lo..=hi - needle.len()).rev().find(|&i| &hay[i..i + needle.len()] == needle)
}

/// PT_LOAD segments of an ELF as `(is64, [(p_vaddr, p_offset, p_filesz)])`.
fn elf_segments(data: &[u8]) -> Option<(bool, Vec<Seg>)> {
    if data.get(..4)? != b"\x7fELF" {
        return None;
    }
    let is64 = data.get(4)? == &2;
    let mut segs = Vec::new();
    if is64 {
        let e_phoff = u64::from_le_bytes(data.get(0x20..0x28)?.try_into().ok()?) as usize;
        let e_phentsize = u16::from_le_bytes(data.get(0x36..0x38)?.try_into().ok()?) as usize;
        let e_phnum = u16::from_le_bytes(data.get(0x38..0x3A)?.try_into().ok()?) as usize;
        for i in 0..e_phnum {
            let o = e_phoff + i * e_phentsize;
            if u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) == 1 {
                let p_offset = u64::from_le_bytes(data.get(o + 8..o + 16)?.try_into().ok()?);
                let p_vaddr = u64::from_le_bytes(data.get(o + 16..o + 24)?.try_into().ok()?);
                let p_filesz = u64::from_le_bytes(data.get(o + 32..o + 40)?.try_into().ok()?);
                segs.push((p_vaddr, p_offset, p_filesz));
            }
        }
    } else {
        let e_phoff = u32::from_le_bytes(data.get(0x1C..0x20)?.try_into().ok()?) as usize;
        let e_phentsize = u16::from_le_bytes(data.get(0x2A..0x2C)?.try_into().ok()?) as usize;
        let e_phnum = u16::from_le_bytes(data.get(0x2C..0x2E)?.try_into().ok()?) as usize;
        for i in 0..e_phnum {
            let o = e_phoff + i * e_phentsize;
            if u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) == 1 {
                let p_offset = u32::from_le_bytes(data.get(o + 4..o + 8)?.try_into().ok()?) as u64;
                let p_vaddr = u32::from_le_bytes(data.get(o + 8..o + 12)?.try_into().ok()?) as u64;
                let p_filesz = u32::from_le_bytes(data.get(o + 16..o + 20)?.try_into().ok()?) as u64;
                segs.push((p_vaddr, p_offset, p_filesz));
            }
        }
    }
    Some((is64, segs))
}

fn off_to_vaddr(segs: &[Seg], off: u64) -> Option<u64> {
    segs.iter().find(|&&(_, foff, fsz)| foff <= off && off < foff + fsz).map(|&(vaddr, foff, _)| vaddr + (off - foff))
}

/// File offset of the `isDeveloperMode()` entry in an unpatched su ELF, or None.
fn find_isdevmode_entry(data: &[u8]) -> Option<usize> {
    let s = find_bytes(data, DEVMODE_STRING, 0)?;
    let (is64, segs) = elf_segments(data)?;
    let str_vaddr = off_to_vaddr(&segs, s as u64)?;
    if is64 {
        let mut i = 0;
        while let Some(p) = find_bytes(data, &[0x8D], i) {
            i = p;
            if i + 5 > data.len() {
                break;
            }
            if i >= 1 && (data[i - 1] == 0x48 || data[i - 1] == 0x4C) && RIP_LEA_MODRM.contains(&data[i + 1]) {
                let rel = i32::from_le_bytes(data[i + 2..i + 6].try_into().unwrap());
                let lea_off = i - 1;
                if let Some(lea_vaddr) = off_to_vaddr(&segs, lea_off as u64) {
                    if (lea_vaddr + 7).wrapping_add(rel as i64 as u64) == str_vaddr {
                        let entry = lea_off - 1;
                        if data.get(entry..entry + 3) == Some(&PROLOGUE64) {
                            return Some(entry);
                        }
                        return matches!(data.get(lea_off..lea_off + 2), Some([0x48, 0x8D]) | Some([0x4C, 0x8D])).then_some(lea_off);
                    }
                }
            }
            i += 1;
        }
        return None;
    }
    // 32-bit PIE: get_pc_thunk `E8 00000000 5B 81 C3 imm32` → GOT base, then `8D 83 disp32` lea to the string.
    let thunk = [0xE8u8, 0x00, 0x00, 0x00, 0x00, 0x5B, 0x81, 0xC3];
    let mut i = 0;
    while let Some(p) = find_bytes(data, &thunk, i) {
        i = p;
        if let Some(call_vaddr) = off_to_vaddr(&segs, i as u64) {
            let ebx = (call_vaddr + 5).wrapping_add(i32::from_le_bytes(data[i + 8..i + 12].try_into().unwrap()) as i64 as u64);
            let wstart = i + 12;
            let window = &data[wstart..(wstart + 96).min(data.len())];
            let mut k = 0;
            while let Some(kp) = find_bytes(window, &[0x8D, 0x83], k) {
                k = kp;
                if k + 6 > window.len() {
                    break;
                }
                let disp = i32::from_le_bytes(window[k + 2..k + 6].try_into().unwrap());
                if ebx.wrapping_add(disp as i64 as u64) == str_vaddr {
                    if let Some(pe) = rfind_bytes(data, &[0x55, 0x89, 0xE5], i.saturating_sub(0x20), i) {
                        return Some(pe);
                    }
                }
                k += 2;
            }
        }
        i += 1;
    }
    None
}

/// Total ELF file size from its header (`e_shoff + e_shnum*e_shentsize`), or None.
fn elf_size(hdr: &[u8]) -> Option<u64> {
    if hdr.get(..4)? != b"\x7fELF" {
        return None;
    }
    let is64 = hdr.get(4)? == &2;
    let (e_shoff, e_shentsize, e_shnum) = if is64 {
        (u64::from_le_bytes(hdr.get(0x28..0x30)?.try_into().ok()?), u16::from_le_bytes(hdr.get(0x3A..0x3C)?.try_into().ok()?) as u64, u16::from_le_bytes(hdr.get(0x3C..0x3E)?.try_into().ok()?) as u64)
    } else {
        (u32::from_le_bytes(hdr.get(0x20..0x24)?.try_into().ok()?) as u64, u16::from_le_bytes(hdr.get(0x2E..0x30)?.try_into().ok()?) as u64, u16::from_le_bytes(hdr.get(0x30..0x32)?.try_into().ok()?) as u64)
    };
    (e_shoff != 0 && e_shnum != 0).then_some(e_shoff + e_shnum * e_shentsize)
}

/// `(state, entry_off, is64)` for a gated su ELF; state is patched/unpatched; None if not a gated su.
fn classify_elf_su(elf: &[u8]) -> Option<(bool, usize)> {
    let (is64, segs) = elf_segments(elf)?;
    if let Some(ent) = find_isdevmode_entry(elf) {
        return Some((false, ent)); // unpatched
    }
    // patched: the prologue is gone; re-find the orphaned string reference and confirm `b0 01 c3` at entry.
    let s = find_bytes(elf, DEVMODE_STRING, 0)?;
    let str_va = off_to_vaddr(&segs, s as u64)?;
    if is64 {
        let mut i = 0;
        while let Some(p) = find_bytes(elf, &PATCH, i) {
            i = p;
            if i + 8 > elf.len() {
                break;
            }
            if elf[i + 3] & 0xC7 == 0x05 {
                let rel = i32::from_le_bytes(elf[i + 4..i + 8].try_into().unwrap());
                if let Some(lea_next) = off_to_vaddr(&segs, (i + 1) as u64) {
                    if (lea_next + 7).wrapping_add(rel as i64 as u64) == str_va {
                        return Some((true, i));
                    }
                }
            }
            i += 1;
        }
        return None;
    }
    let thunk = [0xE8u8, 0x00, 0x00, 0x00, 0x00, 0x5B, 0x81, 0xC3];
    let mut i = 0;
    while let Some(p) = find_bytes(elf, &thunk, i) {
        i = p;
        if let Some(call_va) = off_to_vaddr(&segs, i as u64) {
            let ebx = (call_va + 5).wrapping_add(i32::from_le_bytes(elf[i + 8..i + 12].try_into().unwrap()) as i64 as u64);
            let wstart = i + 12;
            let w = &elf[wstart..(wstart + 96).min(elf.len())];
            let mut k = 0;
            while let Some(kp) = find_bytes(w, &[0x8D, 0x83], k) {
                k = kp;
                if k + 6 > w.len() {
                    break;
                }
                let disp = i32::from_le_bytes(w[k + 2..k + 6].try_into().unwrap());
                if ebx.wrapping_add(disp as i64 as u64) == str_va {
                    if let Some(pe) = rfind_bytes(elf, &PATCH, i.saturating_sub(0x20), i) {
                        return Some((true, pe));
                    }
                }
                k += 2;
            }
        }
        i += 1;
    }
    None
}

fn match_sig(hay: &[u8], sig: &[Option<u8>], start: usize) -> Option<usize> {
    let first = sig[0].unwrap();
    let mut i = start;
    while let Some(p) = find_bytes(hay, &[first], i) {
        i = p;
        if i + sig.len() > hay.len() {
            return None;
        }
        if sig.iter().enumerate().all(|(k, s)| s.map_or(true, |v| hay[i + k] == v)) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Every gated su's isDeveloperMode entry as `(flat_off, patched, is64)`. `pct` gets 0..100.
fn scan_su_entries(vhd: &mut dyn Disk, mut pct: impl FnMut(u8)) -> std::io::Result<Vec<(u64, bool, bool)>> {
    let marker = DEVMODE_STRING;
    let mut found: std::collections::BTreeMap<u64, (bool, bool)> = std::collections::BTreeMap::new();
    let mut seen_elf = std::collections::HashSet::new();
    let mut prev_tail: Vec<u8> = Vec::new();
    let tail_len = marker.len().max(FALLBACK_SIG.len()) + 8;
    let nblk = vhd.max_entries();
    let bs = vhd.block_size();
    for blk in 0..nblk {
        if blk & 0x1F == 0 {
            pct((100 * blk / nblk.max(1)) as u8);
        }
        if !vhd.is_present(blk) {
            prev_tail.clear();
            continue;
        }
        let flat = blk * bs;
        let data = vhd.read(flat, bs as usize)?;
        let mut hay = prev_tail.clone();
        hay.extend_from_slice(&data);
        let base = flat - prev_tail.len() as u64;
        // fallback: direct unpatched entry-signature matches (fragmented static su)
        let mut si = 0;
        while let Some(p) = match_sig(&hay, &FALLBACK_SIG, si) {
            found.entry(base + p as u64).or_insert((false, true));
            si = p + 1;
        }
        let mut pos = 0;
        while let Some(j) = find_bytes(&hay, marker, pos) {
            pos = j + 1;
            let str_flat = base + j as u64;
            let region_start = str_flat.saturating_sub(MAX_SCAN_BACK);
            let region = vhd.read(region_start, (str_flat - region_start) as usize)?;
            let mut search = region.len();
            while let Some(e) = rfind_bytes(&region, b"\x7fELF", 0, search) {
                search = e;
                let cand = region_start + e as u64;
                if seen_elf.contains(&cand) {
                    continue;
                }
                let hdr = vhd.read(cand, 64)?;
                let Some(size) = elf_size(&hdr) else { continue };
                if !(cand <= str_flat && str_flat < cand + size) {
                    continue;
                }
                let elf = vhd.read(cand, (size as usize).min(MAX_ELF))?;
                if let Some((patched, ent)) = classify_elf_su(&elf) {
                    let is64 = elf.get(4) == Some(&2);
                    seen_elf.insert(cand);
                    found.insert(cand + ent as u64, (patched, is64));
                    break;
                }
            }
        }
        let keep = data.len().min(tail_len);
        prev_tail = data[data.len() - keep..].to_vec();
    }
    Ok(found.into_iter().map(|(off, (p, a))| (off, p, a)).collect())
}

/// Read-only: every gated su entry in the disk as `(flat_off, patched, is64)`. Writes nothing. `progress`
/// gets a scan percentage line.
pub fn scan(disk_path: &Path, mut progress: impl FnMut(&str)) -> Result<Vec<(u64, bool, bool)>, String> {
    let mut vhd = open_disk(disk_path, false)?;
    let mut last = -1i16;
    scan_su_entries(vhd.as_mut(), |pc| {
        if pc as i16 != last {
            last = pc as i16;
            progress(&format!("scan {pc}%"));
        }
    })
    .map_err(|e| e.to_string())
}

pub fn sidecar_path(disk: &Path) -> PathBuf {
    let mut p = disk.as_os_str().to_owned();
    p.push(".suroot.json");
    PathBuf::from(p)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// Parse `{"patches":[{"offset":N,"orig":"xx xx xx"}]}` into `offset -> orig hex`. Minimal, matches the file
/// BlueStacks-Root-GUI writes (so either tool can undo the other's patch).
fn read_sidecar(path: &Path) -> std::collections::BTreeMap<u64, String> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return out };
    // the file is machine-written; parse offset/orig pairs in order without a full JSON parser
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(rel) = find_bytes(&bytes[i..], b"\"offset\"", 0) {
        let o = i + rel + 8;
        let rest = &text[o..];
        let num: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
        let Ok(offset) = num.parse::<u64>() else { break };
        let Some(orel) = find_bytes(bytes, b"\"orig\"", o) else { break };
        let after = &text[orel + 6..];
        let q1 = after.find('"');
        let orig = q1.and_then(|a| after[a + 1..].find('"').map(|b| after[a + 1..a + 1 + b].to_owned())).unwrap_or_default();
        out.insert(offset, orig);
        i = orel + 6;
    }
    out
}

fn write_sidecar(path: &Path, merged: &std::collections::BTreeMap<u64, String>) -> std::io::Result<()> {
    if merged.is_empty() {
        return Ok(());
    }
    let items: Vec<String> = merged.iter().map(|(o, h)| format!("    {{\n      \"offset\": {o},\n      \"orig\": \"{h}\"\n    }}")).collect();
    let text = format!("{{\n  \"patches\": [\n{}\n  ]\n}}", items.join(",\n"));
    std::fs::write(path, text)
}

/// Patch every gated su to grant app root; back up originals to `<disk>.suroot.json`. `progress` gets a
/// status line per step. Returns status lines.
pub fn enable(disk_path: &Path, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
    let sc = sidecar_path(disk_path);
    let mut merged = read_sidecar(&sc);
    let mut results = Vec::new();
    let mut vhd = open_disk(disk_path, true)?;
    if vhd.dirty() {
        progress("WARNING: this instance's disk was not shut down cleanly (dirty VHDX log); boot it once and fully close it before patching.");
    }
    progress("Scanning /system for su binaries...");
    let mut last_pc = -1i16;
    let entries = scan_su_entries(vhd.as_mut(), |pc| {
        if pc as i16 != last_pc {
            last_pc = pc as i16;
            progress(&format!("Scanning /system for su... {pc}%"));
        }
    })
    .map_err(|e| e.to_string())?;
    let n = entries.len();
    for (i, (off, patched, is64)) in entries.into_iter().enumerate() {
        let orig_hex = if is64 { "53 48 8d" } else { "55 89 e5" };
        let cur = vhd.read(off, 3).map_err(|e| e.to_string())?;
        if patched || cur == PATCH {
            merged.entry(off).or_insert_with(|| orig_hex.to_owned());
            results.push(format!("su@0x{off:X} already rooted"));
        } else {
            progress(&format!("Patching su {}/{} (offset 0x{off:X})...", i + 1, n));
            merged.entry(off).or_insert_with(|| hex(&cur));
            vhd.write(off, &PATCH).map_err(|e| e.to_string())?;
            let ok = vhd.read(off, 3).map_err(|e| e.to_string())? == PATCH;
            results.push(format!("su@0x{off:X} {} ({} -> {})", if ok { "rooted" } else { "write-verify FAILED" }, hex(&cur), hex(&PATCH)));
        }
        // persist after every entry so a later write failure can't orphan the recovery record
        write_sidecar(&sc, &merged).map_err(|e| e.to_string())?;
    }
    if merged.is_empty() && results.is_empty() {
        results.push("no gated su found — boot the instance once so Android populates /system/xbin/su in Data.vhdx, then shut it down and retry".into());
    }
    Ok(results)
}

/// Restore original su bytes from the sidecar (un-root), then delete it.
pub fn disable(disk_path: &Path, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
    let sc = sidecar_path(disk_path);
    if !sc.is_file() {
        return Ok(vec!["no backup sidecar — nothing to restore".into()]);
    }
    let patches = read_sidecar(&sc);
    let mut results = Vec::new();
    let mut vhd = open_disk(disk_path, true)?;
    if vhd.dirty() {
        progress("WARNING: this instance's disk was not shut down cleanly (dirty VHDX log); boot it once and fully close it before un-rooting.");
    }
    let total = patches.len();
    for (i, (off, orig_hex)) in patches.into_iter().enumerate() {
        progress(&format!("Restoring su {}/{}...", i + 1, total));
        let orig: Vec<u8> = orig_hex.split_whitespace().filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
        if orig.len() != 3 {
            results.push(format!("su@0x{off:X} bad sidecar entry; skipped"));
            continue;
        }
        let cur = vhd.read(off, 3).map_err(|e| e.to_string())?;
        if cur == orig[..] {
            results.push(format!("su@0x{off:X} already original"));
            continue;
        }
        // only restore when this still holds OUR patch; otherwise the ext4 block moved — skip to avoid clobbering
        if cur != PATCH {
            results.push(format!("su@0x{off:X} unexpected bytes ({}); skipped to avoid clobbering", hex(&cur)));
            continue;
        }
        vhd.write(off, &orig).map_err(|e| e.to_string())?;
        results.push(format!("su@0x{off:X} restored ({} -> {})", hex(&cur), hex(&orig)));
    }
    drop(vhd);
    let _ = std::fs::remove_file(&sc);
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_roundtrip() {
        let d = std::env::temp_dir().join(format!("bstr-su-{}.vhdx", std::process::id()));
        let sc = sidecar_path(&d);
        let mut m = std::collections::BTreeMap::new();
        m.insert(0x1000u64, "53 48 8d".to_owned());
        m.insert(0x2abcu64, "55 89 e5".to_owned());
        write_sidecar(&sc, &m).unwrap();
        let back = read_sidecar(&sc);
        assert_eq!(back.get(&0x1000).map(String::as_str), Some("53 48 8d"));
        assert_eq!(back.get(&0x2abc).map(String::as_str), Some("55 89 e5"));
        let _ = std::fs::remove_file(&sc);
    }

    #[test]
    fn devmode_patch_bytes() {
        assert_eq!(PATCH, [0xB0, 0x01, 0xC3]);
    }
}
