//! A small zip writer and reader for the Office files (OOXML packages are zips).
//! Writing: deflate, no zip64 (the files here are small). Reading: stored or
//! deflated entries from memory, each capped at [`MAX_ENTRY_BYTES`] inflated.

use std::io::{Read, Write};

/// Largest inflated entry read (guards against zip bombs).
pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
/// At most this many entries are read from one file.
const MAX_ENTRIES: usize = 5000;

/// The bytes of a zip holding `files` (name, data), in that order, deflated.
pub fn write(files: &[(String, Vec<u8>)]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data) in files {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data)?;
        let body = enc.finish()?;
        let offset = out.len() as u32;
        // Version needed, flags (bit 11: UTF-8 names), deflate, DOS time 1980-01-01.
        let common = |v: &mut Vec<u8>| {
            v.extend(20u16.to_le_bytes());
            v.extend(0x0800u16.to_le_bytes());
            v.extend(8u16.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            v.extend(0x0021u16.to_le_bytes());
            v.extend(crc.sum().to_le_bytes());
            v.extend((body.len() as u32).to_le_bytes());
            v.extend((data.len() as u32).to_le_bytes());
            v.extend((name.len() as u16).to_le_bytes());
            v.extend(0u16.to_le_bytes()); // extra
        };
        out.extend(0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend(name.as_bytes());
        out.extend(&body);
        cd.extend(0x0201_4b50u32.to_le_bytes());
        cd.extend(20u16.to_le_bytes()); // version made by
        common(&mut cd);
        cd.extend(0u16.to_le_bytes()); // comment
        cd.extend(0u16.to_le_bytes()); // disk
        cd.extend(0u16.to_le_bytes()); // internal attributes
        cd.extend(0u32.to_le_bytes()); // external attributes
        cd.extend(offset.to_le_bytes());
        cd.extend(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend(&cd);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((cd.len() as u32).to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    Ok(out)
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

/// Every entry of the zip in `bytes` (name, inflated data), in directory order.
pub fn read(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bad = || "not a valid Office (zip) file".to_string();
    let eocd = (0..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(bytes, i) == Some(0x0605_4b50))
        .ok_or_else(bad)?;
    let count = u16_at(bytes, eocd + 10).ok_or_else(bad)?;
    let mut i = u32_at(bytes, eocd + 16).ok_or_else(bad)?;
    if count > MAX_ENTRIES {
        return Err(bad());
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(bytes, i) != Some(0x0201_4b50) {
            return Err(bad());
        }
        let field = |o: usize| u16_at(bytes, i + o).ok_or_else(bad);
        let (method, comp, local) = (
            field(10)?,
            u32_at(bytes, i + 20).ok_or_else(bad)?,
            u32_at(bytes, i + 42).ok_or_else(bad)?,
        );
        let (n, e, c) = (field(28)?, field(30)?, field(32)?);
        let name = bytes.get(i + 46..i + 46 + n).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(name).into_owned();
        if u32_at(bytes, local) != Some(0x0403_4b50) {
            return Err(bad());
        }
        let start = local
            + 30
            + u16_at(bytes, local + 26).ok_or_else(bad)?
            + u16_at(bytes, local + 28).ok_or_else(bad)?;
        let raw = bytes.get(start..start + comp).ok_or_else(bad)?;
        let mut data = Vec::new();
        match method {
            0 => raw.take(MAX_ENTRY_BYTES).read_to_end(&mut data),
            8 => flate2::read::DeflateDecoder::new(raw)
                .take(MAX_ENTRY_BYTES)
                .read_to_end(&mut data),
            _ => return Err(bad()),
        }
        .map_err(|_| bad())?;
        out.push((name, data));
        i += 46 + n + e + c;
    }
    Ok(out)
}
