//! WAD3 texture archives and the miptex format shared with BSP.

use crate::util::{indexed_to_rgba, Bytes, Res};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone)]
pub struct MipTex {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Parses a miptex structure at `off`. Returns `Ok(None)` when the texture
/// is only a reference (pixels stored in a WAD).
pub fn parse_miptex(b: &Bytes, off: usize) -> Res<(String, u32, u32, Option<Vec<u8>>)> {
    let name = b.cstr(off, 16)?;
    let w = b.u32(off + 16)?;
    let h = b.u32(off + 20)?;
    let o0 = b.u32(off + 24)?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return Err(format!("текстура «{name}»: неверный размер {w}x{h}"));
    }
    if o0 == 0 {
        return Ok((name, w, h, None));
    }
    let npix = (w * h) as usize;
    let pixels = b.slice(off + o0 as usize, npix)?;
    // palette follows the 4 mip levels: npix * (1 + 1/4 + 1/16 + 1/64) + 2 bytes count
    let pal_off = off + o0 as usize + npix + npix / 4 + npix / 16 + npix / 64 + 2;
    let pal = b.slice(pal_off, 768)?;
    let transparent = name.starts_with('{');
    Ok((name, w, h, Some(indexed_to_rgba(pixels, pal, transparent))))
}

pub struct Wad {
    pub textures: HashMap<String, MipTex>,
}

impl Wad {
    pub fn load(path: &Path) -> Res<Wad> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let b = Bytes::new(&data);
        let id = b.slice(0, 4)?;
        if id != b"WAD3" && id != b"WAD2" {
            return Err("не WAD3".into());
        }
        let n = b.i32(4)?.max(0) as usize;
        let dir = b.i32(8)?.max(0) as usize;
        let mut textures = HashMap::new();
        for i in 0..n {
            let e = dir + i * 32;
            let Ok(pos) = b.i32(e) else { break };
            let typ = b.u8(e + 12)?;
            let comp = b.u8(e + 13)?;
            let name = b.cstr(e + 16, 16)?;
            if typ != 0x43 || comp != 0 {
                continue;
            }
            if let Ok((n2, w, h, Some(rgba))) = parse_miptex(&b, pos.max(0) as usize) {
                let key = if n2.is_empty() { name.to_ascii_lowercase() } else { n2.to_ascii_lowercase() };
                textures.insert(key, MipTex { name: n2, width: w, height: h, rgba });
            }
        }
        Ok(Wad { textures })
    }
}
