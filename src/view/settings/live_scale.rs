//! Appearance › Display의 UI 배율은 Save를 기다리지 않고 고르는 즉시 적용한다. 다른 항목은 초안에 남는다.
//! 렌더 중에는 전역 Theme를 설치할 수 없으므로 App이 프레임 뒤에 초안에서 고른 값을 읽어 적용한다.

use crate::settings::Settings;

/// 초안의 배율이 열 때 값과 다르면 아직 적용하지 않은 선택이다. 적용이 끝나면 [`settle`]이 둘을 맞춘다.
pub(super) fn picked(opened: &Settings, draft: &Settings) -> Option<String> {
    (opened.appearance.ui_scale != draft.appearance.ui_scale)
        .then(|| draft.appearance.ui_scale.clone())
}

/// 지금 적용된 설정에서 배율만 바꾼 값. 창의 다른 초안은 들어가지 않는다.
pub(crate) fn with_scale(current: &Settings, scale: String) -> Settings {
    let mut next = current.clone();
    next.appearance.ui_scale = scale;
    next
}

/// 적용된 배율을 열 때 값과 초안에 함께 적는다. 둘이 같아야 Save의 병합이 배율을 창의 편집으로 보지 않는다.
pub(super) fn settle(opened: &mut Settings, edited: &mut Settings, applied: &str) {
    opened.appearance.ui_scale = applied.to_string();
    edited.appearance.ui_scale = applied.to_string();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_settings::merge::merge_settings_edit;

    /// 배율을 고르기 전에 다른 항목을 고친 창: (열 때 값, 초안).
    fn edited_window() -> (Settings, Settings) {
        let opened = Settings::default();
        let mut edited = opened.clone();
        edited.appearance.ligatures = !opened.appearance.ligatures;
        (opened, edited)
    }

    #[test]
    fn only_the_scale_leaves_the_draft() {
        let (opened, edited) = edited_window();
        assert_eq!(picked(&opened, &edited), None, "other edits wait for Save");

        let mut after = edited;
        after.appearance.ui_scale = "large".into();
        let scale = picked(&opened, &after).expect("the pick is reported");
        let next = with_scale(&opened, scale);
        assert_eq!(next.appearance.ui_scale, "large");
        assert_eq!(next.appearance.ligatures, opened.appearance.ligatures);
    }

    #[test]
    fn a_later_save_keeps_the_applied_scale_and_the_other_edits() {
        let (mut opened, mut edited) = edited_window();
        let current = with_scale(&opened, "large".into());
        settle(&mut opened, &mut edited, "large");
        assert_eq!(picked(&opened, &edited), None);

        let saved = merge_settings_edit(&opened, &edited, &current);
        assert!(saved.conflicts.is_empty(), "{:?}", saved.conflicts);
        assert_eq!(saved.settings.appearance.ui_scale, "large");
        assert_eq!(
            saved.settings.appearance.ligatures,
            edited.appearance.ligatures
        );
    }

    /// 배율을 고른 뒤 다른 경로가 배율을 바꿨으면 Save가 그 값을 되돌리지 않는다.
    #[test]
    fn a_later_save_does_not_restore_an_older_pick() {
        let (mut opened, mut edited) = edited_window();
        settle(&mut opened, &mut edited, "large");
        let current = with_scale(&opened, "small".into());
        let saved = merge_settings_edit(&opened, &edited, &current);
        assert_eq!(saved.settings.appearance.ui_scale, "small");
    }
}
