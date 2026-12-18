//! 터미널 글꼴 경로가 파일이나 이름을 실제로 그릴 수 있는지 판정한다.
//!
//! face 가 등록되어도 터미널이 그 파일로 그린다는 뜻이 아니다. cmap 이 없으면 셰이핑이 다른 글꼴로
//! 넘어가고 hhea 가 없으면 래스터가 비어 있다. 그래서 그 파일만 든 `FontSystem` 에서 파일의 cmap 에 있는
//! 글자를 셰이핑하고 래스터까지 확인한다. 시스템 글꼴이 없으니 다른 글꼴로의 대체도 없다.
//! 일부 글리프만 손상된 파일은 그릴 수 있는 글자가 있으므로 통과한다.

use std::sync::Arc;

use cosmic_text::{Attrs, Buffer, Family, Font, FontSystem, Metrics, Shaping, SwashCache, fontdb};

use crate::FontConfig;

/// 터미널이 그 값을 쓰지 못하는 이유.
#[derive(Debug)]
pub enum TerminalFontRejection {
    Read(std::io::Error),
    /// fontdb 가 face 를 하나도 등록하지 못했다.
    NoFace,
    /// face 는 있지만 어느 face 도 글자를 그리지 못한다.
    CannotDraw,
    /// 그 이름의 글꼴이 없다.
    FamilyNotFound,
}

impl std::fmt::Display for TerminalFontRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(f, "cannot read font file: {error}"),
            Self::NoFace => write!(f, "no font face in the file"),
            Self::CannotDraw => write!(f, "no face can draw a glyph"),
            Self::FamilyNotFound => write!(f, "no font with this family name"),
        }
    }
}

impl std::error::Error for TerminalFontRejection {}

// 재는 크기는 판정에 영향을 주지 않는다. 래스터가 나올 만큼 크면 된다.
const PROBE_SIZE: f32 = 14.0;
const PROBE_LINE_HEIGHT: f32 = 17.0;
/// 빈 글리프만 고르는 일을 피하려고 cmap 전체에 고르게 퍼뜨려 보는 글자 수의 상한.
const PROBE_CHARS: usize = 32;

/// 그 면으로 그 글자의 칸에 찍히는 픽셀이 있는지 본다. 글리프 0 은 글자가 없다는 뜻이라 세지
/// 않고, 다른 면이 그린 글리프도 세지 않는다.
fn draws_char(
    system: &mut FontSystem,
    swash: &mut SwashCache,
    face: &fontdb::FaceInfo,
    ch: char,
) -> bool {
    let Some((family, _)) = face.families.first() else {
        return false;
    };
    let attrs = Attrs::new()
        .family(Family::Name(family))
        .weight(face.weight)
        .style(face.style)
        .stretch(face.stretch);
    let mut buffer = Buffer::new(system, Metrics::new(PROBE_SIZE, PROBE_LINE_HEIGHT));
    let mut text = [0u8; 4];
    buffer.set_text(
        system,
        ch.encode_utf8(&mut text),
        &attrs,
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(system, false);
    let keys: Vec<_> = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .filter(|glyph| glyph.glyph_id != 0 && glyph.font_id == face.id)
        .map(|glyph| glyph.physical((0.0, 0.0), 1.0).cache_key)
        .collect();
    keys.into_iter().any(|key| {
        swash
            .get_image_uncached(system, key)
            .is_some_and(|image| image.data.iter().any(|byte| *byte != 0))
    })
}

/// 파일 자기 cmap 에 있는 글자들. 라틴 글자가 없는 기호 글꼴도 그 글꼴의 글자로 잰다.
fn probe_chars(font: &Font) -> Vec<char> {
    let mut chars = Vec::new();
    font.as_swash().charmap().enumerate(|code, glyph| {
        if glyph != 0
            && let Some(ch) = char::from_u32(code)
            && !ch.is_whitespace()
            && !ch.is_control()
        {
            chars.push(ch);
        }
    });
    let step = (chars.len() / PROBE_CHARS).max(1);
    chars.into_iter().step_by(step).collect()
}

/// 비어 있거나 `monospace` 면 어떤 글꼴도 지정하지 않은 값이다.
pub(crate) fn names_a_font(family: &str) -> bool {
    !family.is_empty() && !family.eq_ignore_ascii_case("monospace")
}

/// 파일 안에서 터미널이 쓸 면. family 가 파일의 면을 가리키면 그 면, 아니면 첫 면이다.
pub(crate) fn chosen_face(
    db: &fontdb::Database,
    ids: &[fontdb::ID],
    family: &str,
) -> Option<fontdb::ID> {
    let named = names_a_font(family)
        .then(|| {
            ids.iter()
                .copied()
                .find(|id| db.face(*id).is_some_and(|face| has_family(face, family)))
        })
        .flatten();
    named.or_else(|| ids.first().copied())
}

/// 이 바이트에서 터미널이 쓸 면의 번호. 미리보기도 같은 면을 그리도록 쓴다. 면이 없으면 0 이다.
pub fn terminal_face_index(bytes: &[u8], family: &str) -> u32 {
    let mut db = fontdb::Database::new();
    let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(bytes.to_vec())));
    chosen_face(&db, &ids, family)
        .and_then(|id| db.face(id))
        .map_or(0, |face| face.index)
}

/// 그 면이 자기 cmap 의 글자를 하나라도 그리는지 본다.
fn face_draws(system: &mut FontSystem, swash: &mut SwashCache, id: fontdb::ID) -> bool {
    let Some(font) = Font::new(system.db(), id, fontdb::Weight::NORMAL) else {
        return false;
    };
    let chars = probe_chars(&font);
    let Some(face) = system.db().face(id).cloned() else {
        return false;
    };
    chars
        .into_iter()
        .any(|ch| draws_char(system, swash, &face, ch))
}

/// 이 바이트에서 `pick` 이 고른 면을 판정하고 그 면의 번호를 돌려준다.
fn judge_picked(
    bytes: Vec<u8>,
    pick: impl FnOnce(&fontdb::Database, &[fontdb::ID]) -> Option<fontdb::ID>,
) -> Result<u32, TerminalFontRejection> {
    let mut db = fontdb::Database::new();
    let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
    if ids.is_empty() {
        return Err(TerminalFontRejection::NoFace);
    }
    let picked = pick(&db, &ids).ok_or(TerminalFontRejection::CannotDraw)?;
    let index = db
        .face(picked)
        .map(|face| face.index)
        .ok_or(TerminalFontRejection::CannotDraw)?;
    // 고른 면만 남겨 같은 family 의 다른 면이 대신 그려 통과시키지 못하게 한다.
    for id in ids.iter().filter(|id| **id != picked) {
        db.remove_face(*id);
    }
    let mut system = FontSystem::new_with_locale_and_db("en".to_owned(), db);
    let mut swash = SwashCache::new();
    if face_draws(&mut system, &mut swash, picked) {
        Ok(index)
    } else {
        Err(TerminalFontRejection::CannotDraw)
    }
}

/// 터미널이 이 바이트에서 쓸 면(`chosen_face`)을 판정하고 그 면의 번호를 돌려준다. 터미널 렌더러와
/// 설정 행이 같은 판정을 거치므로, 거절된 파일은 렌더러도 쓰지 않는다.
pub fn judge_terminal_bytes(bytes: Vec<u8>, family: &str) -> Result<u32, TerminalFontRejection> {
    judge_picked(bytes, |db, ids| chosen_face(db, ids, family))
}

/// 이 경로의 파일에서 터미널이 쓸 면을 판정한다.
pub fn judge_terminal_file(path: &str, family: &str) -> Result<u32, TerminalFontRejection> {
    let bytes = crate::read_custom_font(path).map_err(TerminalFontRejection::Read)?;
    judge_terminal_bytes(bytes, family)
}

pub(crate) fn has_family(face: &fontdb::FaceInfo, family: &str) -> bool {
    face.families
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case(family))
}

fn bytes_provide_family(bytes: &[u8], family: &str) -> bool {
    let mut db = fontdb::Database::new();
    db.load_font_source(fontdb::Source::Binary(Arc::new(bytes.to_vec())));
    db.faces().any(|face| has_family(face, family))
}

/// 이 파일이 그 이름의 글꼴을 제공하는지 본다. 값이 비었거나 읽지 못하면 거짓이다.
pub fn file_provides_family(path: &str, family: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    crate::read_custom_font(path).is_ok_and(|bytes| bytes_provide_family(&bytes, family))
}

impl FontConfig {
    /// 터미널이 이 이름을 쓸 수 있는지 판정한다. `custom_path` 는 이 행의 파일이다. 그 파일이 제공하는
    /// 이름은 시스템 목록에 없으므로 함께 찾는다. 다른 행의 파일이 끼지 않도록 파일은 이 호출 안에서만
    /// 보고 `self` 에 넣지 않는다. `self` 는 custom 파일을 넣은 적이 없는 구성이어야 한다.
    pub fn judge_terminal_family(
        &self,
        family: &str,
        custom_path: &str,
    ) -> Result<(), TerminalFontRejection> {
        let mut found = false;
        if !custom_path.is_empty()
            && let Ok(bytes) = crate::read_custom_font(custom_path)
            && bytes_provide_family(&bytes, family)
        {
            found = true;
            if judge_terminal_bytes(bytes, family).is_ok() {
                return Ok(());
            }
        }
        let db = self.font_system.db();
        let faces: Vec<_> = db
            .faces()
            .filter(|face| has_family(face, family))
            .map(|face| face.id)
            .collect();
        found |= !faces.is_empty();
        for id in faces {
            let mut found_face = None;
            db.with_face_data(id, |data, index| found_face = Some((data.to_vec(), index)));
            let Some((bytes, index)) = found_face else {
                continue;
            };
            let at_index = |db: &fontdb::Database, ids: &[fontdb::ID]| {
                ids.iter()
                    .copied()
                    .find(|id| db.face(*id).is_some_and(|face| face.index == index))
            };
            if judge_picked(bytes, at_index).is_ok() {
                return Ok(());
            }
        }
        Err(if found {
            TerminalFontRejection::CannotDraw
        } else {
            TerminalFontRejection::FamilyNotFound
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::D2CODING_REGULAR_TTF as VALID;
    use crate::test_fonts::{
        RENAMED_FAMILY, TempFont, collection, renamed, table, table_record, without_table,
    };
    use tasty_utils::local_path::LocalPathExt as _;

    fn negative_height() -> Vec<u8> {
        let mut font = VALID.to_vec();
        let (hhea, _) = table(&font, b"hhea");
        font[hhea + 4..hhea + 6].copy_from_slice(&(-1000i16).to_be_bytes());
        font[hhea + 6..hhea + 8].copy_from_slice(&1000i16.to_be_bytes());
        font
    }

    fn glyf_garbage() -> Vec<u8> {
        let mut font = VALID.to_vec();
        let (glyf, len) = table(&font, b"glyf");
        font[glyf + len / 4..glyf + len / 2].fill(0xff);
        font
    }

    /// cmap 을 기호 하나(U+2603)만 있는 형식 4 표로 바꾼다. 라틴 글자가 없는 글꼴의 대역이다.
    fn only_a_symbol() -> Vec<u8> {
        let mut font = VALID.to_vec();
        let (cmap, _) = table(&font, b"cmap");
        // 원본에서 'M' 을 그리는 글리프 번호. 내용이 있는 글리프면 무엇이든 된다.
        const GLYPH: u16 = 78;
        const SYMBOL: u16 = 0x2603;
        let delta = GLYPH.wrapping_sub(SYMBOL);
        let words: [u16; 24] = [
            0, 1, 3, 1, 0, 12, // cmap 머리와 레코드 하나
            4, 32, 0, 4, 4, 1, 0, // 형식 4 머리, 구간 둘
            SYMBOL, 0xffff, 0, SYMBOL, 0xffff, delta, 1, 0, 0, 0, 0,
        ];
        for (i, word) in words.iter().enumerate() {
            font[cmap + i * 2..cmap + i * 2 + 2].copy_from_slice(&word.to_be_bytes());
        }
        let record = table_record(&font, b"cmap");
        font[record + 12..record + 16].copy_from_slice(&48u32.to_be_bytes());
        font
    }

    fn bytes_verdict(bytes: Vec<u8>) -> &'static str {
        match judge_terminal_bytes(bytes, "") {
            Ok(_) => "ok",
            Err(TerminalFontRejection::NoFace) => "no face",
            Err(TerminalFontRejection::CannotDraw) => "cannot draw",
            Err(_) => "other",
        }
    }

    #[test]
    fn files_the_terminal_cannot_use_are_rejected() {
        assert_eq!(bytes_verdict(b"this is not a font\n".to_vec()), "no face");
        assert_eq!(bytes_verdict(Vec::new()), "no face");
        assert_eq!(bytes_verdict(VALID[..200].to_vec()), "no face");
        assert_eq!(bytes_verdict(VALID[..1024].to_vec()), "no face");
        assert_eq!(bytes_verdict(without_table(b"cmap")), "cannot draw");
        assert_eq!(bytes_verdict(without_table(b"hhea")), "cannot draw");
    }

    /// egui 판정과 갈리는 입력이다. 줄 높이가 음수여도 터미널은 그 파일로 그린다.
    #[test]
    fn files_the_terminal_can_draw_pass() {
        assert_eq!(bytes_verdict(VALID.to_vec()), "ok");
        assert_eq!(bytes_verdict(negative_height()), "ok");
        assert_eq!(bytes_verdict(glyf_garbage()), "ok");
    }

    /// 고른 면이 그리지 못하면 같은 family 의 다른 면이 그려도 통과시키지 않는다. 고른 0번은
    /// Bold 라 보통 굵기로 셰이핑하면 1번 Regular 가 대신 골린다.
    #[test]
    fn a_broken_chosen_face_is_not_covered_by_a_sibling() {
        use crate::test_fonts::remove_table;
        let fonts = collection(&[
            remove_table(crate::D2CODING_BOLD_TTF.to_vec(), b"hhea"),
            VALID.to_vec(),
        ]);
        assert!(matches!(
            judge_terminal_bytes(fonts, ""),
            Err(TerminalFontRejection::CannotDraw)
        ));
    }

    /// 판정은 터미널이 쓸 면을 잰다. 첫 면이 그리지 못하면 다른 면이 정상이어도 거절한다.
    #[test]
    fn a_collection_is_judged_by_the_face_the_terminal_uses() {
        let fonts = collection(&[renamed(without_table(b"cmap")), VALID.to_vec()]);
        assert!(matches!(
            judge_terminal_bytes(fonts.clone(), ""),
            Err(TerminalFontRejection::CannotDraw)
        ));
        assert!(matches!(
            judge_terminal_bytes(fonts.clone(), RENAMED_FAMILY),
            Err(TerminalFontRejection::CannotDraw)
        ));
        assert_eq!(
            judge_terminal_bytes(fonts, crate::D2CODING_FAMILY).unwrap(),
            1
        );
    }

    #[test]
    fn the_preview_face_index_follows_the_terminal_choice() {
        let fonts = collection(&[renamed(VALID.to_vec()), VALID.to_vec()]);
        assert_eq!(terminal_face_index(&fonts, ""), 0);
        assert_eq!(terminal_face_index(&fonts, RENAMED_FAMILY), 0);
        assert_eq!(terminal_face_index(&fonts, crate::D2CODING_FAMILY), 1);
        assert_eq!(terminal_face_index(&fonts, "No Such Family"), 0);
    }

    #[test]
    fn a_font_without_latin_letters_is_judged_by_its_own_glyphs() {
        assert_eq!(bytes_verdict(only_a_symbol()), "ok");
    }

    #[test]
    fn a_missing_path_and_a_folder_are_read_failures() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            dir.path().join_local("no-such-font.ttf"),
            dir.path().to_owned(),
        ] {
            let verdict = judge_terminal_file(&path.display().to_string(), "");
            assert!(
                matches!(verdict, Err(TerminalFontRejection::Read(_))),
                "{path:?}: {verdict:?}"
            );
        }
    }

    #[test]
    fn a_family_only_the_rows_file_provides_passes() {
        let file = TempFont::new(&renamed(VALID.to_vec()));
        let config = FontConfig::new(PROBE_SIZE, "");
        assert!(file_provides_family(&file.path(), RENAMED_FAMILY));
        assert!(
            config
                .judge_terminal_family(RENAMED_FAMILY, &file.path())
                .is_ok()
        );
    }

    /// 다른 행의 파일이 제공한 이름은 이 행에서 찾지 못한다. 판정이 구성을 바꾸면 여기서 드러난다.
    #[test]
    fn a_family_from_another_rows_file_is_not_found() {
        let file = TempFont::new(&renamed(VALID.to_vec()));
        let config = FontConfig::new(PROBE_SIZE, "");
        assert!(
            config
                .judge_terminal_family(RENAMED_FAMILY, &file.path())
                .is_ok()
        );
        assert!(matches!(
            config.judge_terminal_family(RENAMED_FAMILY, ""),
            Err(TerminalFontRejection::FamilyNotFound)
        ));
    }

    #[test]
    fn a_family_whose_file_cannot_draw_is_rejected() {
        let file = TempFont::new(&renamed(without_table(b"cmap")));
        let config = FontConfig::new(PROBE_SIZE, "");
        assert!(matches!(
            config.judge_terminal_family(RENAMED_FAMILY, &file.path()),
            Err(TerminalFontRejection::CannotDraw)
        ));
    }

    #[test]
    fn a_bundled_family_passes_and_an_unknown_one_is_not_found() {
        let config = FontConfig::new(PROBE_SIZE, "");
        assert!(
            config
                .judge_terminal_family(crate::D2CODING_FAMILY, "")
                .is_ok()
        );
        assert!(matches!(
            config.judge_terminal_family("Tasty No Such Family", ""),
            Err(TerminalFontRejection::FamilyNotFound)
        ));
    }
}
