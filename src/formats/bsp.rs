//! GoldSrc BSP (version 30) loader producing render-ready geometry and lightmap atlases.

use super::wad::{parse_miptex, Wad};
use crate::diag::Diag;
use crate::util::{find_ci, Bytes, Res};
use glam::Vec3;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const LM_PAGE: usize = 2048;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub lm: [f32; 2],
}

#[derive(Clone)]
pub struct Batch {
    pub model: usize,
    pub texture: usize,
    pub lm_page: usize,
    pub start: u32,
    pub count: u32,
}

pub struct BspTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// None = missing (not embedded and not found in any WAD).
    pub rgba: Option<Vec<u8>>,
    pub source: String,
}

impl BspTexture {
    pub fn is_sky(&self) -> bool {
        self.name.eq_ignore_ascii_case("sky")
    }
    pub fn is_tool(&self) -> bool {
        let n = self.name.to_ascii_lowercase();
        matches!(n.as_str(), "aaatrigger" | "clip" | "null" | "origin" | "hint" | "skip" | "bevel" | "solidhint" | "noclip")
    }
}

pub struct BModel {
    pub mins: Vec3,
    pub maxs: Vec3,
    pub origin: Vec3,
    pub numfaces: i32,
}

#[derive(Clone)]
pub struct Entity {
    pub props: Vec<(String, String)>,
}

impl Entity {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn classname(&self) -> &str {
        self.get("classname").unwrap_or("?")
    }
    pub fn origin(&self) -> Option<Vec3> {
        let v: Vec<f32> = self.get("origin")?.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
    }
    pub fn brush_model(&self) -> Option<usize> {
        self.get("model")?.strip_prefix('*')?.parse().ok()
    }
    pub fn angles(&self) -> Vec3 {
        if let Some(a) = self.get("angles") {
            let v: Vec<f32> = a.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 {
                return Vec3::new(v[0], v[1], v[2]);
            }
        }
        if let Some(a) = self.get("angle").and_then(|a| a.trim().parse::<f32>().ok()) {
            return Vec3::new(0.0, a, 0.0);
        }
        Vec3::ZERO
    }
}

pub fn parse_entities(s: &str) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut cur: Option<Entity> = None;
    let mut key: Option<String> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => cur = Some(Entity { props: vec![] }),
            '}' => {
                if let Some(e) = cur.take() {
                    out.push(e);
                }
            }
            '"' => {
                let mut tok = String::new();
                for c2 in chars.by_ref() {
                    if c2 == '"' {
                        break;
                    }
                    tok.push(c2);
                }
                if let Some(e) = cur.as_mut() {
                    match key.take() {
                        None => key = Some(tok),
                        Some(k) => e.props.push((k, tok)),
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Default, Clone)]
pub struct Counts {
    pub planes: usize,
    pub vertices: usize,
    pub nodes: usize,
    pub texinfo: usize,
    pub faces: usize,
    pub clipnodes: usize,
    pub leaves: usize,
    pub marksurfaces: usize,
    pub edges: usize,
    pub surfedges: usize,
    pub models: usize,
    pub textures: usize,
    pub lighting: usize,
    pub visibility: usize,
    pub entdata: usize,
    pub texdata: usize,
}

pub struct Bsp {
    pub path: PathBuf,
    pub vertices: Vec<Vertex>,
    pub batches: Vec<Batch>,
    pub textures: Vec<BspTexture>,
    pub lm_pages: Vec<Vec<u8>>,
    pub models: Vec<BModel>,
    pub entities: Vec<Entity>,
    pub counts: Counts,
    pub wads_found: Vec<PathBuf>,
    pub diags: Vec<Diag>,
    pub bounds: (Vec3, Vec3),
    pub alloc_blocks: Option<usize>,
}

struct Shelf {
    x: usize,
    y: usize,
    row_h: usize,
}

struct Atlas {
    pages: Vec<Vec<u8>>,
    cur: Shelf,
}

impl Atlas {
    fn new() -> Self {
        let mut a = Atlas { pages: vec![], cur: Shelf { x: 0, y: 0, row_h: 0 } };
        a.new_page();
        a
    }
    fn new_page(&mut self) {
        let mut p = vec![0u8; LM_PAGE * LM_PAGE * 4];
        // 4x4 white block at origin for fullbright faces
        for y in 0..4 {
            for x in 0..4 {
                let i = (y * LM_PAGE + x) * 4;
                p[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        self.pages.push(p);
        self.cur = Shelf { x: 4, y: 0, row_h: 4 };
    }
    fn alloc(&mut self, w: usize, h: usize) -> (usize, usize, usize) {
        if self.cur.x + w > LM_PAGE {
            self.cur.y += self.cur.row_h;
            self.cur.x = 0;
            self.cur.row_h = 0;
        }
        if self.cur.y + h > LM_PAGE {
            self.new_page();
            return self.alloc(w, h);
        }
        let r = (self.pages.len() - 1, self.cur.x, self.cur.y);
        self.cur.x += w;
        self.cur.row_h = self.cur.row_h.max(h);
        r
    }
}

/// Simulates GoldSrc's GL lightmap allocator (128x128 blocks, max 64 blocks).
/// Returns the number of blocks used, or None if "AllocBlock: full" would happen.
fn simulate_allocblock(sizes: &[(usize, usize)]) -> Option<usize> {
    const BW: usize = 128;
    const BH: usize = 128;
    const MAXL: usize = 64;
    let mut allocated = vec![[0usize; BW]; MAXL];
    let mut used = 0;
    'outer: for &(w, h) in sizes {
        for (texnum, alloc) in allocated.iter_mut().enumerate() {
            let mut best = BH;
            let mut bx = 0;
            let mut i = 0;
            while i + w < BW {
                let mut best2 = 0;
                let mut j = 0;
                while j < w {
                    if alloc[i + j] >= best {
                        break;
                    }
                    best2 = best2.max(alloc[i + j]);
                    j += 1;
                }
                if j == w {
                    bx = i;
                    best = best2;
                }
                i += 1;
            }
            if best + h > BH {
                continue;
            }
            for k in 0..w {
                alloc[bx + k] = best + h;
            }
            used = used.max(texnum + 1);
            continue 'outer;
        }
        return None;
    }
    Some(used)
}

/// Directories to search for WADs referenced by a map.
pub fn wad_search_dirs(map: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let maps_dir = map.parent().unwrap_or(Path::new("."));
    dirs.push(maps_dir.to_path_buf());
    if let Some(mod_dir) = maps_dir.parent() {
        dirs.push(mod_dir.to_path_buf());
        if let (Some(root), Some(modname)) = (mod_dir.parent(), mod_dir.file_name()) {
            let m = modname.to_string_lossy().to_string();
            for suffix in ["_downloads", "_addon", "_hd"] {
                dirs.push(root.join(format!("{m}{suffix}")));
            }
            dirs.push(root.join("cstrike"));
            dirs.push(root.join("valve"));
            if let Ok(rd) = std::fs::read_dir(root) {
                for e in rd.flatten() {
                    if e.path().is_dir() && !dirs.contains(&e.path()) {
                        dirs.push(e.path());
                    }
                }
            }
        }
    }
    dirs
}

impl Bsp {
    pub fn load(path: &Path, extra_wad_dirs: &[PathBuf]) -> Res<Bsp> {
        let data = std::fs::read(path).map_err(|e| format!("не удалось прочитать файл: {e}"))?;
        let b = Bytes::new(&data);
        let version = b.i32(0)?;
        if version != 30 {
            return Err(match version {
                29 => "BSP версии 29 — это карта Quake 1, не GoldSrc".into(),
                0x50534256 => "это карта Source/Quake 3 (VBSP/IBSP), не GoldSrc".into(),
                _ => format!("неизвестная версия BSP: {version} (ожидается 30)"),
            });
        }
        let mut lumps = [(0usize, 0usize); 15];
        for (i, l) in lumps.iter_mut().enumerate() {
            let o = b.i32(4 + i * 8)?;
            let n = b.i32(8 + i * 8)?;
            if o < 0 || n < 0 {
                return Err(format!("лумп {i} имеет отрицательное смещение/длину"));
            }
            b.slice(o as usize, n as usize).map_err(|e| format!("лумп {i} выходит за пределы файла: {e}"))?;
            *l = (o as usize, n as usize);
        }
        let mut diags = Vec::new();
        // Blue Shift swaps entities and planes lumps.
        let looks_like_ents = |l: (usize, usize)| l.1 > 0 && data[l.0..].iter().take(8).any(|&c| c == b'{');
        if !looks_like_ents(lumps[0]) && looks_like_ents(lumps[1]) {
            lumps.swap(0, 1);
            diags.push(Diag::info("Формат Blue Shift", "Лумпы entities и planes переставлены (карта из Half-Life: Blue Shift). Обычный CS 1.6 такую карту не загрузит."));
        }
        let lump = |i: usize| lumps[i];

        let counts = Counts {
            entdata: lump(0).1,
            planes: lump(1).1 / 20,
            texdata: lump(2).1,
            vertices: lump(3).1 / 12,
            visibility: lump(4).1,
            nodes: lump(5).1 / 24,
            texinfo: lump(6).1 / 40,
            faces: lump(7).1 / 20,
            lighting: lump(8).1,
            clipnodes: lump(9).1 / 8,
            leaves: lump(10).1 / 28,
            marksurfaces: lump(11).1 / 2,
            edges: lump(12).1 / 4,
            surfedges: lump(13).1 / 4,
            models: lump(14).1 / 64,
            textures: if lump(2).1 >= 4 { b.i32(lump(2).0)?.max(0) as usize } else { 0 },
        };

        // entities
        let ent_bytes = b.slice(lump(0).0, lump(0).1)?;
        let ent_str = String::from_utf8_lossy(ent_bytes.split(|&c| c == 0).next().unwrap_or(&[]));
        let entities = parse_entities(&ent_str);

        // textures
        let mut textures = Vec::new();
        let (to, tl) = lump(2);
        let mut missing_ext = Vec::new();
        for i in 0..counts.textures {
            let off = b.i32(to + 4 + i * 4).unwrap_or(-1);
            if off < 0 || tl == 0 {
                textures.push(BspTexture { name: format!("<нет #{i}>"), width: 64, height: 64, rgba: None, source: "отсутствует в BSP".into() });
                continue;
            }
            match parse_miptex(&b, to + off as usize) {
                Ok((name, w, h, rgba)) => {
                    let embedded = rgba.is_some();
                    if !embedded {
                        missing_ext.push(i);
                    }
                    textures.push(BspTexture { name, width: w, height: h, rgba, source: if embedded { "встроена в BSP".into() } else { String::new() } });
                }
                Err(e) => {
                    diags.push(Diag::err(format!("Повреждена текстура #{i}"), e));
                    textures.push(BspTexture { name: format!("<повреждена #{i}>"), width: 64, height: 64, rgba: None, source: "повреждена".into() });
                }
            }
        }

        // WADs
        let mut wads_found = Vec::new();
        let world = entities.first();
        let wad_list: Vec<String> = world
            .and_then(|w| w.get("wad"))
            .map(|s| s.split(';').map(|x| x.trim().replace('\\', "/")).filter(|x| !x.is_empty()).collect())
            .unwrap_or_default();
        let mut search = extra_wad_dirs.to_vec();
        search.extend(wad_search_dirs(path));
        if !missing_ext.is_empty() {
            let mut loaded: Vec<(String, Wad)> = Vec::new();
            let mut missing_wads = Vec::new();
            for w in &wad_list {
                let base = w.rsplit('/').next().unwrap_or(w).to_string();
                let found = search.iter().find_map(|d| find_ci(d, &base));
                match found {
                    Some(p) => match Wad::load(&p) {
                        Ok(wad) => {
                            wads_found.push(p);
                            loaded.push((base, wad));
                        }
                        Err(e) => diags.push(Diag::err(format!("WAD {base} не читается"), e)),
                    },
                    None => missing_wads.push(base),
                }
            }
            let mut still_missing = Vec::new();
            for &i in &missing_ext {
                let key = textures[i].name.to_ascii_lowercase();
                if let Some((wname, t)) = loaded.iter().find_map(|(n, w)| w.textures.get(&key).map(|t| (n, t))) {
                    let tex = &mut textures[i];
                    if t.width != tex.width || t.height != tex.height {
                        diags.push(Diag::warn(
                            format!("Текстура «{}» в {wname} другого размера", tex.name),
                            format!("В карте {}x{}, в WAD {}x{}. Текстура будет растянута — вероятно, WAD другой версии, чем при компиляции.", tex.width, tex.height, t.width, t.height),
                        ));
                    }
                    tex.rgba = Some(t.rgba.clone());
                    tex.width = t.width;
                    tex.height = t.height;
                    tex.source = wname.clone();
                } else {
                    still_missing.push(textures[i].name.clone());
                    textures[i].source = "НЕ НАЙДЕНА".into();
                }
            }
            if !missing_wads.is_empty() {
                diags.push(Diag::err(
                    format!("Не найдены WAD-файлы: {}", missing_wads.join(", ")),
                    "Карта ссылается на эти WAD (ключ «wad» в worldspawn). У игрока без них будет ошибка «Couldn't open WAD» / «Texture not found» и вылет. \
                     Либо положите WAD рядом (cstrike/ или cstrike_downloads/), либо перекомпилируйте карту с -wadinclude, чтобы встроить текстуры в BSP.",
                ));
            }
            if !still_missing.is_empty() {
                let shown: Vec<_> = still_missing.iter().take(30).cloned().collect();
                diags.push(Diag::err(
                    format!("Не найдено текстур: {}", still_missing.len()),
                    format!(
                        "Показаны шахматкой. Список: {}{}",
                        shown.join(", "),
                        if still_missing.len() > 30 { " …" } else { "" }
                    ),
                ));
            }
        }

        // geometry
        let vtx = |i: usize| -> Res<Vec3> { Ok(Vec3::from_array(b.vec3(lump(3).0 + i * 12)?)) };
        let mut models = Vec::new();
        for i in 0..counts.models {
            let p = lump(14).0 + i * 64;
            models.push(BModel {
                mins: Vec3::from_array(b.vec3(p)?),
                maxs: Vec3::from_array(b.vec3(p + 12)?),
                origin: Vec3::from_array(b.vec3(p + 24)?),
                numfaces: b.i32(p + 60)?,
            });
        }
        let mut face_model = vec![0usize; counts.faces];
        for i in 0..counts.models {
            let p = lump(14).0 + i * 64;
            let first = b.i32(p + 56)?.max(0) as usize;
            let num = b.i32(p + 60)?.max(0) as usize;
            for f in first..(first + num).min(counts.faces) {
                face_model[f] = i;
            }
        }

        struct FaceOut {
            model: usize,
            tex: usize,
            page: usize,
            verts: Vec<Vertex>,
        }
        let mut atlas = Atlas::new();
        let mut faces_out: Vec<FaceOut> = Vec::new();
        let mut alloc_sizes = Vec::new();
        let mut bad_extents = 0usize;
        let mut huge_lm = 0usize;
        let mut bmin = Vec3::splat(f32::MAX);
        let mut bmax = Vec3::splat(f32::MIN);
        let has_light = counts.lighting > 0;

        for fi in 0..counts.faces {
            let p = lump(7).0 + fi * 20;
            let firstedge = b.i32(p + 4)?;
            let numedges = b.i16(p + 8)?;
            let texinfo = b.i16(p + 10)? as u16 as usize;
            let styles = [b.u8(p + 12)?, b.u8(p + 13)?, b.u8(p + 14)?, b.u8(p + 15)?];
            let lightofs = b.i32(p + 16)?;
            if numedges < 3 || texinfo >= counts.texinfo || firstedge < 0 {
                continue;
            }
            let ti = lump(6).0 + texinfo * 40;
            let mut vecs = [[0f32; 4]; 2];
            for (r, row) in vecs.iter_mut().enumerate() {
                for (c, v) in row.iter_mut().enumerate() {
                    *v = b.f32(ti + (r * 4 + c) * 4)?;
                }
            }
            let miptex = b.i32(ti + 32)?.max(0) as usize;
            let flags = b.i32(ti + 36)?;
            let special = flags & 1 != 0;
            let mut poly = Vec::with_capacity(numedges as usize);
            for e in 0..numedges as usize {
                let se = b.i32(lump(13).0 + (firstedge as usize + e) * 4)?;
                let ei = se.unsigned_abs() as usize;
                let eo = lump(12).0 + ei * 4;
                let v = if se >= 0 { b.u16(eo)? } else { b.u16(eo + 2)? } as usize;
                poly.push(vtx(v)?);
            }
            for v in &poly {
                bmin = bmin.min(*v);
                bmax = bmax.max(*v);
            }
            let (tw, th) = textures.get(miptex).map(|t| (t.width as f32, t.height as f32)).unwrap_or((64.0, 64.0));
            let st: Vec<(f64, f64)> = poly
                .iter()
                .map(|v| {
                    let s = v.x as f64 * vecs[0][0] as f64 + v.y as f64 * vecs[0][1] as f64 + v.z as f64 * vecs[0][2] as f64 + vecs[0][3] as f64;
                    let t = v.x as f64 * vecs[1][0] as f64 + v.y as f64 * vecs[1][1] as f64 + v.z as f64 * vecs[1][2] as f64 + vecs[1][3] as f64;
                    (s, t)
                })
                .collect();
            let (mut smin, mut smax, mut tmin, mut tmax) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for &(s, t) in &st {
                smin = smin.min(s);
                smax = smax.max(s);
                tmin = tmin.min(t);
                tmax = tmax.max(t);
            }
            let bs = ((smin / 16.0).floor(), (smax / 16.0).ceil());
            let bt = ((tmin / 16.0).floor(), (tmax / 16.0).ceil());
            let lw = (bs.1 - bs.0) as usize + 1;
            let lh = (bt.1 - bt.0) as usize + 1;
            if !special && ((lw - 1) * 16 > 256 || (lh - 1) * 16 > 256) {
                bad_extents += 1;
            }
            let is_sky = textures.get(miptex).map(|t| t.is_sky()).unwrap_or(false);
            if !special && !is_sky {
                if lw >= 126 || lh >= 126 {
                    huge_lm += 1;
                } else {
                    alloc_sizes.push((lw, lh));
                }
            }

            let mut page = 0;
            let mut lm_uv: Box<dyn Fn(f64, f64) -> [f32; 2]> = Box::new(|_, _| [2.0 / LM_PAGE as f32, 2.0 / LM_PAGE as f32]);
            if !special && has_light && lightofs >= 0 && styles[0] != 255 && lw <= 512 && lh <= 512 {
                let (pg, ax, ay) = atlas.alloc(lw + 2, lh + 2);
                page = pg;
                let pix = &mut atlas.pages[pg];
                let n = lw * lh * 3;
                let mut acc = vec![0u32; lw * lh * 3];
                for (si, &sty) in styles.iter().enumerate() {
                    if sty == 255 {
                        break;
                    }
                    if let Ok(src) = b.slice(lump(8).0 + lightofs as usize + si * n, n) {
                        for (a, &s) in acc.iter_mut().zip(src) {
                            *a += s as u32;
                        }
                    }
                }
                for y in 0..lh + 2 {
                    for x in 0..lw + 2 {
                        let sx = x.saturating_sub(1).min(lw - 1);
                        let sy = y.saturating_sub(1).min(lh - 1);
                        let si = (sy * lw + sx) * 3;
                        let di = ((ay + y) * LM_PAGE + ax + x) * 4;
                        pix[di] = acc[si].min(255) as u8;
                        pix[di + 1] = acc[si + 1].min(255) as u8;
                        pix[di + 2] = acc[si + 2].min(255) as u8;
                        pix[di + 3] = 255;
                    }
                }
                let (s0, t0) = (bs.0, bt.0);
                lm_uv = Box::new(move |s, t| {
                    [
                        ((s / 16.0 - s0) as f32 + 1.5 + ax as f32) / LM_PAGE as f32,
                        ((t / 16.0 - t0) as f32 + 1.5 + ay as f32) / LM_PAGE as f32,
                    ]
                });
            } else if !has_light || special {
                // fullbright
            }
            let verts: Vec<Vertex> = poly
                .iter()
                .zip(&st)
                .map(|(v, &(s, t))| Vertex { pos: v.to_array(), uv: [(s / tw as f64) as f32, (t / th as f64) as f32], lm: lm_uv(s, t) })
                .collect();
            let mut tri = Vec::with_capacity((verts.len() - 2) * 3);
            for k in 1..verts.len() - 1 {
                tri.push(verts[0]);
                tri.push(verts[k]);
                tri.push(verts[k + 1]);
            }
            faces_out.push(FaceOut { model: face_model[fi], tex: miptex.min(textures.len().saturating_sub(1)), page, verts: tri });
        }

        faces_out.sort_by_key(|f| (f.model, f.tex, f.page));
        let mut vertices = Vec::new();
        let mut batches: Vec<Batch> = Vec::new();
        for f in faces_out {
            let start = vertices.len() as u32;
            let cnt = f.verts.len() as u32;
            vertices.extend(f.verts);
            match batches.last_mut() {
                Some(bt) if bt.model == f.model && bt.texture == f.tex && bt.lm_page == f.page => bt.count += cnt,
                _ => batches.push(Batch { model: f.model, texture: f.tex, lm_page: f.page, start, count: cnt }),
            }
        }
        if textures.is_empty() {
            textures.push(BspTexture { name: "<нет>".into(), width: 64, height: 64, rgba: None, source: String::new() });
        }

        let alloc_blocks = simulate_allocblock(&alloc_sizes);
        if bmin.x > bmax.x {
            bmin = Vec3::ZERO;
            bmax = Vec3::ZERO;
        }
        let mut bsp = Bsp {
            path: path.to_path_buf(),
            vertices,
            batches,
            textures,
            lm_pages: atlas.pages,
            models,
            entities,
            counts,
            wads_found,
            diags,
            bounds: (bmin, bmax),
            alloc_blocks,
        };
        bsp.check(bad_extents, huge_lm, &wad_list);
        Ok(bsp)
    }

    fn check(&mut self, bad_extents: usize, huge_lm: usize, wad_list: &[String]) {
        let c = self.counts.clone();
        let d = &mut self.diags;
        let limit = |d: &mut Vec<Diag>, name: &str, v: usize, max: usize, hint: &str| {
            let pct = v as f64 / max as f64 * 100.0;
            let soft = matches!(name, "leaves" | "texinfo" | "brush models" | "lightdata" | "entdata (байт)");
            if v > max && soft {
                d.push(Diag::warn(
                    format!("Превышен классический лимит {name}: {v} / {max}"),
                    format!("{hint} Актуальная Steam-версия CS 1.6 и ReHLDS обычно справляются, но на старых/нестим клиентах карта может падать."),
                ));
            } else if v > max {
                d.push(Diag::err(format!("Превышен лимит {name}: {v} / {max}"), hint.to_string()));
            } else if pct >= 90.0 {
                d.push(Diag::warn(format!("{name} почти на пределе: {v} / {max} ({pct:.0}%)"), hint.to_string()));
            }
        };
        limit(d, "planes", c.planes, 32767, "Слишком много плоскостей — упростите геометрию, выровняйте браши по сетке.");
        limit(d, "clipnodes", c.clipnodes, 32767, "Классическая ошибка «MAX_MAP_CLIPNODES». Превращайте детали в func_wall/func_illusionary, используйте CLIP-браши вместо сложной геометрии.");
        limit(d, "nodes", c.nodes, 32767, "Упростите геометрию мира.");
        limit(d, "leaves", c.leaves, 8192, "Движок GoldSrc (до HL25) падает при >8192 листьев. Объединяйте мелкие браши в func_wall, используйте HINT/SKIP.");
        limit(d, "marksurfaces", c.marksurfaces, 65535, "Слишком много поверхностей в листьях.");
        limit(d, "faces", c.faces, 65535, "Слишком много граней.");
        limit(d, "vertices", c.vertices, 65535, "Слишком много вершин.");
        limit(d, "texinfo", c.texinfo, 8192, "MAX_MAP_TEXINFO: слишком много разных выравниваний текстур. Выравнивайте текстуры одинаково, меньше поворотов/масштабов.");
        limit(d, "brush models", c.models, 512, "Слишком много брашевых сущностей (func_*, trigger_*). Объединяйте func_wall в одну сущность.");
        limit(d, "textures", c.textures, 512, "Слишком много уникальных текстур.");
        limit(d, "lightdata", c.lighting, 0x600000, "Слишком много данных освещения: уменьшите -chop/-texchop или увеличьте масштаб текстур на больших поверхностях.");
        limit(d, "entdata (байт)", c.entdata, 0x80000, "Слишком большой текст сущностей.");
        if c.texdata > 0x200000 {
            d.push(Diag::warn(
                format!("Встроенные текстуры занимают {:.1} МБ", c.texdata as f64 / 1048576.0),
                "Старые версии движка ограничивают MAX_MAP_MIPTEX 2 МБ. Слишком много текстур встроено через -wadinclude.",
            ));
        }
        match self.alloc_blocks {
            None => d.push(Diag::err(
                "AllocBlock: full — карта не загрузится",
                "Симуляция упаковщика лайтмапов движка (64 блока 128×128) не уместила все лайтмапы. Игра упадёт с «AllocBlock: full». \
                 Увеличьте масштаб текстур на больших плоскостях, уберите лишние грани, используйте меньше освещённой геометрии.",
            )),
            Some(n) if n >= 58 => d.push(Diag::warn(
                format!("Лайтмапы занимают {n} из 64 блоков"),
                "Почти «AllocBlock: full». Любая новая деталь может сломать загрузку карты.",
            )),
            Some(0) => {}
            Some(n) => d.push(Diag::info(format!("Лайтмапы: {n} из 64 блоков движка"), "Запас по «AllocBlock: full» есть.")),
        }
        if huge_lm > 0 {
            d.push(Diag::err(
                format!("{huge_lm} граней с лайтмапой больше 128×128"),
                "Такая грань не помещается в блок лайтмапы движка: «AllocBlock: full» или «Bad surface extents» при загрузке. Скорее всего, карта собрана без -subdivide или сгенерирована программно.",
            ));
        }
        if bad_extents > 0 {
            d.push(Diag::warn(
                format!("{bad_extents} граней с большими экстентами лайтмапы"),
                "Грани длиннее 256 юнитов в одной текстуре (при масштабе 1.0) могут вызвать «Bad surface extents» в старых движках. Компилятор обычно режет их сам (-subdivide).",
            ));
        }
        if c.lighting == 0 {
            d.push(Diag::warn("Нет освещения (lightdata = 0)", "Карта не прошла RAD — в игре будет полностью светлой (fullbright). Скомпилируйте с hlrad."));
        }
        if c.visibility == 0 {
            d.push(Diag::warn("Нет VIS-данных", "Карта не прошла VIS — движок рисует всю карту целиком, сильные лаги на больших картах. Скомпилируйте с hlvis."));
        }
        let (mn, mx) = self.bounds;
        let ext = mn.abs().max(mx.abs()).max_element();
        if ext > 4096.0 {
            d.push(Diag::err(
                format!("Геометрия выходит за ±4096 (макс. {ext:.0})"),
                "Стандартный GoldSrc ограничивает мир ±4096 юнитами: за пределами игроки застревают, предметы исчезают, ломается физика.",
            ));
        }
        // entities
        let ents = &self.entities;
        if ents.first().map(|e| e.classname() != "worldspawn").unwrap_or(true) {
            d.push(Diag::err("Первая сущность не worldspawn", "Карта повреждена или собрана неправильно."));
        }
        let count = |cls: &str| ents.iter().filter(|e| e.classname() == cls).count();
        let ct = count("info_player_start");
        let t = count("info_player_deathmatch");
        let name = self.path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let is_cs = ["de_", "cs_", "as_", "es_", "aim_", "awp_", "fy_", "ka_", "35hp", "he_", "zm_", "jail", "surf_", "bhop", "kz_", "deathrun", "dr_", "gg_"]
            .iter()
            .any(|p| name.starts_with(p));
        let in_cs_dir = self.path.to_string_lossy().to_ascii_lowercase().contains("cstrike") || self.path.to_string_lossy().to_ascii_lowercase().contains("czero");
        if is_cs || (in_cs_dir && ct + t > 0) {
            if ct == 0 {
                d.push(Diag::err("Нет спавнов CT (info_player_start)", "Контр-террористы не смогут зайти на карту."));
            }
            if t == 0 && !name.starts_with("kz_") && !name.starts_with("bhop") {
                d.push(Diag::err("Нет спавнов T (info_player_deathmatch)", "Террористы не смогут зайти на карту."));
            }
            if (ct > 0 && ct < 16) || (t > 0 && t < 16) {
                d.push(Diag::info(format!("Спавнов CT: {ct}, T: {t}"), "Для сервера на 32 игрока нужно по 16 спавнов на команду, иначе часть игроков не появится."));
            }
            if ct > 32 || t > 32 {
                d.push(Diag::info(format!("Много спавнов (CT {ct}, T {t})"), "Каждый спавн — сущность; лишние тратят лимит edicts."));
            }
        }
        if name.starts_with("de_") && count("func_bomb_target") + count("info_bomb_target") == 0 {
            d.push(Diag::warn("de_ карта без зоны закладки бомбы", "Нет func_bomb_target / info_bomb_target — бомбу негде будет поставить."));
        }
        if name.starts_with("cs_") && count("hostage_entity") == 0 {
            d.push(Diag::warn("cs_ карта без заложников", "Нет hostage_entity."));
        }
        let n_ents = ents.len();
        if n_ents > 900 {
            d.push(Diag::err(format!("{n_ents} сущностей"), "Стандартный лимит edicts в CS 1.6 ≈ 900 (с игроками и оружием). Сервер упадёт с «ED_Alloc: no free edicts»."));
        } else if n_ents > 600 {
            d.push(Diag::warn(format!("{n_ents} сущностей"), "Близко к лимиту edicts (≈900 вместе с игроками, оружием, гранатами). Под нагрузкой возможен «ED_Alloc: no free edicts»."));
        }
        let lights = count("light") + count("light_spot");
        if lights > 0 && c.lighting > 0 {
            // fine
        }
        for (i, e) in ents.iter().enumerate() {
            if let Some(m) = e.brush_model() {
                if m >= self.models.len() {
                    d.push(Diag::err(format!("Сущность #{i} ({}) ссылается на несуществующую модель *{m}", e.classname()), "Карта повреждена — краш при загрузке."));
                }
            }
            if let Some(o) = e.origin() {
                if o.abs().max_element() > 4096.0 {
                    d.push(Diag::warn(format!("{} #{i} за пределами ±4096", e.classname()), format!("origin = {o:?}")));
                }
            }
        }
        if wad_list.is_empty() && self.textures.iter().any(|t| t.source == "НЕ НАЙДЕНА") {
            d.push(Diag::err("В worldspawn нет ключа «wad»", "Карта ссылается на внешние текстуры, но не указывает WAD-файлы."));
        }
        let skyname = ents.first().and_then(|e| e.get("skyname")).unwrap_or("");
        if !skyname.is_empty() {
            let gfx = self.path.parent().and_then(|p| p.parent()).map(|m| m.join("gfx/env"));
            if let Some(g) = gfx {
                if g.is_dir() && find_ci(&g, &format!("{skyname}up.tga")).is_none() && find_ci(&g, &format!("{skyname}up.bmp")).is_none() {
                    d.push(Diag::warn(format!("Скайбокс «{skyname}» не найден в gfx/env"), "Игрок увидит небо по умолчанию или ошибку загрузки. Нужно 6 файлов: up, dn, lf, rt, ft, bk (.tga)."));
                }
            }
        }
        for t in &self.textures {
            if t.name.len() > 15 && !t.name.starts_with('<') {
                d.push(Diag::warn(format!("Имя текстуры длиннее 15 символов: {}", t.name), "Будет обрезано."));
            }
            if (t.width > 512 || t.height > 512) && t.rgba.is_some() {
                d.push(Diag::info(format!("Большая текстура {} ({}x{})", t.name, t.width, t.height), "Старые движки уменьшают текстуры больше 512 (или 256 при gl_max_size)."));
            }
            if t.width % 16 != 0 || t.height % 16 != 0 {
                d.push(Diag::warn(format!("Размер текстуры {} не кратен 16 ({}x{})", t.name, t.width, t.height), "Компиляторы требуют кратность 16; возможны артефакты."));
            }
        }
        crate::diag::sort(d);
    }
}

pub fn entity_color(cls: &str) -> [f32; 3] {
    match cls {
        "info_player_start" => [0.3, 0.5, 1.0],
        "info_player_deathmatch" => [1.0, 0.3, 0.3],
        "hostage_entity" | "monster_scientist" => [1.0, 1.0, 0.3],
        "info_vip_start" => [0.3, 1.0, 1.0],
        "armoury_entity" => [0.9, 0.6, 0.2],
        c if c.starts_with("light") => [1.0, 0.95, 0.6],
        c if c.starts_with("info_") => [0.4, 1.0, 0.4],
        _ => [0.8, 0.8, 0.8],
    }
}

/// Classnames whose brush models are invisible in game by default.
pub fn is_invisible_brush(cls: &str) -> bool {
    cls.starts_with("trigger_")
        || matches!(
            cls,
            "func_buyzone" | "func_bomb_target" | "func_hostage_rescue" | "func_vip_safetyzone" | "func_escapezone" | "func_ladder" | "env_bubbles" | "func_clip" | "func_mortar_field" | "func_weaponcheck"
        )
}

pub type TexMap = HashMap<String, usize>;
