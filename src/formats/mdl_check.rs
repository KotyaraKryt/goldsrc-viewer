//! Heuristic problem detection for studio models.

use super::mdl::*;
use crate::diag::Diag;
use crate::util::is_pow2;
use std::collections::HashMap;

pub fn hitgroup_name(g: i32) -> &'static str {
    match g {
        0 => "generic",
        1 => "голова",
        2 => "грудь",
        3 => "живот",
        4 => "левая рука",
        5 => "правая рука",
        6 => "левая нога",
        7 => "правая нога",
        8 => "щит",
        _ => "?",
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    Player,
    ViewModel,
    WorldModel,
    Other,
}

pub fn model_kind(m: &Model) -> Kind {
    let path = m.path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let file = m.path.file_name().map(|f| f.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let cs_like = path.contains("cstrike") || path.contains("czero") || m.sequences.iter().any(|s| s.label.starts_with("ref_aim_"));
    if path.contains("/models/player/") && cs_like {
        Kind::Player
    } else if file.starts_with("v_") {
        Kind::ViewModel
    } else if file.starts_with("p_") || file.starts_with("w_") {
        Kind::WorldModel
    } else {
        Kind::Other
    }
}

pub fn check(m: &Model) -> Vec<Diag> {
    let mut d = m.load_diags.clone();
    let nb = m.bones.len();

    if m.declared_len as usize != m.file_len {
        d.push(Diag::warn(
            "Размер файла не совпадает с заголовком",
            format!("В заголовке {} байт, файл {} байт. Файл обрезан или дописан посторонним инструментом.", m.declared_len, m.file_len),
        ));
    }

    // ---------- bones ----------
    if nb == 0 {
        d.push(Diag::err("Нет костей", "Модель без скелета — движок не сможет её отрисовать."));
    }
    if nb > MAX_STUDIO_BONES {
        d.push(Diag::err(format!("{nb} костей — больше лимита 128"), "MAXSTUDIOBONES = 128. Игра упадёт или модель будет искажена. Удалите лишние кости (пальцы, вспомогательные)."));
    } else if nb > 100 {
        d.push(Diag::info(format!("{nb} костей"), "Близко к лимиту движка 128."));
    }
    let mut names: HashMap<&str, usize> = HashMap::new();
    let mut dup: Vec<(usize, usize)> = vec![];
    for (i, b) in m.bones.iter().enumerate() {
        if let Some(&prev) = names.get(b.name.as_str()) {
            if !b.name.trim().is_empty() {
                dup.push((prev, i));
            }
        }
        names.insert(&b.name, i);
        if b.parent >= nb as i32 || b.parent < -1 {
            d.push(Diag::err(format!("Кость «{}» ссылается на несуществующего родителя {}", b.name, b.parent), "Файл повреждён — скелет развалится.").with_bone(i));
        } else if b.parent >= i as i32 {
            d.push(Diag::err(
                format!("Кость «{}» (#{i}) идёт раньше родителя #{}", b.name, b.parent),
                "Движок считает кости строго по порядку: родитель должен быть раньше потомка. Кость будет «отставать» на кадр или улетит в начало координат.",
            ).with_bone(i));
        }
        if b.value.iter().chain(b.scale.iter()).any(|v| !v.is_finite()) {
            d.push(Diag::err(format!("NaN/бесконечность в кости «{}»", b.name), "Модель исчезнет или растянется в бесконечность.").with_bone(i));
        }
    }
    if let Some(&(_, first)) = dup.first() {
        let list: Vec<String> = dup.iter().take(10).map(|(a, b)| format!("«{}» (#{a} и #{b})", m.bones[*b].name)).collect();
        d.push(Diag::warn(format!("{} повторяющихся имён костей", dup.len()), format!("{}. Студиомдл и код, ищущий кость по имени (аттачменты, контроллеры, плагины), возьмут первую.", list.join(", "))).with_bone(first));
    }
    let unnamed: Vec<String> = (0..nb).filter(|&i| m.bones[i].name.trim().is_empty()).map(|i| i.to_string()).collect();
    if !unnamed.is_empty() {
        d.push(Diag::warn(format!("{} костей без имени", unnamed.len()), format!("Кости #{}. Признак декомпиляции/кривого экспорта; аттачменты и код, ищущие кости по имени, не найдут их.", unnamed.join(", #"))));
    }
    let roots: Vec<usize> = (0..nb).filter(|&i| m.bones[i].parent < 0).collect();
    if roots.len() > 2 {
        d.push(Diag::info(
            format!("{} корневых костей", roots.len()),
            format!("Корни: {}. Обычно корень один; несколько корней часто означают, что в SMD остались лишние объекты (камеры, хелперы).", roots.iter().map(|&r| m.bones[r].name.clone()).collect::<Vec<_>>().join(", ")),
        ));
    }

    // vertices -> bones
    let mut used = vec![0usize; nb];
    let mut total_verts = 0;
    let mut total_tris = 0;
    for bp in &m.bodyparts {
        for sm in &bp.models {
            total_verts += sm.verts.len();
            for &vb in &sm.vert_bone {
                if (vb as usize) < nb {
                    used[vb as usize] += 1;
                }
            }
            if let Some(&bad) = sm.vert_bone.iter().find(|&&b| b as usize >= nb) {
                d.push(Diag::err(format!("Подмодель «{}»: вершины привязаны к несуществующей кости {bad}", sm.name), "Повреждённый файл — краш или «взрыв» геометрии."));
            }
            if sm.norm_bone.iter().any(|&b| b as usize >= nb) {
                d.push(Diag::err(format!("Подмодель «{}»: нормали привязаны к несуществующей кости", sm.name), "Повреждённый файл."));
            }
            if sm.verts.len() > 2048 {
                d.push(Diag::err(format!("Подмодель «{}»: {} вершин (> 2048)", sm.name, sm.verts.len()), "MAXSTUDIOVERTS = 2048 на подмодель. Игра упадёт. Разбейте на несколько $body."));
            }
            if sm.verts.len() > 0 && sm.norms.len() > 2048 {
                d.push(Diag::warn(format!("Подмодель «{}»: {} нормалей", sm.name, sm.norms.len()), "Больше 2048 нормалей может переполнить буфер освещения движка."));
            }
            let tris: usize = sm.meshes.iter().map(|ms| ms.tris.len()).sum();
            total_tris += tris;
            for (mi, ms) in sm.meshes.iter().enumerate() {
                if ms.tris.iter().flatten().any(|v| v.vert as usize >= sm.verts.len() || v.norm as usize >= sm.norms.len()) {
                    d.push(Diag::err(format!("Подмодель «{}», меш {mi}: индекс вершины/нормали вне диапазона", sm.name), "Повреждённые данные треугольников — краш движка."));
                }
                let nref = m.skins.first().map(|s| s.len()).unwrap_or(0);
                if ms.skinref < 0 || (nref > 0 && ms.skinref as usize >= nref) {
                    d.push(Diag::err(format!("Подмодель «{}», меш {mi}: неверная ссылка на текстуру {}", sm.name, ms.skinref), "Меш будет без текстуры или краш."));
                }
            }
            if sm.verts.iter().any(|v| !v.is_finite()) {
                d.push(Diag::err(format!("NaN в вершинах подмодели «{}»", sm.name), "Повреждённые вершины."));
            }
        }
    }
    if total_tris > 20000 {
        d.push(Diag::warn(format!("{total_tris} треугольников"), "Очень тяжёлая модель для GoldSrc: на слабых ПК просядет FPS, особенно для моделей игроков (32 штуки на экране)."));
    }
    let _ = total_verts;

    // ---------- controllers ----------
    for (j, c) in m.controllers.iter().enumerate() {
        if c.bone < 0 || c.bone as usize >= nb {
            d.push(Diag::err(format!("Контроллер #{j} ссылается на несуществующую кость {}", c.bone), "Повреждённый файл."));
        }
        if !(0..=4).contains(&c.index) {
            d.push(Diag::warn(format!("Контроллер #{j}: индекс {} (допустимо 0–3 и 4 = рот)", c.index), "Код игры не сможет управлять этим контроллером."));
        }
        if c.start == c.end {
            d.push(Diag::info(format!("Контроллер #{j}: start == end ({})", c.start), "Контроллер ничего не делает."));
        }
    }

    // ---------- hitboxes ----------
    let kind = model_kind(m);
    if m.hitboxes.is_empty() && kind == Kind::Player {
        d.push(Diag::err("Нет хитбоксов", "У модели игрока нет хитбоксов — в неё невозможно попасть (или попадания считаются по ббоксу)."));
    }
    for (i, h) in m.hitboxes.iter().enumerate() {
        if h.bone < 0 || h.bone as usize >= nb {
            d.push(Diag::err(format!("Хитбокс #{i} привязан к несуществующей кости {}", h.bone), "Краш при попадании/трассировке."));
            continue;
        }
        let size = h.max - h.min;
        if size.min_element() <= 0.0 {
            d.push(Diag::warn(
                format!("Хитбокс #{i} ({}) нулевого/вывернутого размера", m.bones[h.bone as usize].name),
                format!("min {:?} max {:?}. В него невозможно попасть.", h.min, h.max),
            ).with_bone(h.bone as usize));
        } else if size.max_element() > 100.0 && kind == Kind::Player {
            d.push(Diag::warn(format!("Хитбокс #{i} ({}) очень большой", m.bones[h.bone as usize].name), format!("Размер {:.0}x{:.0}x{:.0}", size.x, size.y, size.z)).with_bone(h.bone as usize));
        }
        if !(0..=8).contains(&h.group) && kind == Kind::Player {
            d.push(Diag::warn(format!("Хитбокс #{i}: нестандартная группа {}", h.group), "CS 1.6 знает группы 0–8 (1 = голова). Урон будет считаться как generic.").with_bone(h.bone as usize));
        }
    }

    // ---------- attachments ----------
    for (i, a) in m.attachments.iter().enumerate() {
        if a.bone < 0 || a.bone as usize >= nb {
            d.push(Diag::err(format!("Аттачмент #{i} привязан к несуществующей кости {}", a.bone), "Вспышки/эффекты появятся в неправильном месте или краш."));
        }
    }
    if m.attachments.len() > 4 {
        d.push(Diag::warn(format!("{} аттачментов", m.attachments.len()), "Движок использует только первые 4 (MAXSTUDIOATTACHMENTS для клиента)."));
    }

    // ---------- textures ----------
    if m.textures.is_empty() && m.texture_file.is_none() {
        // already reported by loader
    }
    let mut odd = vec![];
    let mut npot = vec![];
    for t in &m.textures {
        if t.width > 512 || t.height > 512 {
            d.push(Diag::warn(
                format!("Текстура «{}» {}x{} больше 512", t.name, t.width, t.height),
                "Классический GoldSrc (до обновления HL25) и многие сборки CS 1.6 ограничивают текстуры моделей 512×512: текстура будет уменьшена или модель не загрузится.",
            ));
        }
        if t.width % 8 != 0 || t.height % 8 != 0 {
            odd.push(format!("{} {}x{}", t.name, t.width, t.height));
        } else if !is_pow2(t.width) || !is_pow2(t.height) {
            npot.push(format!("{} {}x{}", t.name, t.width, t.height));
        }
        if t.flags & NF_CHROME != 0 && (t.width != 64 || t.height != 64) {
            d.push(Diag::info(format!("Хромовая текстура «{}» не 64x64", t.name), "Хром в GoldSrc рассчитан на 64×64; другой размер даст неправильный эффект."));
        }
        if t.flags & NF_MASKED != 0 && !t.rgba.chunks(4).any(|p| p[3] == 0) {
            d.push(Diag::info(format!("Текстура «{}» помечена masked, но не использует цвет #255", t.name), "Прозрачность не появится — проверьте, что прозрачный цвет последний в палитре."));
        }
    }
    if !odd.is_empty() {
        d.push(Diag::info(format!("{} текстур с размером не кратным 8", odd.len()), format!("{}. Движок ресемплит такие текстуры — чуть мыльнее, возможен сдвиг UV на краях.", odd.join(", "))));
    }
    if !npot.is_empty() {
        d.push(Diag::info(format!("{} текстур не степень двойки", npot.len()), format!("{}. Движок перемасштабирует их (gl_round_down) — немного мыльнее.", npot.join(", "))));
    }
    let nref = m.skins.first().map(|s| s.len()).unwrap_or(0);
    for (fi, fam) in m.skins.iter().enumerate() {
        for &r in fam {
            if r < 0 || r as usize >= m.textures.len().max(1) && !m.textures.is_empty() {
                d.push(Diag::err(format!("Скин #{fi} ссылается на несуществующую текстуру {r}"), "Повреждённая таблица скинов."));
                break;
            }
        }
    }
    let _ = nref;
    if m.skins.len() > 100 {
        d.push(Diag::warn(format!("{} скинов", m.skins.len()), "Подозрительно много."));
    }

    // ---------- sequences ----------
    if m.sequences.is_empty() {
        d.push(Diag::err("Нет последовательностей", "Хотя бы одна анимация (idle) обязательна."));
    }
    let mut seq_names: HashMap<String, usize> = HashMap::new();
    for (i, s) in m.sequences.iter().enumerate() {
        if s.numframes <= 0 {
            d.push(Diag::err(format!("«{}»: {} кадров", s.label, s.numframes), "Последовательность без кадров — краш/деление на ноль.").with_seq(i, 0));
        }
        if !(s.fps > 0.0) || !s.fps.is_finite() {
            d.push(Diag::warn(format!("«{}»: fps = {}", s.label, s.fps), "Анимация не будет проигрываться.").with_seq(i, 0));
        } else if s.fps > 200.0 {
            d.push(Diag::info(format!("«{}»: fps = {}", s.label, s.fps), "Очень высокий fps — анимация промелькнёт мгновенно.").with_seq(i, 0));
        }
        if s.seqgroup < 0 || s.seqgroup as usize >= m.seqgroups.len().max(1) {
            d.push(Diag::err(format!("«{}»: неверная группа {}", s.label, s.seqgroup), "Повреждённый файл.").with_seq(i, 0));
        }
        if s.numblends > 2 && s.numblends != 9 {
            d.push(Diag::info(format!("«{}»: {} блендов", s.label, s.numblends), "Стандартный движок HL смешивает только 2 бленда; клиент CS 1.6 умеет 9 (аим-анимации игрока). Другое количество может отображаться неправильно.").with_seq(i, 0));
        }
        for e in &s.events {
            if e.frame < 0 || e.frame >= s.numframes.max(1) {
                d.push(Diag::warn(format!("«{}»: событие {} на кадре {} вне диапазона 0–{}", s.label, e.event, e.frame, s.numframes - 1), "Событие (звук/вспышка) никогда не сработает.").with_seq(i, 0));
            }
            if e.event == 5004 && e.options.trim().is_empty() {
                d.push(Diag::warn(format!("«{}»: событие звука 5004 без имени файла", s.label), "Пустой звук — в консоли будет ошибка.").with_seq(i, e.frame.max(0) as usize));
            }
        }
        if let Some(&prev) = seq_names.get(&s.label.to_ascii_lowercase()) {
            if kind != Kind::Player {
                d.push(Diag::info(format!("Повторяющееся имя последовательности «{}» (#{prev} и #{i})", s.label), "Поиск по имени (LookupSequence) найдёт только первую."));
            }
        }
        seq_names.insert(s.label.to_ascii_lowercase(), i);
        if s.motiontype & (STUDIO_LX | STUDIO_LY | STUDIO_LZ) != 0 && s.linearmovement.length() < 0.001 {
            d.push(Diag::info(format!("«{}»: LX/LY без смещения", s.label), "Флаг линейного движения есть, а linearmovement = 0."));
        }
    }

    // ---------- kind-specific ----------
    match kind {
        Kind::Player => check_player(m, &mut d),
        Kind::ViewModel => {
            if !m.sequences.iter().any(|s| s.label.to_ascii_lowercase().contains("idle")) {
                d.push(Diag::info("v_ модель без idle-анимации", "Обычно 0-я последовательность — idle. Код оружия CS проигрывает анимации по индексам, а не по именам: порядок должен совпадать с оригиналом."));
            }
            let muzzle: Vec<i32> = m.sequences.iter().flat_map(|s| s.events.iter()).filter(|e| matches!(e.event, 5001 | 5011 | 5021 | 5031)).map(|e| (e.event - 5001) / 10).collect();
            if let Some(&need) = muzzle.iter().max() {
                if need as usize >= m.attachments.len() {
                    d.push(Diag::warn(
                        format!("Событие вспышки требует аттачмент {need}, а их {}", m.attachments.len()),
                        "События 5001/5011/5021/5031 рисуют вспышку выстрела у аттачмента 0/1/2/3. Без него вспышка появится в центре модели (или не появится).",
                    ));
                }
            }
            if m.hitboxes.len() > 0 {
                // fine
            }
        }
        _ => {}
    }

    // ---------- animation analysis ----------
    analyze_animations(m, &mut d, kind);

    // ---------- unused bones ----------
    if nb > 0 && m.bodyparts.iter().any(|b| !b.models.is_empty()) {
        let attached: Vec<bool> = (0..nb).map(|i| m.hitboxes.iter().any(|h| h.bone == i as i32) || m.attachments.iter().any(|a| a.bone == i as i32) || m.controllers.iter().any(|c| c.bone == i as i32)).collect();
        let has_children: Vec<bool> = (0..nb).map(|i| m.bones.iter().any(|b| b.parent == i as i32)).collect();
        let unused: Vec<&str> = (0..nb).filter(|&i| used[i] == 0 && !attached[i] && !has_children[i]).map(|i| m.bones[i].name.as_str()).collect();
        if !unused.is_empty() && unused.len() > 2 {
            d.push(Diag::info(
                format!("{} «пустых» костей", unused.len()),
                format!("К ним не привязаны вершины, хитбоксы и аттачменты, и у них нет детей: {}. Их можно удалить, чтобы облегчить модель (если они не нужны коду мода).", unused.iter().take(15).cloned().collect::<Vec<_>>().join(", ")),
            ));
        }
    }

    crate::diag::sort(&mut d);
    d
}

fn check_player(m: &Model, d: &mut Vec<Diag>) {
    let has_bone = |n: &str| m.bones.iter().position(|b| b.name.eq_ignore_ascii_case(n));
    match has_bone("Bip01 Spine") {
        None => d.push(Diag::err(
            "Нет кости «Bip01 Spine»",
            "Клиент CS 1.6 разделяет тело на ноги (анимация ходьбы) и торс (анимация оружия) по кости «Bip01 Spine»: всё до неё берётся из gait-анимации. \
             Без неё ноги не будут ходить отдельно от торса — модель будет скользить или вся проигрывать только анимацию оружия.",
        )),
        Some(si) => {
            let leg_bones = ["Bip01 L Thigh", "Bip01 R Thigh"];
            for lb in leg_bones {
                if let Some(li) = has_bone(lb) {
                    if li < si {
                        d.push(Diag::warn(
                            format!("«{lb}» стоит раньше «Bip01 Spine»"),
                            "Не ошибка, но тогда ноги анимируются по-другому, чем у стандартных моделей.",
                        ).with_bone(li));
                    }
                }
            }
        }
    }
    if has_bone("Bip01 Head").is_none() {
        d.push(Diag::warn("Нет кости «Bip01 Head»", "Нестандартный скелет: плагины/моды, ищущие голову по имени, не сработают."));
    }
    if !m.hitboxes.iter().any(|h| h.group == 1) && !m.hitboxes.is_empty() {
        d.push(Diag::err("Нет хитбокса головы (группа 1)", "В модель невозможно попасть в голову — хедшотов не будет."));
    }
    let has_seq = |r: &str| m.sequences.iter().any(|s| s.label.eq_ignore_ascii_case(r));
    let core = ["idle1", "crouch_idle", "walk", "run", "crouchrun", "jump", "death1", "head", "gutshot", "crouch_die"];
    let missing_core: Vec<&str> = core.iter().filter(|r| !has_seq(r)).cloned().collect();
    if !missing_core.is_empty() {
        d.push(Diag::err(
            format!("Нет базовых анимаций игрока: {}", missing_core.len()),
            format!("CS 1.6 ищет их по именам: {}. Без них игрок будет в позе 0-й анимации (T-поза/«dummy») при ходьбе/прыжке/смерти.", missing_core.join(", ")),
        ));
    }
    let weapons = ["knife", "onehanded", "dualpistols", "carbine", "rifle", "mp5", "shotgun", "m249", "ak47", "grenade", "c4"];
    let missing_w: Vec<String> = weapons.iter().filter(|w| !has_seq(&format!("ref_aim_{w}"))).map(|w| format!("ref_aim_{w}")).collect();
    if !missing_w.is_empty() {
        d.push(Diag::warn(
            format!("Нет аим-анимаций для {} типов оружия", missing_w.len()),
            format!(
                "Отсутствуют: {}. С таким оружием в руках модель встанет в T-позу (dualpistols — Elite, onehanded — пистолеты, carbine — M4A1/AUG/SG552/FAMAS, rifle — снайперки).",
                missing_w.join(", ")
            ),
        ));
    }
    if m.sequences.len() < 111 {
        d.push(Diag::info(
            format!("{} последовательностей (у стандартных моделей 111)", m.sequences.len()),
            "Если порядок отличается от оригинала, анимации смерти/прыжка, выбираемые по индексу (ACT_*), могут быть неверными.",
        ));
    }
    let mut no_blend: Vec<String> = vec![];
    let mut no_blend_first: Option<usize> = None;
    for (i, s) in m.sequences.iter().enumerate() {
        let l = s.label.to_ascii_lowercase();
        if (l.starts_with("ref_aim_") || l.starts_with("crouch_aim_")) && s.numblends < 2 {
            no_blend.push(s.label.clone());
            no_blend_first.get_or_insert(i);
        }
        if (l == "walk" || l == "run" || l == "crouchrun") && s.linearmovement.length() < 1.0 {
            d.push(Diag::warn(
                format!("«{}» без линейного движения (LX)", s.label),
                "Скорость gait-анимации рассчитывается по linearmovement. Без LX ноги будут двигаться с неправильной скоростью/«скользить».",
            ).with_seq(i, 0));
        }
    }
    if let Some(first) = no_blend_first {
        d.push(
            Diag::warn(
                format!("{} аим-анимаций без блендов", no_blend.len()),
                format!(
                    "У стандартных моделей CS ref_aim_*/crouch_aim_* имеют 9 блендов (наклон торса по вертикали). Без них игрок не наклоняется, когда смотрит вверх/вниз: {}",
                    no_blend.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
                ),
            )
            .with_seq(first, 0),
        );
    }
    if m.texture_file.is_some() {
        d.push(Diag::info("Текстуры во внешнем T.mdl", "Для модели игрока это нормально, но файл T.mdl обязательно должен быть на сервере в ресурсах."));
    }
}

/// Looks for broken bones in animations: one-frame glitches (spikes) and stretched limbs.
fn analyze_animations(m: &Model, d: &mut Vec<Diag>, kind: Kind) {
    let nb = m.bones.len();
    if nb == 0 || m.sequences.is_empty() {
        return;
    }
    // reference bone lengths: from the bone default values (= reference pose)
    let ref_len: Vec<f32> = m.bones.iter().map(|b| glam::Vec3::new(b.value[0], b.value[1], b.value[2]).length()).collect();
    // "skeletal" bones are biped limb/spine bones that must keep their length; helper bones
    // (magazines, slides, Bone01...) legitimately translate.
    let skeletal: Vec<bool> = m
        .bones
        .iter()
        .map(|b| {
            let n = b.name.to_ascii_lowercase();
            let grandparent_ok = b.parent >= 0 && m.bones.get(b.parent as usize).map(|p| p.parent >= 0).unwrap_or(false);
            grandparent_ok
                && n.starts_with("bip01")
                && ["thigh", "calf", "foot", "upperarm", "forearm", "hand", "spine", "neck", "head"].iter().any(|k| n.contains(k))
        })
        .collect();
    let mut stretched: Vec<(usize, usize, f32)> = vec![]; // seq, bone, ratio
    let mut jumps: Vec<(usize, usize, usize, f32)> = vec![]; // seq, bone, frame, dist
    let mut flips: Vec<(usize, usize, usize, f32)> = vec![];
    let mut nan_seqs = vec![];
    let angle = |a: glam::Quat, b: glam::Quat| 2.0 * a.dot(b).abs().min(1.0).acos().to_degrees();
    for (si, s) in m.sequences.iter().enumerate() {
        let nf = s.numframes.max(1) as usize;
        if m.anim_data.get(s.seqgroup.max(0) as usize).map(|x| x.is_none()).unwrap_or(true) {
            continue;
        }
        let poses: Vec<super::mdl::Pose> = (0..nf).map(|f| m.calc_pose(si, f as f32, [0.0, 0.0], &[], true)).collect();
        let mut max_ratio = vec![1.0f32; nb];
        let mut had_nan = false;
        for p in &poses {
            for b in 0..nb {
                if !p.pos[b].is_finite() || !p.rot[b].is_finite() {
                    had_nan = true;
                }
                if skeletal[b] && ref_len[b] > 1.0 && kind != Kind::ViewModel {
                    let r = p.pos[b].length() / ref_len[b];
                    let dev = if r >= 1.0 { r } else if r > 0.0 { 1.0 / r } else { 99.0 };
                    max_ratio[b] = max_ratio[b].max(dev);
                }
            }
        }
        // spikes: frame f differs a lot from f-1, but f+1 is back near f-1
        for f in 1..nf.saturating_sub(1) {
            let (a, p, c) = (&poses[f - 1], &poses[f], &poses[f + 1]);
            for b in 0..nb {
                let d1 = (p.pos[b] - a.pos[b]).length();
                let d2 = (c.pos[b] - a.pos[b]).length();
                if d1 > 4.0 && d2 < d1 * 0.25 && m.bones[b].parent >= 0 {
                    jumps.push((si, b, f, d1));
                }
                let a1 = angle(a.rot[b], p.rot[b]);
                let a2 = angle(a.rot[b], c.rot[b]);
                if a1 > 60.0 && a2 < a1 * 0.25 {
                    flips.push((si, b, f, a1));
                }
            }
        }
        if had_nan {
            nan_seqs.push(si);
        }
        for b in 0..nb {
            if max_ratio[b] > 1.2 {
                stretched.push((si, b, max_ratio[b]));
            }
        }
    }

    for si in nan_seqs {
        d.push(Diag::err(format!("NaN в анимации «{}»", m.sequences[si].label), "Повреждённые данные анимации — модель исчезнет на этой анимации.").with_seq(si, 0));
    }

    if !stretched.is_empty() {
        let mut by_seq: std::collections::BTreeMap<usize, Vec<(usize, f32)>> = Default::default();
        for (s, b, r) in &stretched {
            by_seq.entry(*s).or_default().push((*b, *r));
        }
        let total_seq = by_seq.len();
        if total_seq > 8 && total_seq * 2 > m.sequences.len() {
            // nearly everything is stretched -> the whole animation set is from another skeleton
            let mut worst: std::collections::BTreeMap<usize, f32> = Default::default();
            for (_, b, r) in &stretched {
                let w = worst.entry(*b).or_default();
                *w = w.max(*r);
            }
            let list: Vec<String> = worst.iter().take(8).map(|(b, r)| format!("{} ×{:.2}", m.bones[*b].name, r)).collect();
            d.push(Diag::err(
                format!("Растянутые кости в {total_seq} из {} анимаций", m.sequences.len()),
                format!(
                    "Анимации сделаны для другого скелета (другие пропорции): {}. В игре конечности будут вытягиваться/сжиматься. \
                     Перекомпилируйте анимации под референс этой модели (или модель под стандартный скелет).",
                    list.join(", ")
                ),
            ));
        } else {
            for (s, bones) in by_seq.iter().take(12) {
                let worst = bones.iter().cloned().fold((0, 0.0f32), |a, b| if b.1 > a.1 { b } else { a });
                let list: Vec<String> = bones.iter().take(6).map(|(b, r)| format!("{} ×{:.2}", m.bones[*b].name, r)).collect();
                d.push(
                    Diag::warn(
                        format!("«{}»: растягиваются кости скелета ({} шт.)", m.sequences[*s].label, bones.len()),
                        format!(
                            "Длина кости в анимации отличается от референса: {}. Обычно значит, что анимация снята с другого скелета \
                             или кости перепутаны при экспорте — в игре руки/ноги «вытянутся».",
                            list.join(", ")
                        ),
                    )
                    .with_seq(*s, 0)
                    .with_bone(worst.0),
                );
            }
        }
    }

    let mut report = |list: &mut Vec<(usize, usize, usize, f32)>, rot: bool| {
        list.sort_by(|a, b| b.3.total_cmp(&a.3));
        let mut seen = std::collections::HashSet::new();
        for (s, b, f, v) in list.iter() {
            if !seen.insert((*s, *b)) || seen.len() > 10 {
                continue;
            }
            let (title, detail) = if rot {
                (
                    format!("«{}»: кость «{}» дёргается (поворот) на кадре {f}", m.sequences[*s].label, m.bones[*b].name),
                    format!("Поворот на {v:.0}° на один кадр и обратно. Типичный «переворот» углов Эйлера (gimbal lock) или битый ключ при экспорте SMD — в игре будет видимый рывок."),
                )
            } else {
                (
                    format!("«{}»: кость «{}» дёргается (смещение) на кадре {f}", m.sequences[*s].label, m.bones[*b].name),
                    format!("Скачок на {v:.1} юнитов на один кадр и обратно. Похоже на битый ключ анимации — в игре будет рывок."),
                )
            };
            d.push(Diag::warn(title, detail).with_seq(*s, *f).with_bone(*b));
        }
    };
    report(&mut jumps, false);
    report(&mut flips, true);
}
