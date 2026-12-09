//! Read/write the flat ext4 image inside an instance's `Data.vhdx` (VHDX) or legacy `Root.vhd` (dynamic VHD),
//! ported 1:1 from BlueStacks-Root-GUI `su_patch_offline.py` (GPL-3.0, v3.12.3). Credit: RobThePCGuy.
//!
//! The `Disk` trait exposes `block_size`, `max_entries`, `is_present`, `read`, `write`, so the guest-`su`
//! scanner (`patch_su.rs`) runs on either container unchanged. The instance MUST be shut down: the file
//! must not be open by BlueStacks.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const VHD_FOOTER_COOKIE: &[u8; 8] = b"conectix";
const DYN_COOKIE: &[u8; 8] = b"cxsparse";
const BAT_UNUSED: u32 = 0xFFFF_FFFF;
const VHDX_SIGNATURE: &[u8; 8] = b"vhdxfile";
const VHDX_REGION_TABLE_OFF: u64 = 0x30000;

// On-disk (little-endian) region/metadata GUIDs from the VHDX spec.
const VHDX_REG_BAT: [u8; 16] = [0x66, 0x77, 0xC2, 0x2D, 0x23, 0xF6, 0x00, 0x42, 0x9D, 0x64, 0x11, 0x5E, 0x9B, 0xFD, 0x4A, 0x08];
const VHDX_REG_META: [u8; 16] = [0x06, 0xA2, 0x7C, 0x8B, 0x90, 0x47, 0x9A, 0x4B, 0xB8, 0xFE, 0x57, 0x5F, 0x05, 0x0F, 0x88, 0x6E];
const VHDX_MD_FILEPARAMS: [u8; 16] = [0x37, 0x67, 0xA1, 0xCA, 0x36, 0xFA, 0x43, 0x4D, 0xB3, 0xB6, 0x33, 0xF0, 0xAA, 0x44, 0xE7, 0x6B];
const VHDX_MD_VDISKSIZE: [u8; 16] = [0x24, 0x42, 0xA5, 0x2F, 0x1B, 0xCD, 0x76, 0x48, 0xB2, 0x11, 0x5D, 0xBE, 0xD8, 0x3B, 0xF4, 0xB8];
const VHDX_MD_LOGSECSIZE: [u8; 16] = [0x1D, 0xBF, 0x41, 0x81, 0x6F, 0xA9, 0x09, 0x47, 0xBA, 0x47, 0xF2, 0x33, 0xA8, 0xFA, 0xAB, 0x5E];
const VHDX_MD_LOGSECSIZE_ALT: [u8; 16] = [0x1D, 0xBF, 0x41, 0x81, 0x6F, 0xA9, 0x09, 0x47, 0xBA, 0x47, 0xF2, 0x33, 0xA8, 0xFA, 0xAB, 0x5F];
const VHDX_MD_PHYSSECSIZE: [u8; 16] = [0xC7, 0x48, 0xA3, 0xCD, 0x5D, 0x44, 0x71, 0x44, 0x9C, 0xC9, 0xE9, 0x88, 0x52, 0x51, 0xC5, 0x56];
const VHDX_BAT_FULLY_PRESENT: u64 = 6;

pub trait Disk {
    fn block_size(&self) -> u64;
    fn max_entries(&self) -> u64;
    fn is_present(&self, blk: u64) -> bool;
    /// `Data.vhdx` only: a dirty metadata log (abrupt shutdown) that BlueStacks may replay over our writes.
    fn dirty(&self) -> bool {
        false
    }
    fn read(&mut self, flat: u64, size: usize) -> std::io::Result<Vec<u8>>;
    fn write(&mut self, flat: u64, data: &[u8]) -> std::io::Result<()>;
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Legacy dynamic VHD (`Root.vhd`): footer (big-endian) → `cxsparse` dynamic header → BAT.
pub struct DynamicVhd {
    f: File,
    bat: Vec<u32>,
    max_entries: u64,
    block_size: u64,
    bitmap_size: u64,
}

impl DynamicVhd {
    pub fn open(path: &Path, writable: bool) -> Result<Self, String> {
        let mut f = std::fs::OpenOptions::new().read(true).write(writable).open(path).map_err(|e| e.to_string())?;
        let filesize = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(filesize - 512)).map_err(|e| e.to_string())?;
        let mut footer = [0u8; 512];
        f.read_exact(&mut footer).map_err(|e| e.to_string())?;
        if &footer[..8] != VHD_FOOTER_COOKIE {
            return Err("not a VHD".into());
        }
        if u32::from_be_bytes(footer[60..64].try_into().unwrap()) != 3 {
            return Err("not a dynamic VHD".into());
        }
        let dyn_off = u64::from_be_bytes(footer[16..24].try_into().unwrap());
        f.seek(SeekFrom::Start(dyn_off)).map_err(|e| e.to_string())?;
        let mut dh = [0u8; 1024];
        f.read_exact(&mut dh).map_err(|e| e.to_string())?;
        if &dh[..8] != DYN_COOKIE {
            return Err("missing cxsparse header".into());
        }
        let bat_off = u64::from_be_bytes(dh[16..24].try_into().unwrap());
        let max_entries = u32::from_be_bytes(dh[28..32].try_into().unwrap()) as u64;
        let block_size = u32::from_be_bytes(dh[32..36].try_into().unwrap()) as u64;
        f.seek(SeekFrom::Start(bat_off)).map_err(|e| e.to_string())?;
        let mut raw = vec![0u8; max_entries as usize * 4];
        f.read_exact(&mut raw).map_err(|e| e.to_string())?;
        let bat = raw.chunks_exact(4).map(|c| u32::from_be_bytes(c.try_into().unwrap())).collect();
        let spb = block_size / 512;
        let bitmap_size = spb.div_ceil(8).div_ceil(512) * 512;
        Ok(Self { f, bat, max_entries, block_size, bitmap_size })
    }
}

impl Disk for DynamicVhd {
    fn block_size(&self) -> u64 {
        self.block_size
    }
    fn max_entries(&self) -> u64 {
        self.max_entries
    }
    fn is_present(&self, blk: u64) -> bool {
        blk < self.max_entries && self.bat[blk as usize] != BAT_UNUSED
    }
    fn read(&mut self, flat: u64, size: usize) -> std::io::Result<Vec<u8>> {
        let Self { f, bat, block_size, bitmap_size, .. } = self;
        let bs = *block_size;
        read_blocks(f, bs, flat, size, |fl| vhd_phys(bat, bs, *bitmap_size, fl))
    }
    fn write(&mut self, flat: u64, data: &[u8]) -> std::io::Result<()> {
        let Self { f, bat, block_size, bitmap_size, .. } = self;
        let bs = *block_size;
        let phys = vhd_phys(bat, bs, *bitmap_size, flat);
        write_block(f, bs, flat, data, phys)
    }
}

fn vhd_phys(bat: &[u32], block_size: u64, bitmap_size: u64, flat: u64) -> Option<u64> {
    let blk = (flat / block_size) as usize;
    if blk >= bat.len() || bat[blk] == BAT_UNUSED {
        return None;
    }
    Some(bat[blk] as u64 * 512 + bitmap_size + flat % block_size)
}

/// Dynamic VHDX (`Data.vhdx`): region table (1 MB) → BAT + metadata.
pub struct DynamicVhdx {
    f: File,
    phys_off: Vec<Option<u64>>,
    max_entries: u64,
    block_size: u64,
    dirty: bool,
}

impl DynamicVhdx {
    pub fn open(path: &Path, writable: bool) -> Result<Self, String> {
        let mut f = std::fs::OpenOptions::new().read(true).write(writable).open(path).map_err(|e| e.to_string())?;
        let mut sig = [0u8; 8];
        f.read_exact(&mut sig).map_err(|e| e.to_string())?;
        if &sig != VHDX_SIGNATURE {
            return Err("not a VHDX".into());
        }
        let dirty = log_dirty(&mut f);
        f.seek(SeekFrom::Start(VHDX_REGION_TABLE_OFF)).map_err(|e| e.to_string())?;
        let mut rhdr = [0u8; 16];
        f.read_exact(&mut rhdr).map_err(|e| e.to_string())?;
        if &rhdr[..4] != b"regi" {
            return Err("bad VHDX region table".into());
        }
        let entry_count = u32le(&rhdr, 8) as usize;
        let mut bat_off = None;
        let mut meta_off = None;
        for _ in 0..entry_count {
            let mut e = [0u8; 32];
            f.read_exact(&mut e).map_err(|x| x.to_string())?;
            let off = u64le(&e, 16);
            if e[..16] == VHDX_REG_BAT {
                bat_off = Some(off);
            } else if e[..16] == VHDX_REG_META {
                meta_off = Some(off);
            }
        }
        let (bat_off, meta_off) = match (bat_off, meta_off) {
            (Some(b), Some(m)) => (b, m),
            _ => return Err("VHDX missing BAT or Metadata region".into()),
        };
        f.seek(SeekFrom::Start(meta_off)).map_err(|e| e.to_string())?;
        let mut mhdr = [0u8; 32];
        f.read_exact(&mut mhdr).map_err(|e| e.to_string())?;
        if &mhdr[..8] != b"metadata" {
            return Err("bad VHDX metadata table".into());
        }
        let md_count = u16le(&mhdr, 10) as usize;
        let mut items: Vec<([u8; 16], u32)> = Vec::with_capacity(md_count);
        for _ in 0..md_count {
            let mut me = [0u8; 32];
            f.read_exact(&mut me).map_err(|x| x.to_string())?;
            items.push((me[..16].try_into().unwrap(), u32le(&me, 16)));
        }
        let mut md = |guid: &[u8; 16], len: usize| -> Option<u64> {
            let off = items.iter().find(|(g, _)| g == guid)?.1;
            let mut buf = vec![0u8; len];
            f.seek(SeekFrom::Start(meta_off + off as u64)).ok()?;
            f.read_exact(&mut buf).ok()?;
            Some(if len == 4 { u32le(&buf, 0) as u64 } else { u64le(&buf, 0) })
        };
        let block_size = md(&VHDX_MD_FILEPARAMS, 4).ok_or("VHDX missing block size")?;
        let virtual_size = md(&VHDX_MD_VDISKSIZE, 8).ok_or("VHDX missing disk size")?;
        let mut sector = 512u64;
        for g in [&VHDX_MD_LOGSECSIZE, &VHDX_MD_LOGSECSIZE_ALT, &VHDX_MD_PHYSSECSIZE] {
            if let Some(v) = md(g, 4) {
                sector = v;
                break;
            }
        }
        let chunk_ratio = (2u64.pow(23) * sector) / block_size;
        let max_entries = virtual_size.div_ceil(block_size);
        let mut phys_off = Vec::with_capacity(max_entries as usize);
        for blk in 0..max_entries {
            let idx = blk + blk / chunk_ratio;
            f.seek(SeekFrom::Start(bat_off + idx * 8)).map_err(|e| e.to_string())?;
            let mut eb = [0u8; 8];
            f.read_exact(&mut eb).map_err(|e| e.to_string())?;
            let entry = u64::from_le_bytes(eb);
            if entry & 0x7 == VHDX_BAT_FULLY_PRESENT {
                phys_off.push(Some(entry & !0xFFFFF));
            } else {
                phys_off.push(None);
            }
        }
        Ok(Self { f, phys_off, max_entries, block_size, dirty })
    }
}

/// Header sections at 64 KB / 128 KB; the higher SequenceNumber is active. Non-zero LogGuid (@48) = dirty.
fn log_dirty(f: &mut File) -> bool {
    let mut best_seq = -1i128;
    let mut dirty = false;
    for hoff in [0x10000u64, 0x20000] {
        if f.seek(SeekFrom::Start(hoff)).is_err() {
            continue;
        }
        let mut hdr = [0u8; 64];
        if f.read_exact(&mut hdr).is_err() || &hdr[..4] != b"head" {
            continue;
        }
        let seq = u64le(&hdr, 8) as i128;
        if seq > best_seq {
            best_seq = seq;
            dirty = hdr[48..64] != [0u8; 16];
        }
    }
    dirty
}

impl Disk for DynamicVhdx {
    fn block_size(&self) -> u64 {
        self.block_size
    }
    fn max_entries(&self) -> u64 {
        self.max_entries
    }
    fn is_present(&self, blk: u64) -> bool {
        self.phys_off.get(blk as usize).map(|o| o.is_some()).unwrap_or(false)
    }
    fn dirty(&self) -> bool {
        self.dirty
    }
    fn read(&mut self, flat: u64, size: usize) -> std::io::Result<Vec<u8>> {
        let Self { f, phys_off, block_size, .. } = self;
        let bs = *block_size;
        read_blocks(f, bs, flat, size, |fl| vhdx_phys(phys_off, bs, fl))
    }
    fn write(&mut self, flat: u64, data: &[u8]) -> std::io::Result<()> {
        let Self { f, phys_off, block_size, .. } = self;
        let bs = *block_size;
        let phys = vhdx_phys(phys_off, bs, flat);
        write_block(f, bs, flat, data, phys)
    }
}

fn vhdx_phys(phys_off: &[Option<u64>], block_size: u64, flat: u64) -> Option<u64> {
    let blk = (flat / block_size) as usize;
    phys_off.get(blk).and_then(|o| *o).map(|o| o + flat % block_size)
}

fn read_blocks(f: &mut File, block_size: u64, mut flat: u64, mut size: usize, phys: impl Fn(u64) -> Option<u64>) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    while size > 0 {
        let within = flat % block_size;
        let chunk = (size as u64).min(block_size - within) as usize;
        match phys(flat) {
            None => out.resize(out.len() + chunk, 0u8),
            Some(p) => {
                f.seek(SeekFrom::Start(p))?;
                let mut buf = vec![0u8; chunk];
                f.read_exact(&mut buf)?;
                out.extend_from_slice(&buf);
            }
        }
        flat += chunk as u64;
        size -= chunk;
    }
    Ok(out)
}

fn write_block(f: &mut File, block_size: u64, flat: u64, data: &[u8], phys: Option<u64>) -> std::io::Result<()> {
    let p = phys.ok_or_else(|| std::io::Error::other(format!("flat 0x{flat:X} not allocated")))?;
    if flat % block_size + data.len() as u64 > block_size {
        return Err(std::io::Error::other("write crosses block boundary"));
    }
    f.seek(SeekFrom::Start(p))?;
    f.write_all(data)
}

/// Open a `Data.vhdx` (VHDX) or `Root.vhd` (legacy dynamic VHD) transparently.
pub fn open_disk(path: &Path, writable: bool) -> Result<Box<dyn Disk>, String> {
    let mut sig = [0u8; 8];
    File::open(path).and_then(|mut f| f.read_exact(&mut sig)).map_err(|e| e.to_string())?;
    if &sig == VHDX_SIGNATURE {
        Ok(Box::new(DynamicVhdx::open(path, writable)?))
    } else {
        Ok(Box::new(DynamicVhd::open(path, writable)?))
    }
}
