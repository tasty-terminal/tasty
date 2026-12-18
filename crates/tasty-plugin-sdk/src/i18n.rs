//! Plugin 자체 i18n 헬퍼.
//!
//! Plugin process는 host의 i18n catalog에 접근할 수 없으므로 자기 lang/ 디렉터리에서
//! host와 같은 공용 로더로 설치본 및 사용자 번역을 평면 key→value 맵으로 읽는다.
//!
//! 동작은 host 의 `i18n::Translations` (본 바이너리 `src/i18n.rs`) 와 동일하게 — base = `en.toml`,
//! 활성 locale 파일 → 사용자 override 순서로 overlay. 키 미스 시 키 자체 반환.
//!
//! ```ignore
//! use tasty_plugin_sdk::{PluginEnv, i18n::Translator};
//!
//! let env = PluginEnv::load()?;
//! let tr = Translator::from_plugin_env(&env);
//! let label = tr.t("git_viewer.refresh");
//! ```

use std::collections::HashMap;
use std::path::Path;
use tasty_utils::local_path::LocalPathExt as _;

use crate::env::PluginEnv;

/// 미리 읽어 둔 템플릿을 채울 때 쓴다. 호스트·[`Translator::t_args`] 와 같은 구현이다.
pub use tasty_i18n::fill_args;

#[derive(Debug, Default)]
pub struct Translator {
    strings: HashMap<String, String>,
    /// 활성 locale code — 디버그용으로 보관.
    pub locale: String,
}

impl Translator {
    /// en.toml을 읽고 활성 언어 파일의 값을 덮어쓴다. 번역을 찾지 못한 키는 그대로 반환한다.
    pub fn load(lang_dir: &Path, locale: &str) -> Self {
        Self::load_with_overrides(lang_dir, locale, "", None)
    }

    /// Load the same catalog as the host, with an explicit parent language root.
    pub fn load_with_overrides(
        lang_dir: &Path,
        locale: &str,
        plugin_id: &str,
        user_lang_dir: Option<&Path>,
    ) -> Self {
        Self {
            strings: tasty_i18n::plugin_catalog::load(lang_dir, locale, plugin_id, user_lang_dir),
            locale: locale.to_string(),
        }
    }

    /// `env.plugin_dir`이 있으면 그 아래 `lang/`을 자동으로 로드한다.
    /// 디렉터리가 없거나 plugin_dir이 미주입이면 빈 카탈로그.
    pub fn from_plugin_env(env: &PluginEnv) -> Self {
        let Some(dir) = env.plugin_dir.as_ref() else {
            return Self {
                strings: HashMap::new(),
                locale: env.locale.clone(),
            };
        };
        // TASTY_HOME belongs to this process, not necessarily the host. Only
        // the explicit parent root may supply user overrides to a plugin.
        let user_lang_dir = std::env::var_os("TASTY_PARENT_HOME")
            .filter(|root| !root.is_empty())
            .map(|root| std::path::PathBuf::from(root).join_local("lang"));
        Self::load_with_overrides(
            &dir.join_local("lang"),
            &env.locale,
            &env.plugin_id,
            user_lang_dir.as_deref(),
        )
    }

    /// 키 lookup. 미스 시 키 자체 반환.
    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings.get(key).map(|s| s.as_str()).unwrap_or(key)
    }

    /// 키 lookup + 인자 하나. 호스트와 같은 [`tasty_i18n::fill_args`] 규칙이다 — `{}` 는 첫 자리만,
    /// 번호 문자열이면 `{0}` 마다 채운다.
    pub fn t_fmt(&self, key: &str, arg: &str) -> String {
        tasty_i18n::fill_args(self.t(key), &[arg])
    }

    /// 키 lookup + 인자 여럿. `{}` 는 순서대로, `{0}` `{1}` … 은 번호로 채운다
    /// ([`tasty_i18n::fill_args`], 호스트 `t_args` 와 같은 구현).
    pub fn t_args(&self, key: &str, args: &[&str]) -> String {
        tasty_i18n::fill_args(self.t(key), args)
    }

    /// 수 `n` 에 맞는 템플릿(`<key>` 또는 en 단수 변형 `<key>_one`)을 채우지 않고 돌려준다.
    pub fn t_count_template<'a>(&'a self, key: &'a str, n: u64) -> &'a str {
        tasty_i18n::plural::pick(n, key, |k| self.strings.get(k).map(String::as_str))
    }

    /// 수 `n` 에 맞는 문자열(`<key>` 또는 en 단수 변형 `<key>_one`)을 골라 `args` 로 채운다.
    /// 호스트 [`tasty_i18n::t_count`] 와 같은 규칙이다.
    pub fn t_count(&self, key: &str, n: u64, args: &[&str]) -> String {
        tasty_i18n::fill_args(self.t_count_template(key, n), args)
    }

    /// 키 lookup + `{0}` 토큰 치환 (multi-arg 패턴이 필요할 때).
    pub fn t_replace(&self, key: &str, token: &str, value: &str) -> String {
        self.t(key).replace(token, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn loads_base_en_and_overlays_locale() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join_local("en.toml"),
            "[ns]\nhello = \"Hello\"\nbye = \"Bye\"\n",
        )
        .unwrap();
        fs::write(dir.path().join_local("ko.toml"), "[ns]\nhello = \"안녕\"\n").unwrap();
        let tr = Translator::load(dir.path(), "ko");
        assert_eq!(tr.t("ns.hello"), "안녕"); // ko가 overlay
        assert_eq!(tr.t("ns.bye"), "Bye"); // ko 미정의 → en fallback
        assert_eq!(tr.t("missing"), "missing"); // 키 미스
    }

    /// 플러그인 카탈로그도 호스트와 같은 번호 자리표시 규칙으로 채운다.
    #[test]
    fn args_fill_numbered_placeholders_like_the_host() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join_local("en.toml"),
            "[e]\nmoved = \"Moved {} of {}\"\nall = \"{0} and {0}\"\n",
        )
        .unwrap();
        fs::write(
            dir.path().join_local("ko.toml"),
            "[e]\nmoved = \"{1}개 중 {0}개 이동\"\n",
        )
        .unwrap();
        let en = Translator::load(dir.path(), "en");
        let ko = Translator::load(dir.path(), "ko");
        assert_eq!(en.t_args("e.moved", &["3", "5"]), "Moved 3 of 5");
        assert_eq!(ko.t_args("e.moved", &["3", "5"]), "5개 중 3개 이동");
        assert_eq!(en.t_fmt("e.all", "x"), "x and x");
        assert_eq!(
            ko.t_args("e.moved", &["3", "5"]),
            tasty_i18n::fill_args("{1}개 중 {0}개 이동", &["3", "5"])
        );
    }

    /// en 은 1에 단수 변형을 쓰고, 변형이 없는 ko 는 en 변형을 물려받지 않는다.
    #[test]
    fn count_picks_the_english_variant_only_for_one() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join_local("en.toml"),
            "[e]\nn = \"{} items\"\nn_one = \"{} item\"\n",
        )
        .unwrap();
        fs::write(dir.path().join_local("ko.toml"), "[e]\nn = \"{}개\"\n").unwrap();
        let en = Translator::load(dir.path(), "en");
        let ko = Translator::load(dir.path(), "ko");
        assert_eq!(en.t_count("e.n", 1, &["1"]), "1 item");
        assert_eq!(en.t_count("e.n", 2, &["2"]), "2 items");
        assert_eq!(ko.t_count("e.n", 1, &["1"]), "1개");
    }

    #[test]
    fn fmt_replaces_first_placeholder() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join_local("en.toml"),
            "[e]\nerr = \"Error: {}\"\n",
        )
        .unwrap();
        let tr = Translator::load(dir.path(), "en");
        assert_eq!(tr.t_fmt("e.err", "boom"), "Error: boom");
    }
}
