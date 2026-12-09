//! Byte-signature patching of BlueStacks' executables, ported 1:1 from BlueStacks-Root-GUI
//! (`integrity_patch.py`, `root_persistence.py`, GPL-3.0, read at v3.12.3 commit `a6b5d0d`).
//! Credit: RobThePCGuy/BlueStacks-Root-GUI. No bytes are copied from BlueStacks here; only the
//! located patch is written, and the original is always backed up to `<exe>.prepatch.bak` first.
//!
//! Two patches on `HD-Player.exe` (5.22.150.1014+):
//! * `UNLOCK_PLAYER`: `_isDiskVerificationRequired()` → `xor eax,eax ; ret` (disables the "illegally
//!   tampered" shutdown and turns on developer mode, which the guest `su` honours as "grant root to all").
//! * `DISK_INTEGRITY_CALL`: a belt-and-braces fallback that forces the `plrCheckDiskIntegrity` call site
//!   to "verified" (`mov al,1 ; nop×3`).
//!
//! One patch on `HD-MultiInstanceManager.exe`: NOP the call that resets `enable_root_access` back to 0.

use std::io::Read;
use std::path::{Path, PathBuf};

pub const BACKUP_SUFFIX: &str = ".prepatch.bak";

/// PE section as `(virtual_address, virtual_size, pointer_to_raw, size_of_raw)`.
type Section = (u32, u32, u32, u32);

/// RIP-relative `lea` ModR/M bytes (reg, [rip+disp32]).
const RIP_LEA_MODRM: [u8; 8] = [0x05, 0x0D, 0x15, 0x1D, 0x25, 0x2D, 0x35, 0x3D];

/// A located patch: match site found by `signature` (with `None` wildcards) or a `locator`, then
/// `patch_bytes` written at `match + patch_offset`; `expect_bytes` (a prefix of the original) guards it.
pub struct PatchSpec {
    pub name: &'static str,
    pub patch_offset: usize,
    pub expect_bytes: &'static [u8],
    pub patch_bytes: &'static [u8],
    pub matcher: Matcher,
}

pub enum Matcher {
    Signature(&'static [Option<u8>]),
    Locator(fn(&[u8]) -> Vec<usize>),
}

// --- minimal PE helpers (file offset <-> RVA) --------------------------------

/// `(image_base, [(virtual_address, _vsize, pointer_to_raw, size_of_raw)])`.
fn pe_image_base_and_sections(data: &[u8]) -> Option<(u64, Vec<Section>)> {
    let e_lfanew = u32::from_le_bytes(data.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if data.get(e_lfanew..e_lfanew + 4)? != b"PE\x00\x00" {
        return None;
    }
    let coff = e_lfanew + 4;
    let num_sections = u16::from_le_bytes(data.get(coff + 2..coff + 4)?.try_into().ok()?) as usize;
    let size_opt = u16::from_le_bytes(data.get(coff + 16..coff + 18)?.try_into().ok()?) as usize;
    let opt = coff + 20;
    let magic = u16::from_le_bytes(data.get(opt..opt + 2)?.try_into().ok()?);
    let image_base = if magic == 0x20B {
        u64::from_le_bytes(data.get(opt + 24..opt + 32)?.try_into().ok()?)
    } else {
        u32::from_le_bytes(data.get(opt + 28..opt + 32)?.try_into().ok()?) as u64
    };
    let sec_table = opt + size_opt;
    let mut sections: Vec<Section> = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let o = sec_table + i * 40;
        let vsize = u32::from_le_bytes(data.get(o + 8..o + 12)?.try_into().ok()?);
        let va = u32::from_le_bytes(data.get(o + 12..o + 16)?.try_into().ok()?);
        let sraw = u32::from_le_bytes(data.get(o + 16..o + 20)?.try_into().ok()?);
        let praw = u32::from_le_bytes(data.get(o + 20..o + 24)?.try_into().ok()?);
        sections.push((va, vsize, praw, sraw));
    }
    Some((image_base, sections))
}

fn file_offset_to_rva(sections: &[Section], foff: usize) -> Option<u64> {
    for &(va, _vsize, praw, sraw) in sections {
        let (praw, sraw) = (praw as usize, sraw as usize);
        if praw <= foff && foff < praw + sraw {
            return Some(va as u64 + (foff - praw) as u64);
        }
    }
    None
}

/// Every start offset in `data` matching `sig` (None = wildcard). First element must be concrete.
fn find_signature(data: &[u8], sig: &[Option<u8>]) -> Vec<usize> {
    let mut hits = Vec::new();
    let first = sig[0].expect("signature must start with a concrete byte");
    let n = sig.len();
    let mut start = 0;
    while let Some(rel) = data[start..].iter().position(|&b| b == first) {
        let idx = start + rel;
        if idx + n > data.len() {
            break;
        }
        if sig.iter().enumerate().all(|(k, s)| s.map_or(true, |v| data[idx + k] == v)) {
            hits.push(idx);
        }
        start = idx + 1;
    }
    hits
}

// --- UNLOCK_PLAYER: _isDiskVerificationRequired -> 0 -------------------------

/// MSVC prologue: `mov [rsp+8],rbx ; mov [rsp+10],rsi ; mov [rsp+18],rdi`.
const ISDVR_PROLOGUE: [u8; 15] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x48, 0x89, 0x7C, 0x24, 0x18];

/// Locate `_isDiskVerificationRequired()` via its `unlock_player.bin` string reference.
fn locate_isdiskverify(data: &[u8]) -> Vec<usize> {
    let Some((image_base, sections)) = pe_image_base_and_sections(data) else { return vec![] };
    let Some(s) = find_bytes(data, b"unlock_player.bin\x00", 0) else { return vec![] };
    let Some(str_rva) = file_offset_to_rva(&sections, s) else { return vec![] };
    let str_va = image_base + str_rva;
    let mut i = 0;
    while let Some(rel) = find_bytes(data, &[0x8D], i) {
        i = rel;
        if i + 5 > data.len() {
            break;
        }
        if i >= 1 && (data[i - 1] == 0x48 || data[i - 1] == 0x4C) && RIP_LEA_MODRM.contains(&data[i + 1]) {
            let lea_off = i - 1;
            if let Some(lea_rva) = file_offset_to_rva(&sections, lea_off) {
                let rel32 = i32::from_le_bytes(data[i + 2..i + 6].try_into().unwrap());
                if (image_base + lea_rva + 7).wrapping_add(rel32 as i64 as u64) == str_va {
                    // walk back to the prologue (anchored on its tail so an already-patched entry still matches)
                    let lo = lea_off.saturating_sub(0x800);
                    if let Some(tail) = rfind_bytes(&data[lo..lea_off], &ISDVR_PROLOGUE[3..]) {
                        return vec![lo + tail - 3];
                    }
                }
            }
        }
        i += 1;
    }
    vec![]
}

pub const UNLOCK_PLAYER: PatchSpec = PatchSpec {
    name: "_isDiskVerificationRequired -> 0 (unlock: integrity off + root grant)",
    patch_offset: 0,
    expect_bytes: &[0x48, 0x89, 0x5C],
    patch_bytes: &[0x31, 0xC0, 0xC3], // xor eax,eax ; ret
    matcher: Matcher::Locator(locate_isdiskverify),
};

/// `xor bl,bl ; mov [rsp+40h],bl ; call rel32 ; test al,al ; jz` → force the call result to 1.
pub const DISK_INTEGRITY_CALL: PatchSpec = PatchSpec {
    name: "plrCheckDiskIntegrity call (force 'verified')",
    patch_offset: 6,
    expect_bytes: &[0xE8],
    patch_bytes: &[0xB0, 0x01, 0x90, 0x90, 0x90], // mov al,1 ; nop ; nop ; nop
    matcher: Matcher::Signature(&[
        Some(0x32), Some(0xDB), Some(0x88), Some(0x5C), Some(0x24), Some(0x40),
        None, None, None, None, None, // E8 rel32
        Some(0x84), Some(0xC0), Some(0x74),
    ]),
};

// --- ROOT_RESET_NOP: MIM must stop zeroing enable_root_access ----------------

/// `lea r8,<str>; mov rdx,rax; lea rcx,[rbp+disp]; call build_key; nop; xor edx,edx; mov rcx,rax`.
const ROOT_WRITE_SHAPE: [Option<u8>; 28] = [
    Some(0x4C), Some(0x8D), Some(0x05), None, None, None, None, // lea r8, <string>
    Some(0x48), Some(0x8B), Some(0xD0), // mov rdx, rax
    Some(0x48), Some(0x8D), Some(0x8D), None, None, None, None, // lea rcx, [rbp+disp32]
    Some(0xE8), None, None, None, None, // call build_key
    Some(0x90), // nop
    Some(0x33), Some(0xD2), // xor edx, edx
    Some(0x48), Some(0x8B), Some(0xC8), // mov rcx, rax
];
const ROOT_WRITE_CALL_OFFSET: usize = 28;

fn locate_enable_root_write(data: &[u8]) -> Vec<usize> {
    let Some((image_base, sections)) = pe_image_base_and_sections(data) else { return vec![] };
    let Some(s) = find_bytes(data, b".enable_root_access\x00", 0) else { return vec![] };
    let Some(str_rva) = file_offset_to_rva(&sections, s) else { return vec![] };
    let str_va = image_base + str_rva;
    let mut hits = Vec::new();
    for cand in find_signature(data, &ROOT_WRITE_SHAPE) {
        if let Some(lea_rva) = file_offset_to_rva(&sections, cand) {
            let rel = i32::from_le_bytes(data[cand + 3..cand + 7].try_into().unwrap());
            if (image_base + lea_rva + 7).wrapping_add(rel as i64 as u64) == str_va {
                hits.push(cand);
            }
        }
    }
    hits
}

pub const ROOT_RESET_NOP: PatchSpec = PatchSpec {
    name: "MimBackend enable_root_access reset (preserve existing value)",
    patch_offset: ROOT_WRITE_CALL_OFFSET,
    expect_bytes: &[0xE8],
    patch_bytes: &[0x90, 0x90, 0x90, 0x90, 0x90],
    matcher: Matcher::Locator(locate_enable_root_write),
};

// --- byte helpers ------------------------------------------------------------

fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| from + p)
}

fn rfind_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).rev().find(|&i| &hay[i..i + needle.len()] == needle)
}

// --- apply / backup / restore ------------------------------------------------

fn hits_of(data: &[u8], spec: &PatchSpec) -> Vec<usize> {
    match spec.matcher {
        Matcher::Signature(sig) => find_signature(data, sig),
        Matcher::Locator(f) => f(data),
    }
}

/// Apply `spec` to `data` in place; `Ok(true)` if bytes changed, `Ok(false)` if not applicable or already done.
fn apply_to_buffer(data: &mut [u8], spec: &PatchSpec) -> Result<bool, String> {
    let hits = hits_of(data, spec);
    if hits.is_empty() {
        return Ok(false); // binary does not contain this check
    }
    if hits.len() > 1 {
        return Err(format!("{}: signature matched {} times; refusing to patch ambiguously", spec.name, hits.len()));
    }
    let at = hits[0] + spec.patch_offset;
    let cur = &data[at..at + spec.patch_bytes.len()];
    if cur == spec.patch_bytes {
        return Ok(false); // already patched
    }
    if &cur[..spec.expect_bytes.len()] != spec.expect_bytes {
        return Err(format!("{}: unexpected bytes at 0x{at:X}: {}", spec.name, hex(cur)));
    }
    data[at..at + spec.patch_bytes.len()].copy_from_slice(spec.patch_bytes);
    Ok(true)
}

pub fn is_file_patched(path: &Path, spec: &PatchSpec) -> Option<bool> {
    let data = std::fs::read(path).ok()?;
    let hits = hits_of(&data, spec);
    if hits.len() != 1 {
        return None;
    }
    let at = hits[0] + spec.patch_offset;
    Some(data.get(at..at + spec.patch_bytes.len()) == Some(spec.patch_bytes))
}

fn backup_path(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(BACKUP_SUFFIX);
    PathBuf::from(p)
}

/// Patch one executable with `specs`. Backs the original up to `<path>.prepatch.bak` (+ `.sha256` of the
/// patched file) before the first change. Returns `Ok(true)` if anything was written.
pub fn patch_file(path: &Path, specs: &[&PatchSpec]) -> Result<bool, String> {
    let mut data = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut changed = false;
    for spec in specs {
        if apply_to_buffer(&mut data, spec)? {
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    let bak = backup_path(path);
    // `path` on disk is still the original here (we only edited `data`), so it is safe to copy now.
    if !bak.exists() {
        std::fs::copy(path, &bak).map_err(|e| format!("backup {}: {e}", bak.display()))?;
    } else if sha256_file(path).ok() != sha256_file(&bak).ok() {
        // the live binary differs from the backup → BlueStacks updated it; archive the stale backup, refresh it
        let mut stale = bak.as_os_str().to_owned();
        stale.push(".old");
        let _ = std::fs::copy(&bak, PathBuf::from(stale));
        std::fs::copy(path, &bak).map_err(|e| format!("refresh backup {}: {e}", bak.display()))?;
    }
    std::fs::write(path, &data).map_err(|e| format!("write {}: {e}", path.display()))?;
    if let Ok(h) = sha256_file(path) {
        let mut meta = bak.as_os_str().to_owned();
        meta.push(".sha256");
        let _ = std::fs::write(PathBuf::from(meta), h);
    }
    Ok(true)
}

/// Restore the binary from its backup. Refuses when the live binary's hash no longer matches what
/// `patch_file` recorded (BlueStacks replaced it with a newer build — then it is already unpatched).
pub fn restore_file(path: &Path) -> Result<bool, String> {
    let bak = backup_path(path);
    if !bak.is_file() {
        return Ok(false);
    }
    let mut meta = bak.as_os_str().to_owned();
    meta.push(".sha256");
    let meta = PathBuf::from(meta);
    if let (Ok(recorded), Ok(current)) = (std::fs::read_to_string(&meta), sha256_file(path)) {
        let recorded = recorded.trim();
        if !recorded.is_empty() && recorded != current {
            return Err(format!(
                "{} changed since it was patched (BlueStacks likely updated it); refusing to restore the stale backup",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("exe")
            ));
        }
    }
    std::fs::copy(&bak, path).map_err(|e| format!("restore {}: {e}", path.display()))?;
    let _ = std::fs::remove_file(&meta);
    Ok(true)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

// --- SHA-256 (std only) ------------------------------------------------------

/// SHA-256 of a byte slice as lowercase hex (std-only).
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finish()
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finish())
}

struct Sha256 {
    state: [u32; 8],
    len: u64,
    buf: [u8; 64],
    n: usize,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19],
            len: 0,
            buf: [0; 64],
            n: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        while !data.is_empty() {
            let take = (64 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n == 64 {
                let block = self.buf;
                self.block(&block);
                self.n = 0;
            }
        }
    }

    fn block(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, wi) in w.iter_mut().enumerate().take(16) {
            *wi = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut s = self.state;
        for (i, &wi) in w.iter().enumerate() {
            let s1 = s[4].rotate_right(6) ^ s[4].rotate_right(11) ^ s[4].rotate_right(25);
            let ch = (s[4] & s[5]) ^ ((!s[4]) & s[6]);
            let t1 = s[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(Self::K[i]).wrapping_add(wi);
            let s0 = s[0].rotate_right(2) ^ s[0].rotate_right(13) ^ s[0].rotate_right(22);
            let maj = (s[0] & s[1]) ^ (s[0] & s[2]) ^ (s[1] & s[2]);
            let t2 = s0.wrapping_add(maj);
            s = [t1.wrapping_add(t2), s[0], s[1], s[2], s[3].wrapping_add(t1), s[4], s[5], s[6]];
        }
        for (a, b) in self.state.iter_mut().zip(s) {
            *a = a.wrapping_add(b);
        }
    }

    fn finish(mut self) -> String {
        let bits = self.len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.n != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.state.iter().map(|w| format!("{w:08x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known() {
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(h.finish(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let mut h = Sha256::new();
        h.update(b"");
        assert_eq!(h.finish(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn signature_wildcards() {
        let data = [0x00, 0x32, 0xDB, 0x88, 0x5C, 0x24, 0x40, 0xE8, 0x11, 0x22, 0x33, 0x44, 0x84, 0xC0, 0x74, 0x05];
        let hits = find_signature(&data, if let Matcher::Signature(s) = DISK_INTEGRITY_CALL.matcher { s } else { &[] });
        assert_eq!(hits, vec![1]);
    }

    #[test]
    fn apply_guards_and_patches() {
        let mut data = vec![0u8; 20];
        data[1..15].copy_from_slice(&[0x32, 0xDB, 0x88, 0x5C, 0x24, 0x40, 0xE8, 0x11, 0x22, 0x33, 0x44, 0x84, 0xC0, 0x74]);
        assert!(apply_to_buffer(&mut data, &DISK_INTEGRITY_CALL).unwrap());
        assert_eq!(&data[7..12], &[0xB0, 0x01, 0x90, 0x90, 0x90]);
        // second apply: already patched → no change
        assert!(!apply_to_buffer(&mut data, &DISK_INTEGRITY_CALL).unwrap());
    }
}
