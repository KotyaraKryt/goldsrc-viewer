//! GoldSrc sprite (.spr, version 2) loader.

use crate::diag::Diag;
use crate::util::{is_pow2, Bytes, Res};
use std::path::Path;

pub struct Frame {
    pub origin: [i32; 2],
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Interval in seconds when the frame belongs to a group.
    pub interval: Option<f32>,
    pub group: Option<usize>,
}

pub struct Sprite {
    pub kind: i32,
    pub tex_format: i32,
    pub radius: f32,
    pub width: i32,
    pub height: i32,
    pub numframes: i32,
    pub beamlength: f32,
    pub synctype: i32,
    pub palette: Vec<u8>,
    pub palette_size: usize,
    pub frames: Vec<Frame>,
    pub diags: Vec<Diag>,
}

pub const TYPE_NAMES: [&str; 5] = [
    "VP_PARALLEL_UPRIGHT (вертикально, к камере)",
    "FACING_UPRIGHT (вертикально, к игроку)",
    "VP_PARALLEL (всегда к камере)",
    "ORIENTED (ориентирован в мире)",
    "VP_PARALLEL_ORIENTED (к камере, с поворотом)",
];
pub const FORMAT_NAMES: [&str; 4] = [
    "Normal (непрозрачный)",
    "Additive (аддитивный, чёрный = прозрачный)",
    "IndexAlpha (цвет = последний цвет палитры, индекс = прозрачность)",
    "AlphaTest (цвет #255 = прозрачный)",
];

impl Sprite {
    pub fn load(path: &Path) -> Res<Sprite> {
        let data = std::fs::read(path).map_err(|e| format!("не удалось прочитать файл: {e}"))?;
        let b = Bytes::new(&data);
        let id = b.slice(0, 4)?;
        if id != b"IDSP" {
            return Err(format!("неверная сигнатура {:?}, ожидается IDSP", String::from_utf8_lossy(id)));
        }
        let version = b.i32(4)?;
        if version != 2 {
            return Err(format!(
                "версия спрайта {version}, ожидается 2 (Half-Life). {}",
                if version == 1 { "Версия 1 — это спрайт Quake." } else { "" }
            ));
        }
        let mut diags = Vec::new();
        let kind = b.i32(8)?;
        let tex_format = b.i32(12)?;
        let radius = b.f32(16)?;
        let width = b.i32(20)?;
        let height = b.i32(24)?;
        let numframes = b.i32(28)?;
        let beamlength = b.f32(32)?;
        let synctype = b.i32(36)?;
        let palette_size = b.i16(40)?.max(0) as usize;
        let palette = b.slice(42, palette_size * 3)?.to_vec();
        let mut pal256 = palette.clone();
        pal256.resize(768, 0);
        let mut p = 42 + palette_size * 3;
        let mut frames = Vec::new();

        let read_frame = |p: &mut usize, interval: Option<f32>, group: Option<usize>| -> Res<Frame> {
            let ox = b.i32(*p)?;
            let oy = b.i32(*p + 4)?;
            let w = b.i32(*p + 8)?;
            let h = b.i32(*p + 12)?;
            if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
                return Err(format!("кадр с неверным размером {w}x{h}"));
            }
            let px = b.slice(*p + 16, (w * h) as usize)?;
            *p += 16 + (w * h) as usize;
            let mut rgba = Vec::with_capacity(px.len() * 4);
            for &i in px {
                let c = i as usize * 3;
                let (r, g, bb) = (pal256[c], pal256[c + 1], pal256[c + 2]);
                match tex_format {
                    1 => rgba.extend_from_slice(&[r, g, bb, 255]),
                    2 => rgba.extend_from_slice(&[pal256[765], pal256[766], pal256[767], i]),
                    3 => {
                        if i == 255 {
                            rgba.extend_from_slice(&[0, 0, 0, 0])
                        } else {
                            rgba.extend_from_slice(&[r, g, bb, 255])
                        }
                    }
                    _ => rgba.extend_from_slice(&[r, g, bb, 255]),
                }
            }
            Ok(Frame { origin: [ox, oy], width: w as u32, height: h as u32, rgba, interval, group })
        };

        for fi in 0..numframes.max(0) as usize {
            let ftype = match b.i32(p) {
                Ok(t) => t,
                Err(_) => {
                    diags.push(Diag::err("Файл обрезан", format!("Заявлено {numframes} кадров, а данные кончились на кадре {fi}. Игра упадёт или покажет мусор.")));
                    break;
                }
            };
            p += 4;
            if ftype == 0 {
                match read_frame(&mut p, None, None) {
                    Ok(f) => frames.push(f),
                    Err(e) => {
                        diags.push(Diag::err(format!("Кадр {fi} повреждён"), e));
                        break;
                    }
                }
            } else {
                let n = b.i32(p)?.max(0) as usize;
                p += 4;
                let mut intervals = Vec::new();
                for i in 0..n {
                    intervals.push(b.f32(p + i * 4)?);
                }
                p += n * 4;
                let mut ok = true;
                for (i, iv) in intervals.into_iter().enumerate() {
                    match read_frame(&mut p, Some(iv), Some(fi)) {
                        Ok(f) => frames.push(f),
                        Err(e) => {
                            diags.push(Diag::err(format!("Кадр {i} в группе {fi} повреждён"), e));
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    break;
                }
            }
        }

        let mut s = Sprite { kind, tex_format, radius, width, height, numframes, beamlength, synctype, palette, palette_size, frames, diags };
        s.check(data.len(), p);
        Ok(s)
    }

    fn check(&mut self, file_len: usize, end: usize) {
        let d = &mut self.diags;
        if !(0..=4).contains(&self.kind) {
            d.push(Diag::err("Неизвестный тип ориентации спрайта", format!("type = {}", self.kind)));
        }
        if !(0..=3).contains(&self.tex_format) {
            d.push(Diag::err("Неизвестный формат текстуры", format!("texFormat = {}", self.tex_format)));
        }
        if self.palette_size != 256 {
            d.push(Diag::warn(
                format!("Размер палитры {} (ожидается 256)", self.palette_size),
                "Движок ожидает 256 цветов. Для IndexAlpha цвет берётся из 256-го элемента — при меньшей палитре цвет будет чёрным/мусорным.",
            ));
        }
        if end < file_len {
            d.push(Diag::info("Лишние данные в конце файла", format!("{} байт после последнего кадра — не страшно, но признак кривого конвертера.", file_len - end)));
        }
        if self.tex_format == 1 && self.frames.iter().all(|f| f.rgba.chunks(4).all(|c| c[0] > 40 || c[1] > 40 || c[2] > 40)) && !self.frames.is_empty() {
            d.push(Diag::info(
                "Аддитивный спрайт без чёрного фона",
                "В режиме Additive прозрачен только чёрный цвет. Если весь кадр светлый — спрайт будет выглядеть как засвеченный прямоугольник.",
            ));
        }
        let mut big = false;
        let mut npot = false;
        for (i, f) in self.frames.iter().enumerate() {
            if f.width > 512 || f.height > 512 {
                big = true;
            }
            if !is_pow2(f.width) || !is_pow2(f.height) {
                npot = true;
            }
            if f.width as i32 > self.width || f.height as i32 > self.height {
                d.push(Diag::warn(
                    format!("Кадр {i} больше заявленного размера спрайта"),
                    format!("{}x{} > {}x{} из заголовка: кадр может обрезаться или неверно масштабироваться.", f.width, f.height, self.width, self.height),
                ));
            }
        }
        if big {
            d.push(Diag::warn("Кадры больше 512 px", "Старые версии GoldSrc (до HL25) и софтверный рендер не поддерживают такие спрайты — будут обрезаны или вызовут ошибку."));
        }
        if npot {
            d.push(Diag::info(
                "Размеры кадров не степень двойки",
                "Движок сам перемасштабирует такие кадры (gl_round_down), из-за чего спрайт может стать мыльным. Лучше 32/64/128/256.",
            ));
        }
        if self.frames.len() > 1000 {
            d.push(Diag::warn("Очень много кадров", "Каждый кадр — отдельная текстура; при сотнях кадров растёт расход видеопамяти и время загрузки."));
        }
        crate::diag::sort(d);
    }
}
