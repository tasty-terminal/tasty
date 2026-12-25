//! 로그인을 끝낸 뒤 브라우저에 보이는 페이지. 밖에서 읽어 오는 것이 없는 HTML 하나다.

use tasty_hub_account::Pages;

use crate::i18n::{current_language, t};

const PAGE: &str = include_str!("../../../../../assets/hub/sign_in.html");

/// 앱 언어의 세 페이지.
pub(super) fn pages() -> Pages {
    let page = |result, title, body| fill(result, current_language(), t(title), t(body));
    Pages {
        done: page(
            "done",
            "settings.hub.page_done_title",
            "settings.hub.page_done_body",
        ),
        denied: page(
            "denied",
            "settings.hub.page_denied_title",
            "settings.hub.page_denied_body",
        ),
        failed: page(
            "failed",
            "settings.hub.page_failed_title",
            "settings.hub.page_failed_body",
        ),
    }
}

/// 첫 `<style>`의 주석도 자리표시를 말하므로 본문의 자리만 바꾼다.
fn fill(result: &str, lang: &str, title: &str, body: &str) -> String {
    let (title, body) = (escape(title), escape(body));
    [
        ("<html lang=\"{lang}\">", format!("<html lang=\"{lang}\">")),
        ("<title>{title}</title>", format!("<title>{title}</title>")),
        (
            "data-result=\"{result}\"",
            format!("data-result=\"{result}\""),
        ),
        ("<h1>{title}</h1>", format!("<h1>{title}</h1>")),
        ("<p>{body}</p>", format!("<p>{body}</p>")),
    ]
    .into_iter()
    .fold(PAGE.to_owned(), |page, (slot, filled)| {
        page.replacen(slot, &filled, 1)
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_says_its_result_and_keeps_words_out_of_the_markup() {
        let page = fill("denied", "ko", "a <b> & \"c\"", "<script>");
        for part in [
            "<html lang=\"ko\">",
            "<body data-result=\"denied\">",
            "<title>a &lt;b&gt; &amp; &quot;c&quot;</title>",
            "<h1>a &lt;b&gt; &amp; &quot;c&quot;</h1>",
            "<p>&lt;script&gt;</p>",
        ] {
            assert_eq!(page.matches(part).count(), 1, "{part}");
        }
        assert_eq!(page.matches("<script").count(), 0);
        let pages = pages();
        for (page, result) in [
            (&pages.done, "done"),
            (&pages.denied, "denied"),
            (&pages.failed, "failed"),
        ] {
            assert!(page.contains(&format!("<body data-result=\"{result}\">")));
            assert!(!page.contains("<h1>{title}</h1>") && !page.contains("<h1>settings."));
        }
        assert_ne!(pages.done, pages.failed);
    }
}
