//! 줄 길이를 고르게 맞추는 줄바꿈(시안 CSS `text-wrap: balance`).
//! 최대 폭에서 나온 줄 수를 유지하는 가장 좁은 폭으로 다시 배치한다. 그 폭이 가장 긴 줄을
//! 최소로 만들므로 마지막 줄에 한두 글자만 남는 꼬리("ありま / す。")가 생기지 않는다.

use std::sync::Arc;

/// 폭을 반으로 나눠 찾는 횟수. 상태 화면 폭(수백 px)에서 1px 아래까지 좁힌다.
const BISECT_STEPS: usize = 12;

/// `text` 를 `max_w` 안에서 가운데 정렬로 배치하되, 여러 줄이면 줄 길이가 고르게 되는 폭을 쓴다.
/// 한 줄에 들어가면 그대로 둔다. 같은 입력은 같은 폭들로 배치하므로 egui 배치 캐시를 그대로 탄다.
pub(crate) fn balanced_galley(
    ctx: &egui::Context,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_w: f32,
) -> Arc<egui::Galley> {
    balanced_layout(max_w, |w| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), font.clone(), color, w);
        job.halign = egui::Align::Center;
        ctx.fonts_mut(|f| f.layout_job(job))
    })
}

/// `lay(w)` 가 폭 `w` 로 배치한 결과를 받아, `max_w` 에서 나온 줄 수를 유지하는 가장 좁은 폭으로
/// 다시 배치한다. 한 줄이면 그대로 둔다. 글꼴·줄 높이를 정하는 것은 `lay` 다.
/// 좁힌 폭이 `max_w` 배치에 없던 낱말 안 끊김을 만들면 그 폭은 받지 않는다. 낱말 안에서 끊는 것은
/// 한 낱말이 `max_w` 보다 길 때뿐이다.
pub(crate) fn balanced_layout(
    max_w: f32,
    lay: impl Fn(f32) -> Arc<egui::Galley>,
) -> Arc<egui::Galley> {
    let full = lay(max_w);
    let rows = full.rows.len();
    if rows <= 1 {
        return full;
    }
    let inside = breaks_inside_words(&full);
    // hi 는 언제나 줄 수가 그대로이고 낱말 안 끊김이 늘지 않은 폭이다.
    let (mut lo, mut hi) = (0.0_f32, max_w);
    for _ in 0..BISECT_STEPS {
        let mid = (lo + hi) * 0.5;
        let g = lay(mid);
        if g.rows.len() <= rows && breaks_inside_words(&g) <= inside {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lay(hi)
}

/// 낱말 경계가 아닌 자리에서 바뀐 줄의 수. 경계는 egui 가 먼저 고르는 자리와 같다: 공백(NBSP 제외)
/// 뒤, 줄 머리 금지 글자가 아닌 글자 앞의 한자·가나 뒤, 한자·가나 앞. 낱말은 들어가고 뒤 공백이
/// 넘치면 egui 는 공백 앞에서 줄을 닫으므로 공백(NBSP 제외) 앞도 경계다. 개행으로 바뀐 줄은 세지 않는다.
fn breaks_inside_words(g: &egui::Galley) -> usize {
    g.rows
        .windows(2)
        .filter(|pair| {
            let (row, next) = (&pair[0], &pair[1]);
            if row.ends_with_newline {
                return false;
            }
            match (row.glyphs.last(), next.glyphs.first()) {
                (Some(a), Some(b)) => !is_word_boundary(a.chr, b.chr),
                _ => false,
            }
        })
        .count()
}

fn is_word_boundary(before: char, after: char) -> bool {
    (before.is_whitespace() && before != '\u{a0}')
        || (after.is_whitespace() && after != '\u{a0}')
        || (is_cjk(before) && !NO_LINE_START.contains(after))
        || is_cjk(after)
}

/// egui 줄바꿈이 한자·가나로 보는 글자(한글은 공백에서만 바뀐다).
fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{2B740}'..='\u{2B81F}').contains(&c)
        || ('\u{3040}'..='\u{30FF}').contains(&c)
}

/// egui 가 한자·가나 뒤 줄 머리에 두지 않는 글자.
const NO_LINE_START: &str = ")]｝〕〉》」』】〙〗〟'\"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.！％），．：；？］”’…";

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> egui::Context {
        let ctx = tasty_egui_theme::new_context();
        // 첫 프레임은 폰트 준비 전이라 한 번 돌려 둔다.
        ctx.run_pass(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        ctx
    }

    /// 상태 화면 보조 줄과 같은 caption 크기.
    fn font() -> egui::FontId {
        let theme = tasty_type_appearance::theme::Theme::with_colors_and_zoom(
            tasty_themes::mocha_fallback_colors(),
            false,
            1.0,
        );
        egui::FontId::proportional(theme.font_size_caption.value())
    }

    fn row_texts(g: &egui::Galley) -> Vec<String> {
        g.rows
            .iter()
            .map(|r| r.glyphs.iter().map(|gl| gl.chr).collect::<String>())
            .collect()
    }

    fn widest(g: &egui::Galley) -> f32 {
        g.rows.iter().map(|r| r.rect().width()).fold(0.0, f32::max)
    }

    fn greedy(ctx: &egui::Context, text: &str, w: f32) -> Arc<egui::Galley> {
        let job = egui::text::LayoutJob::simple(text.to_owned(), font(), egui::Color32::WHITE, w);
        ctx.fonts_mut(|f| f.layout_job(job))
    }

    /// 한 줄에 들어가는 문장은 그대로 한 줄이다.
    #[test]
    fn a_line_that_fits_stays_one_line() {
        let ctx = ctx();
        let g = balanced_galley(&ctx, "No image loaded", font(), egui::Color32::WHITE, 300.0);
        assert_eq!(g.rows.len(), 1);
    }

    /// 줄 수는 그대로이고 가장 긴 줄은 앞에서부터 채운 배치보다 길지 않으며, 마지막 줄에
    /// 한 낱말만 남는 꼬리가 사라진다.
    #[test]
    fn the_same_number_of_lines_with_no_short_tail() {
        let ctx = ctx();
        let text = "Over 16384\u{a0}px on a side, or needs more than 512\u{a0}MiB to decode.";
        for w in [120.0, 160.0, 200.0, 260.0] {
            let plain = greedy(&ctx, text, w);
            let g = balanced_galley(&ctx, text, font(), egui::Color32::WHITE, w);
            assert_eq!(g.rows.len(), plain.rows.len(), "width {w}");
            assert!(widest(&g) <= widest(&plain) + 0.01, "width {w}");
            assert!(widest(&g) <= w + 0.01, "width {w}");
            if g.rows.len() > 1 {
                let last = g.rows.last().map_or(0.0, |r| r.rect().width());
                assert!(last >= widest(&g) * 0.5, "width {w}: {:?}", row_texts(&g));
            }
        }
    }

    /// 앞에서부터 채우면 한 낱말이 남는 문장도 고른 두 줄이 된다.
    #[test]
    fn a_one_word_tail_moves_up_to_even_lines() {
        let ctx = ctx();
        let text = "Image is too large to open";
        let one = greedy(&ctx, text, 1000.0).rows[0].rect().width();
        let w = one - 1.0;
        let plain = greedy(&ctx, text, w);
        assert_eq!(row_texts(&plain).last().map(|s| s.trim()), Some("open"));
        let g = balanced_galley(&ctx, text, font(), egui::Color32::WHITE, w);
        assert_eq!(g.rows.len(), 2);
        let texts = row_texts(&g);
        assert_ne!(texts[1].trim(), "open", "{texts:?}");
    }

    /// 최대 폭에 들어가는 낱말은 좁힌 폭에서도 낱말 안에서 끊지 않는다. 줄 수만 보면 "MMMMMMMMMM M" 은
    /// 첫 낱말을 둘로 갈라도 두 줄이라 더 좁은 폭이 고르게 보인다.
    #[test]
    fn a_word_that_fits_the_widest_line_stays_whole() {
        let ctx = ctx();
        let word = "MMMMMMMMMM";
        let text = format!("{word} M");
        let w = greedy(&ctx, word, 1000.0).rows[0].rect().width() + 4.0;
        let plain = greedy(&ctx, &text, w);
        assert_eq!(plain.rows.len(), 2, "{:?}", row_texts(&plain));
        let g = balanced_galley(&ctx, &text, font(), egui::Color32::WHITE, w);
        let texts = row_texts(&g);
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert_eq!(texts[0].trim(), word, "{texts:?}");
        assert_eq!(breaks_inside_words(&g), 0, "{texts:?}");
    }

    /// 최대 폭이 첫 낱말은 담고 뒤 공백은 담지 못하면 egui 는 공백 앞에서 줄을 닫는다. 그 경계를
    /// 낱말 안 끊김으로 세면 좁힌 폭의 진짜 낱말 안 끊김("MMMMMMM / MMM M")이 같은 수로 통과한다.
    #[test]
    fn a_word_whose_trailing_space_overflows_stays_whole() {
        let ctx = ctx();
        let word = "MMMMMMMMMM";
        let text = format!("{word} M");
        let word_w = greedy(&ctx, word, 1000.0).rows[0].rect().width();
        let with_space = greedy(&ctx, &format!("{word} N"), 1000.0).rows[0].glyphs[word.len() + 1]
            .pos
            .x;
        assert!(with_space > word_w + 0.5, "{word_w} {with_space}");
        let w = (word_w + with_space) * 0.5;
        let plain = greedy(&ctx, &text, w);
        assert_eq!(plain.rows.len(), 2, "{:?}", row_texts(&plain));
        let g = balanced_galley(&ctx, &text, font(), egui::Color32::WHITE, w);
        let texts = row_texts(&g);
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert_eq!(texts[0].trim(), word, "{texts:?}");
        assert_eq!(breaks_inside_words(&g), 0, "{texts:?}");
    }

    /// 최대 폭보다 긴 낱말은 여전히 낱말 안에서 끊고, 줄은 최대 폭을 넘지 않는다.
    #[test]
    fn a_word_longer_than_the_widest_line_still_breaks_inside() {
        let ctx = ctx();
        let word = "MMMMMMMMMMMMMMMMMMMM";
        let text = format!("{word} M");
        let w = greedy(&ctx, word, 1000.0).rows[0].rect().width() * 0.6;
        let g = balanced_galley(&ctx, &text, font(), egui::Color32::WHITE, w);
        let texts = row_texts(&g);
        assert!(breaks_inside_words(&g) >= 1, "{texts:?}");
        assert!(widest(&g) <= w + 0.01, "{texts:?}");
        assert_eq!(texts.concat(), text, "{texts:?}");
    }

    /// 숫자와 단위 사이의 NBSP 에서는 줄을 바꾸지 않는다.
    #[test]
    fn a_number_stays_with_its_unit() {
        let ctx = ctx();
        let text = "Over 16384\u{a0}px on a side, or needs more than 512\u{a0}MiB to decode.";
        for w in (60..=260).step_by(4) {
            let g = balanced_galley(&ctx, text, font(), egui::Color32::WHITE, w as f32);
            for row in row_texts(&g) {
                let row = row.trim_end();
                assert!(
                    !row.ends_with("16384") && !row.ends_with("512"),
                    "width {w}: {:?}",
                    row_texts(&g)
                );
            }
        }
    }

    /// egui 는 한자·가나 뒤에서 전각 문장부호를 줄 머리에 두지 않는다. 그 앞은 낱말 경계가 아니다.
    #[test]
    fn a_full_width_mark_after_cjk_is_not_a_boundary() {
        let ctx = ctx();
        for mark in "！％），．：；？］”’…".chars() {
            let text = format!("一二三{mark}四五六");
            let one = greedy(&ctx, "一", f32::INFINITY).size().x;
            let g = greedy(&ctx, &text, one * 3.5);
            assert_ne!(g.rows[1].glyphs[0].chr, mark, "{text}: {:?}", row_texts(&g));
            assert!(!is_word_boundary('三', mark), "{mark}");
        }
    }
}
