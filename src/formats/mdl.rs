//! GoldSrc studio model (.mdl, version 10) loader and animation evaluator.

use crate::diag::Diag;
use crate::util::{find_ci, indexed_to_rgba, Bytes, Res};
use glam::{Mat4, Quat, Vec3};
use std::path::{Path, PathBuf};

pub const MAX_STUDIO_BONES: usize = 128;

// bone controller / motion type flags
pub const STUDIO_X: i32 = 0x1;
pub const STUDIO_Y: i32 = 0x2;
pub const STUDIO_Z: i32 = 0x4;
pub const STUDIO_XR: i32 = 0x8;
pub const STUDIO_YR: i32 = 0x10;
pub const STUDIO_ZR: i32 = 0x20;
pub const STUDIO_LX: i32 = 0x40;
pub const STUDIO_LY: i32 = 0x80;
pub const STUDIO_LZ: i32 = 0x100;
pub const STUDIO_TYPES: i32 = 0x7FFF;
pub const STUDIO_RLOOP: i32 = 0x8000;

// texture flags
pub const NF_FLATSHADE: i32 = 0x1;
pub const NF_CHROME: i32 = 0x2;
pub const NF_FULLBRIGHT: i32 = 0x4;
pub const NF_ADDITIVE: i32 = 0x20;
pub const NF_MASKED: i32 = 0x40;

pub const STUDIO_LOOPING: i32 = 0x1;

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: i32,
    pub flags: i32,
    pub controller: [i32; 6],
    pub value: [f32; 6],
    pub scale: [f32; 6],
}

#[derive(Clone, Debug)]
pub struct BoneController {
    pub bone: i32,
    pub kind: i32,
    pub start: f32,
    pub end: f32,
    pub rest: i32,
    pub index: i32,
}

impl BoneController {
    pub fn is_rotation(&self) -> bool {
        self.kind & (STUDIO_XR | STUDIO_YR | STUDIO_ZR) != 0
    }
    pub fn type_name(&self) -> String {
        let t = self.kind & STUDIO_TYPES;
        let mut s = match t {
            STUDIO_X => "X",
            STUDIO_Y => "Y",
            STUDIO_Z => "Z",
            STUDIO_XR => "XR",
            STUDIO_YR => "YR",
            STUDIO_ZR => "ZR",
            _ => "?",
        }
        .to_string();
        if self.kind & STUDIO_RLOOP != 0 {
            s.push_str(" loop");
        }
        s
    }
}

#[derive(Clone, Debug)]
pub struct Hitbox {
    pub bone: i32,
    pub group: i32,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub frame: i32,
    pub event: i32,
    pub kind: i32,
    pub options: String,
}

#[derive(Clone, Debug)]
pub struct Sequence {
    pub label: String,
    pub fps: f32,
    pub flags: i32,
    pub activity: i32,
    pub actweight: i32,
    pub events: Vec<Event>,
    pub numframes: i32,
    pub motiontype: i32,
    pub motionbone: i32,
    pub linearmovement: Vec3,
    pub bbmin: Vec3,
    pub bbmax: Vec3,
    pub numblends: i32,
    pub animindex: i32,
    pub blendtype: [i32; 2],
    pub blendstart: [f32; 2],
    pub blendend: [f32; 2],
    pub seqgroup: i32,
    pub nextseq: i32,
}

impl Sequence {
    pub fn looping(&self) -> bool {
        self.flags & STUDIO_LOOPING != 0
    }
}

#[derive(Clone, Debug)]
pub struct SeqGroup {
    pub label: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Texture {
    pub name: String,
    pub flags: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub bone: i32,
    pub org: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct TriVert {
    pub vert: u16,
    pub norm: u16,
    pub s: i16,
    pub t: i16,
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub skinref: i32,
    pub numtris: i32,
    /// Triangle list (strips and fans are expanded).
    pub tris: Vec<[TriVert; 3]>,
}

#[derive(Clone, Debug)]
pub struct SubModel {
    pub name: String,
    pub verts: Vec<Vec3>,
    pub vert_bone: Vec<u8>,
    pub norms: Vec<Vec3>,
    pub norm_bone: Vec<u8>,
    pub meshes: Vec<Mesh>,
}

#[derive(Clone, Debug)]
pub struct BodyPart {
    pub name: String,
    pub base: i32,
    pub models: Vec<SubModel>,
}

pub struct Model {
    pub path: PathBuf,
    pub name: String,
    pub file_len: usize,
    pub declared_len: i32,
    pub eyepos: Vec3,
    pub min: Vec3,
    pub max: Vec3,
    pub bbmin: Vec3,
    pub bbmax: Vec3,
    pub flags: i32,
    pub bones: Vec<Bone>,
    pub controllers: Vec<BoneController>,
    pub hitboxes: Vec<Hitbox>,
    pub sequences: Vec<Sequence>,
    pub seqgroups: Vec<SeqGroup>,
    pub textures: Vec<Texture>,
    pub texture_file: Option<PathBuf>,
    pub skins: Vec<Vec<i16>>,
    pub bodyparts: Vec<BodyPart>,
    pub attachments: Vec<Attachment>,
    /// Animation data per sequence group (index 0 = the model file itself).
    pub anim_data: Vec<Option<Vec<u8>>>,
    /// Problems found while loading (missing files, corrupt data, ...).
    pub load_diags: Vec<Diag>,
}

pub struct Pose {
    pub pos: Vec<Vec3>,
    pub rot: Vec<Quat>,
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::from_array(a)
}

/// Port of HLSDK AngleQuaternion (angles in radians, [roll(x), pitch(y), yaw(z)]).
pub fn angle_quat(a: [f32; 3]) -> Quat {
    let (sy, cy) = (a[2] * 0.5).sin_cos();
    let (sp, cp) = (a[1] * 0.5).sin_cos();
    let (sr, cr) = (a[0] * 0.5).sin_cos();
    Quat::from_xyzw(
        sr * cp * cy - cr * sp * sy,
        cr * sp * cy + sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
        cr * cp * cy + sr * sp * sy,
    )
}

/// HLSDK QuaternionSlerp (shortest arc).
pub fn quat_slerp(p: Quat, mut q: Quat, t: f32) -> Quat {
    if p.dot(q) < 0.0 {
        q = -q;
    }
    p.slerp(q, t).normalize()
}

impl Model {
    pub fn load(path: &Path) -> Res<Model> {
        let data = std::fs::read(path).map_err(|e| format!("не удалось прочитать {}: {e}", path.display()))?;
        let b = Bytes::new(&data);
        let id = b.slice(0, 4).map_err(|_| "файл слишком маленький".to_string())?;
        match id {
            b"IDST" => {}
            b"IDSQ" => {
                return Err("это файл последовательностей (xxx01.mdl) — откройте основной .mdl, он подгрузит его сам".into())
            }
            b"IDPO" => return Err("это модель Quake 1 (IDPO), а не GoldSrc".into()),
            b"IDP2" => return Err("это модель Quake 2 (md2), а не GoldSrc".into()),
            _ => {
                return Err(format!(
                    "неизвестная сигнатура {:?} — файл повреждён или зашифрован/защищён от просмотра",
                    String::from_utf8_lossy(id)
                ))
            }
        }
        let version = b.i32(4)?;
        if version != 10 {
            return Err(format!(
                "версия studio-модели {version}, ожидается 10 (GoldSrc). {}",
                if version == 44 || version == 48 || version == 49 { "Похоже на модель Source." } else { "" }
            ));
        }
        if b.i32(140)? == 0 && b.i32(164)? == 0 && b.i32(204)? == 0 && b.i32(180)? > 0 {
            return Err("это файл текстур (xxxT.mdl) — откройте основной .mdl, он подгрузит текстуры сам".into());
        }
        let mut diags = Vec::new();
        let name = b.cstr(8, 64)?;
        let declared_len = b.i32(72)?;

        let mut m = Model {
            path: path.to_path_buf(),
            name,
            file_len: data.len(),
            declared_len,
            eyepos: v3(b.vec3(76)?),
            min: v3(b.vec3(88)?),
            max: v3(b.vec3(100)?),
            bbmin: v3(b.vec3(112)?),
            bbmax: v3(b.vec3(124)?),
            flags: b.i32(136)?,
            bones: vec![],
            controllers: vec![],
            hitboxes: vec![],
            sequences: vec![],
            seqgroups: vec![],
            textures: vec![],
            texture_file: None,
            skins: vec![],
            bodyparts: vec![],
            attachments: vec![],
            anim_data: vec![],
            load_diags: vec![],
        };

        // bones
        let (n, o) = b.check_array("кости", b.i32(140)?, b.i32(144)?, 112)?;
        for i in 0..n {
            let p = o + i * 112;
            let mut controller = [0i32; 6];
            let mut value = [0f32; 6];
            let mut scale = [0f32; 6];
            for j in 0..6 {
                controller[j] = b.i32(p + 40 + j * 4)?;
                value[j] = b.f32(p + 64 + j * 4)?;
                scale[j] = b.f32(p + 88 + j * 4)?;
            }
            m.bones.push(Bone { name: b.cstr(p, 32)?, parent: b.i32(p + 32)?, flags: b.i32(p + 36)?, controller, value, scale });
        }

        // bone controllers
        let (n, o) = b.check_array("контроллеры костей", b.i32(148)?, b.i32(152)?, 24)?;
        for i in 0..n {
            let p = o + i * 24;
            m.controllers.push(BoneController {
                bone: b.i32(p)?,
                kind: b.i32(p + 4)?,
                start: b.f32(p + 8)?,
                end: b.f32(p + 12)?,
                rest: b.i32(p + 16)?,
                index: b.i32(p + 20)?,
            });
        }

        // hitboxes
        let (n, o) = b.check_array("хитбоксы", b.i32(156)?, b.i32(160)?, 32)?;
        for i in 0..n {
            let p = o + i * 32;
            m.hitboxes.push(Hitbox { bone: b.i32(p)?, group: b.i32(p + 4)?, min: v3(b.vec3(p + 8)?), max: v3(b.vec3(p + 20)?) });
        }

        // sequences
        let (n, o) = b.check_array("последовательности", b.i32(164)?, b.i32(168)?, 176)?;
        for i in 0..n {
            let p = o + i * 176;
            let mut events = vec![];
            match b.check_array("события", b.i32(p + 48)?, b.i32(p + 52)?, 76) {
                Ok((ne, oe)) => {
                    for e in 0..ne {
                        let q = oe + e * 76;
                        events.push(Event { frame: b.i32(q)?, event: b.i32(q + 4)?, kind: b.i32(q + 8)?, options: b.cstr(q + 12, 64)? });
                    }
                }
                Err(e) => diags.push(Diag::err(format!("Повреждены события последовательности #{i}"), e)),
            }
            m.sequences.push(Sequence {
                label: b.cstr(p, 32)?,
                fps: b.f32(p + 32)?,
                flags: b.i32(p + 36)?,
                activity: b.i32(p + 40)?,
                actweight: b.i32(p + 44)?,
                events,
                numframes: b.i32(p + 56)?,
                motiontype: b.i32(p + 68)?,
                motionbone: b.i32(p + 72)?,
                linearmovement: v3(b.vec3(p + 76)?),
                bbmin: v3(b.vec3(p + 96)?),
                bbmax: v3(b.vec3(p + 108)?),
                numblends: b.i32(p + 120)?,
                animindex: b.i32(p + 124)?,
                blendtype: [b.i32(p + 128)?, b.i32(p + 132)?],
                blendstart: [b.f32(p + 136)?, b.f32(p + 140)?],
                blendend: [b.f32(p + 144)?, b.f32(p + 148)?],
                seqgroup: b.i32(p + 156)?,
                nextseq: b.i32(p + 172)?,
            });
        }

        // sequence groups
        let (n, o) = b.check_array("группы последовательностей", b.i32(172)?, b.i32(176)?, 104)?;
        for i in 0..n {
            let p = o + i * 104;
            m.seqgroups.push(SeqGroup { label: b.cstr(p, 32)?, name: b.cstr(p + 32, 64)? });
        }
        m.anim_data.push(Some(data.clone()));
        let dir = path.parent().unwrap_or(Path::new("."));
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        for i in 1..m.seqgroups.len() {
            let fname = format!("{stem}{i:02}.mdl");
            match find_ci(dir, &fname).and_then(|p| std::fs::read(p).ok()) {
                Some(d) if d.len() >= 4 && &d[0..4] == b"IDSQ" => m.anim_data.push(Some(d)),
                Some(_) => {
                    diags.push(Diag::err(
                        format!("Файл анимаций {fname} повреждён"),
                        "Сигнатура не IDSQ. Анимации из этой группы отображаться не будут.",
                    ));
                    m.anim_data.push(None);
                }
                None => {
                    diags.push(Diag::err(
                        format!("Не найден файл анимаций {fname}"),
                        format!(
                            "Модель разбита на группы последовательностей ($sequencegroup), группа «{}» лежит в отдельном файле. \
                             Без него игра упадёт с ошибкой «Couldn't open {fname}» при проигрывании этих анимаций. \
                             Положите файл рядом с моделью (и добавьте в precache/ресурсы сервера).",
                            m.seqgroups[i].label
                        ),
                    ));
                    m.anim_data.push(None);
                }
            }
        }

        // textures (possibly external T.mdl)
        let numtex = b.i32(180)?;
        if numtex == 0 {
            let fname = format!("{stem}T.mdl");
            match find_ci(dir, &fname) {
                Some(tp) => match std::fs::read(&tp) {
                    Ok(td) => {
                        let tb = Bytes::new(&td);
                        if tb.slice(0, 4).ok() != Some(b"IDST".as_slice()) {
                            diags.push(Diag::err(format!("{fname} повреждён"), "Неверная сигнатура файла текстур."));
                        } else if let Err(e) = m.read_textures(&tb) {
                            diags.push(Diag::err(format!("Ошибка чтения текстур из {fname}"), e));
                        }
                        m.texture_file = Some(tp);
                    }
                    Err(e) => diags.push(Diag::err(format!("Не удалось прочитать {fname}"), e.to_string())),
                },
                None => diags.push(Diag::err(
                    format!("Не найден файл текстур {fname}"),
                    "В модели 0 текстур — значит они вынесены в отдельный файл (studiomdl $externaltextures). \
                     Без него игра упадёт с ошибкой при загрузке модели. Положите файл рядом.",
                )),
            }
        } else if let Err(e) = m.read_textures(&b) {
            diags.push(Diag::err("Ошибка чтения текстур", e));
        }

        // bodyparts
        let (n, o) = b.check_array("группы тел", b.i32(204)?, b.i32(208)?, 76)?;
        for i in 0..n {
            let p = o + i * 76;
            let mut bp = BodyPart { name: b.cstr(p, 64)?, base: b.i32(p + 68)?, models: vec![] };
            let (nm, om) = b.check_array("подмодели", b.i32(p + 64)?, b.i32(p + 72)?, 112)?;
            for k in 0..nm {
                match read_submodel(&b, om + k * 112) {
                    Ok(sm) => bp.models.push(sm),
                    Err(e) => {
                        diags.push(Diag::err(format!("Повреждена подмодель #{k} в «{}»", bp.name), e));
                        bp.models.push(SubModel { name: "<повреждена>".into(), verts: vec![], vert_bone: vec![], norms: vec![], norm_bone: vec![], meshes: vec![] });
                    }
                }
            }
            m.bodyparts.push(bp);
        }

        // attachments
        let (n, o) = b.check_array("аттачменты", b.i32(212)?, b.i32(216)?, 88)?;
        for i in 0..n {
            let p = o + i * 88;
            m.attachments.push(Attachment { name: b.cstr(p, 32)?, bone: b.i32(p + 36)?, org: v3(b.vec3(p + 40)?) });
        }

        m.load_diags = diags;
        Ok(m)
    }

    fn read_textures(&mut self, b: &Bytes) -> Res<()> {
        let (n, o) = b.check_array("текстуры", b.i32(180)?, b.i32(184)?, 80)?;
        for i in 0..n {
            let p = o + i * 80;
            let name = b.cstr(p, 64)?;
            let flags = b.i32(p + 64)?;
            let w = b.i32(p + 68)?;
            let h = b.i32(p + 72)?;
            let idx = b.i32(p + 76)?;
            if w <= 0 || h <= 0 || w > 8192 || h > 8192 || idx < 0 {
                return Err(format!("текстура «{name}» имеет неверный размер {w}x{h}"));
            }
            let npix = (w * h) as usize;
            let pixels = b.slice(idx as usize, npix)?;
            let pal = b.slice(idx as usize + npix, 768)?;
            let rgba = indexed_to_rgba(pixels, pal, flags & NF_MASKED != 0);
            self.textures.push(Texture { name, flags, width: w as u32, height: h as u32, rgba });
        }
        let nref = b.i32(192)?;
        let nfam = b.i32(196)?;
        let sidx = b.i32(200)?;
        if nref < 0 || nfam < 0 || sidx < 0 {
            return Err("неверная таблица скинов".into());
        }
        for f in 0..nfam as usize {
            let mut fam = Vec::new();
            for r in 0..nref as usize {
                fam.push(b.i16(sidx as usize + (f * nref as usize + r) * 2)?);
            }
            self.skins.push(fam);
        }
        Ok(())
    }

    pub fn num_frames(&self, seq: usize) -> usize {
        self.sequences.get(seq).map(|s| s.numframes.max(1) as usize).unwrap_or(1)
    }

    /// Body value -> submodel index for each bodypart.
    pub fn submodel_index(&self, body: i32, part: usize) -> usize {
        let bp = &self.bodyparts[part];
        if bp.models.is_empty() {
            return 0;
        }
        let base = bp.base.max(1);
        ((body / base) % bp.models.len() as i32).max(0) as usize
    }

    /// Computes bone adjustments from controller values given in controller units
    /// (degrees for rotations, units for translations). Index = controller index (0..3, 4 = mouth).
    pub fn controller_adj(&self, values: &[f32]) -> Vec<f32> {
        self.controllers
            .iter()
            .enumerate()
            .map(|(j, c)| {
                let v = values.get(j).copied().unwrap_or(0.0);
                if c.is_rotation() {
                    v.to_radians()
                } else {
                    v
                }
            })
            .collect()
    }

    /// Default value for a controller (its rest position mapped into [start, end]).
    pub fn controller_default(&self, j: usize) -> f32 {
        let c = &self.controllers[j];
        if c.start <= 0.0 && c.end >= 0.0 {
            0.0
        } else {
            c.start
        }
    }

    /// Evaluates the local bone pose of `seq` at fractional `frame`.
    pub fn calc_pose(&self, seq: usize, frame: f32, blend: [f32; 2], adj: &[f32], remove_motion: bool) -> Pose {
        let nb = self.bones.len();
        let mut pose = Pose { pos: self.bones.iter().map(|b| Vec3::new(b.value[0], b.value[1], b.value[2])).collect(), rot: self.bones.iter().map(|b| angle_quat([b.value[3], b.value[4], b.value[5]])).collect() };
        let Some(sd) = self.sequences.get(seq) else { return pose };
        let nf = sd.numframes.max(1) as usize;
        let mut f = frame.max(0.0);
        if f >= nf as f32 {
            f = if sd.looping() { f % nf as f32 } else { (nf - 1) as f32 };
        }
        let mut k = f.floor() as usize;
        let mut s = f - k as f32;
        if k >= nf - 1 {
            k = nf - 1;
            if !sd.looping() {
                s = 0.0;
            }
        }
        let Some(Some(data)) = self.anim_data.get(sd.seqgroup.max(0) as usize) else { return pose };
        let data = Bytes::new(data);
        let base = sd.animindex.max(0) as usize;

        let eval = |blend_idx: usize, pos: &mut Vec<Vec3>, rot: &mut Vec<Quat>| {
            for bi in 0..nb {
                let panim = base + (blend_idx * nb + bi) * 12;
                let (p, q) = self.calc_bone(&data, panim, bi, k, nf, s, adj);
                pos[bi] = p;
                rot[bi] = q;
            }
        };
        let nbl = sd.numblends.max(1) as usize;
        if nbl > 1 {
            // Blend between neighbouring blend sets (CS player models use 9 sets spread over pitch).
            let x = blend[0].clamp(0.0, 1.0) * (nbl - 1) as f32;
            let i0 = (x.floor() as usize).min(nbl - 1);
            let i1 = (i0 + 1).min(nbl - 1);
            let t = x - i0 as f32;
            eval(i0, &mut pose.pos, &mut pose.rot);
            if i1 != i0 && t > 0.0 {
                let mut pos2 = pose.pos.clone();
                let mut rot2 = pose.rot.clone();
                eval(i1, &mut pos2, &mut rot2);
                for i in 0..nb {
                    pose.rot[i] = quat_slerp(pose.rot[i], rot2[i], t);
                    pose.pos[i] = pose.pos[i].lerp(pos2[i], t);
                }
            }
        } else {
            eval(0, &mut pose.pos, &mut pose.rot);
        }
        if remove_motion {
            if let Some(p) = pose.pos.get_mut(sd.motionbone.max(0) as usize) {
                if sd.motiontype & STUDIO_X != 0 {
                    p.x = 0.0;
                }
                if sd.motiontype & STUDIO_Y != 0 {
                    p.y = 0.0;
                }
                if sd.motiontype & STUDIO_Z != 0 {
                    p.z = 0.0;
                }
            }
        }
        pose
    }

    #[allow(clippy::too_many_arguments)]
    fn calc_bone(&self, data: &Bytes, panim: usize, bi: usize, k: usize, nf: usize, s: f32, adj: &[f32]) -> (Vec3, Quat) {
        let bone = &self.bones[bi];
        let mut a1 = [0f32; 3];
        let mut a2 = [0f32; 3];
        let mut pos = [0f32; 3];
        for j in 0..3 {
            // rotation
            let off = data.u16(panim + (j + 3) * 2).unwrap_or(0);
            let (v1, v2) = if off == 0 { (0.0, 0.0) } else { decode_anim(data, panim + off as usize, k, nf).unwrap_or((0.0, 0.0)) };
            a1[j] = bone.value[j + 3] + v1 * bone.scale[j + 3];
            a2[j] = bone.value[j + 3] + v2 * bone.scale[j + 3];
            let c = bone.controller[j + 3];
            if c >= 0 {
                if let Some(&a) = adj.get(c as usize) {
                    a1[j] += a;
                    a2[j] += a;
                }
            }
            // position
            let off = data.u16(panim + j * 2).unwrap_or(0);
            pos[j] = bone.value[j];
            if off != 0 {
                if let Some((v1, v2)) = decode_anim(data, panim + off as usize, k, nf) {
                    pos[j] += (v1 * (1.0 - s) + v2 * s) * bone.scale[j];
                }
            }
            let c = bone.controller[j];
            if c >= 0 {
                if let Some(&a) = adj.get(c as usize) {
                    pos[j] += a;
                }
            }
        }
        let q = if a1 == a2 { angle_quat(a1) } else { quat_slerp(angle_quat(a1), angle_quat(a2), s) };
        (Vec3::from_array(pos), q)
    }

    /// Concatenates local pose into world-space bone matrices.
    pub fn bone_matrices(&self, pose: &Pose) -> Vec<Mat4> {
        let n = self.bones.len();
        let mut out = vec![Mat4::IDENTITY; n];
        let mut done = vec![false; n];
        for i in 0..n {
            self.resolve_bone(i, pose, &mut out, &mut done, 0);
        }
        out
    }

    fn resolve_bone(&self, i: usize, pose: &Pose, out: &mut [Mat4], done: &mut [bool], depth: usize) {
        if done[i] {
            return;
        }
        let local = Mat4::from_rotation_translation(pose.rot[i], pose.pos[i]);
        let p = self.bones[i].parent;
        if p >= 0 && (p as usize) < self.bones.len() && p as usize != i && depth < 256 {
            self.resolve_bone(p as usize, pose, out, done, depth + 1);
            out[i] = out[p as usize] * local;
        } else {
            out[i] = local;
        }
        done[i] = true;
    }
}

/// Decodes the RLE-compressed animation stream at `off` and returns raw values for frame `k` and `k+1`.
pub fn decode_anim(d: &Bytes, off: usize, k: usize, nf: usize) -> Option<(f32, f32)> {
    let mut p = off; // byte position of current run header
    let mut k = k as i64;
    let mut guard = 0;
    loop {
        let valid = d.u8(p).ok()? as i64;
        let total = d.u8(p + 1).ok()? as i64;
        if total == 0 {
            return None; // corrupt: would loop forever
        }
        if total > k {
            break;
        }
        k -= total;
        p += (valid as usize + 1) * 2;
        guard += 1;
        if guard > nf + 4 {
            return None;
        }
    }
    let valid = d.u8(p).ok()? as i64;
    let total = d.u8(p + 1).ok()? as i64;
    let val = |idx: i64| -> Option<f32> { Some(d.i16(p + idx as usize * 2).ok()? as f32) };
    if valid > k {
        let v1 = val(k + 1)?;
        let v2 = if valid > k + 1 {
            val(k + 2)?
        } else if total > k + 1 {
            v1
        } else {
            val(valid + 2).unwrap_or(v1)
        };
        Some((v1, v2))
    } else {
        let v1 = val(valid)?;
        let v2 = if total > k + 1 { v1 } else { val(valid + 2).unwrap_or(v1) };
        Some((v1, v2))
    }
}

fn read_submodel(b: &Bytes, p: usize) -> Res<SubModel> {
    let name = b.cstr(p, 64)?;
    let nummesh = b.i32(p + 72)?;
    let meshindex = b.i32(p + 76)?;
    let numverts = b.i32(p + 80)?;
    let vertinfo = b.i32(p + 84)?;
    let vertindex = b.i32(p + 88)?;
    let numnorms = b.i32(p + 92)?;
    let norminfo = b.i32(p + 96)?;
    let normindex = b.i32(p + 100)?;

    let (nv, vo) = b.check_array("вершины", numverts, vertindex, 12)?;
    let (_, vio) = b.check_array("привязка вершин", numverts, vertinfo, 1)?;
    let (nn, no) = b.check_array("нормали", numnorms, normindex, 12)?;
    let (_, nio) = b.check_array("привязка нормалей", numnorms, norminfo, 1)?;
    let verts = (0..nv).map(|i| b.vec3(vo + i * 12).map(v3)).collect::<Res<Vec<_>>>()?;
    let norms = (0..nn).map(|i| b.vec3(no + i * 12).map(v3)).collect::<Res<Vec<_>>>()?;
    let vert_bone = b.slice(vio, nv)?.to_vec();
    let norm_bone = b.slice(nio, nn)?.to_vec();

    let (nm, mo) = b.check_array("меши", nummesh, meshindex, 20)?;
    let mut meshes = Vec::new();
    for i in 0..nm {
        let q = mo + i * 20;
        let numtris = b.i32(q)?;
        let triindex = b.i32(q + 4)?;
        let skinref = b.i32(q + 8)?;
        let mut tris = Vec::new();
        let mut c = triindex.max(0) as usize;
        let mut guard = 0;
        loop {
            let cnt = b.i16(c)?;
            c += 2;
            if cnt == 0 {
                break;
            }
            guard += 1;
            if guard > 1_000_000 {
                return Err("бесконечный список треугольников".into());
            }
            let fan = cnt < 0;
            let n = cnt.unsigned_abs() as usize;
            let mut vs = Vec::with_capacity(n);
            for _ in 0..n {
                vs.push(TriVert { vert: b.u16(c)?, norm: b.u16(c + 2)?, s: b.i16(c + 4)?, t: b.i16(c + 6)? });
                c += 8;
            }
            for j in 2..n {
                if fan {
                    tris.push([vs[0], vs[j - 1], vs[j]]);
                } else if j % 2 == 0 {
                    tris.push([vs[j - 2], vs[j - 1], vs[j]]);
                } else {
                    tris.push([vs[j - 1], vs[j - 2], vs[j]]);
                }
            }
        }
        meshes.push(Mesh { skinref, numtris, tris });
    }
    Ok(SubModel { name, verts, vert_bone, norms, norm_bone, meshes })
}
