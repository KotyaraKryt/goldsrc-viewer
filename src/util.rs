//! Bounds-checked little-endian reading helpers and filesystem helpers.

use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub data: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn slice(&self, off: usize, len: usize) -> Res<&'a [u8]> {
        let end = off.checked_add(len).ok_or("переполнение смещения")?;
        self.data.get(off..end).ok_or_else(|| {
            format!(
                "чтение за пределами файла: смещение {off}, длина {len}, размер файла {}",
                self.data.len()
            )
        })
    }
    pub fn u8(&self, off: usize) -> Res<u8> {
        Ok(self.slice(off, 1)?[0])
    }
    pub fn i16(&self, off: usize) -> Res<i16> {
        let s = self.slice(off, 2)?;
        Ok(i16::from_le_bytes([s[0], s[1]]))
    }
    pub fn u16(&self, off: usize) -> Res<u16> {
        let s = self.slice(off, 2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    pub fn i32(&self, off: usize) -> Res<i32> {
        let s = self.slice(off, 4)?;
        Ok(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn u32(&self, off: usize) -> Res<u32> {
        let s = self.slice(off, 4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn f32(&self, off: usize) -> Res<f32> {
        let s = self.slice(off, 4)?;
        Ok(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn vec3(&self, off: usize) -> Res<[f32; 3]> {
        Ok([self.f32(off)?, self.f32(off + 4)?, self.f32(off + 8)?])
    }
    /// Reads a NUL-terminated fixed-size string.
    pub fn cstr(&self, off: usize, max: usize) -> Res<String> {
        let s = self.slice(off, max)?;
        let end = s.iter().position(|&b| b == 0).unwrap_or(max);
        Ok(decode_name(&s[..end]))
    }
    /// Index of a non-negative count/offset pair, checking that `count * stride` bytes fit.
    pub fn check_array(&self, what: &str, count: i32, offset: i32, stride: usize) -> Res<(usize, usize)> {
        if count < 0 || offset < 0 {
            return Err(format!("{what}: отрицательное количество/смещение ({count}, {offset})"));
        }
        let (c, o) = (count as usize, offset as usize);
        if c > 0 {
            self.slice(o, c.checked_mul(stride).ok_or("переполнение")?)
                .map_err(|e| format!("{what}: {e}"))?;
        }
        Ok((c, o))
    }
}

/// Finds a file in `dir` ignoring ASCII case (Linux filesystems are case sensitive,
/// but GoldSrc content is often authored on Windows).
pub fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    let mut cur = dir.to_path_buf();
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let entries = std::fs::read_dir(&cur).ok()?;
        let mut found = None;
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().eq_ignore_ascii_case(part) {
                let p = e.path();
                if (last && p.is_file()) || (!last && p.is_dir()) {
                    found = Some(p);
                    break;
                }
            }
        }
        cur = found?;
    }
    Some(cur)
}

/// Converts an 8-bit indexed image to RGBA.
pub fn indexed_to_rgba(pixels: &[u8], palette: &[u8], transparent_255: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for &i in pixels {
        let p = i as usize * 3;
        let (r, g, b) = if p + 2 < palette.len() {
            (palette[p], palette[p + 1], palette[p + 2])
        } else {
            (255, 0, 255)
        };
        if transparent_255 && i == 255 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            out.extend_from_slice(&[r, g, b, 255]);
        }
    }
    out
}

pub fn is_pow2(v: u32) -> bool {
    v != 0 && (v & (v - 1)) == 0
}

/// Magenta/black checkerboard used for missing textures.
pub fn checker_rgba(w: usize, h: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            if ((x / 8) + (y / 8)) % 2 == 0 {
                v.extend_from_slice(&[255, 0, 255, 255]);
            } else {
                v.extend_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    v
}

/// GoldSrc names are raw bytes: UTF-8 if valid, otherwise Windows-1251 (Russian tools),
/// with control bytes shown as '?'.
pub fn decode_name(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    }
    const HI: [char; 64] = [
        'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', //
        'ђ', '‘', '’', '“', '”', '•', '–', '—', '?', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', //
        ' ', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«', '¬', '-', '®', 'Ї', //
        '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї',
    ];
    b.iter()
        .map(|&c| match c {
            0x20..=0x7e => c as char,
            0x80..=0xbf => HI[(c - 0x80) as usize],
            0xc0..=0xff => char::from_u32(0x410 + (c - 0xc0) as u32).unwrap_or('?'),
            _ => '?',
        })
        .collect()
}

/// True if a decoded name looks like garbage bytes rather than text
/// (symbols, or Latin and Cyrillic letters mixed in one word).
pub fn looks_garbage(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    let ok = |c: char| c.is_ascii_graphic() || c == ' ' || matches!(c, 'А'..='я' | 'Ё' | 'ё');
    if !t.chars().all(ok) {
        return true;
    }
    t.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().any(|c| c.is_ascii_alphabetic()) && w.chars().any(|c| !c.is_ascii()))
}
