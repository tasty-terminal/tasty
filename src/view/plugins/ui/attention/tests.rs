use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;

fn entry(kind: AttentionKind) -> AttentionEntry {
    AttentionEntry {
        id: "com.example.log-tailer".into(),
        name: "Log tailer".into(),
        version: "0.1.4".into(),
        authors: vec!["example".into()],
        description: "Tails log files.".into(),
        homepage: "https://example.com/log-tailer".into(),
        builtin: false,
        kind,
        fingerprint: None,
        health_detail: Some(
            (0..40)
                .map(|i| format!("spawn failed: attempt {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        cause: None,
        unverified: None,
        manifest_sha256: String::new(),
        folder: None,
    }
}

fn reserved(folder: &str, id: &str) -> AttentionEntry {
    AttentionEntry {
        id: id.into(),
        name: folder.into(),
        version: String::new(),
        authors: Vec::new(),
        description: String::new(),
        homepage: String::new(),
        builtin: false,
        kind: AttentionKind::ReservedId,
        fingerprint: None,
        health_detail: None,
        cause: None,
        unverified: None,
        manifest_sha256: String::new(),
        folder: Some(std::path::PathBuf::from(format!("/plugins/{folder}"))),
    }
}

fn draw(entry: AttentionEntry) -> Vec<(String, egui::Rect)> {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    visible_text_rects(&draw_output(entry), screen)
}

fn draw_output(entry: AttentionEntry) -> egui::FullOutput {
    let snapshot = PluginsSnapshot {
        attention: vec![entry],
        ..Default::default()
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let ctx = egui::Context::default();
    let mut ui_state = PluginsUiState::default();
    let mut actions = Vec::new();
    let mut output = None;
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        output = Some(ctx.run(raw, |ctx| {
            draw_attention_tab(ctx, &snapshot, &mut ui_state, &mut actions);
        }));
    }
    output.expect("drawn")
}

/// Attention 의 액션 바도 Installed 처럼 본문 스크롤 밖 열 바닥에 붙어, 상세가 길어도 상태 문구와
/// 사유별 버튼이 창 안에 보인다. 정체 블록의 메타 줄은 `작성자 · id · homepage` 다.
#[test]
fn the_attention_bar_stays_inside_the_window_below_a_long_detail() {
    crate::i18n::init("en");
    let texts = draw(entry(AttentionKind::HealthError));
    let has = |label: &str| texts.iter().any(|(t, _)| t == label);
    for label in [
        t("plugins.attn_needs_review"),
        t("plugins.configure"),
        "example",
        "com.example.log-tailer",
        "example.com/log-tailer",
    ] {
        assert!(
            has(label),
            "{label:?} is not wholly visible inside the window"
        );
    }
}

/// 상세는 정체 블록 · 설명 · 사유 배너 · 사유 detail 을 `space-lg` 간격으로 쌓는다. 배너 안 글은
/// 테두리와 `space-md` 여백 안쪽에 있으므로 글 사이 거리에서 그 몫을 뺀다.
#[test]
fn the_attention_detail_stacks_its_blocks_a_large_space_apart() {
    crate::i18n::init("en");
    let th = theme::theme();
    let texts = draw(entry(AttentionKind::HealthError));
    // 목록 행에도 사유 문구가 있으므로 설명과 같은 열(상세 열)에서 시작하는 글자만 본다.
    let detail_x = texts
        .iter()
        .find(|(t, _)| t == "Tails log files.")
        .map(|(_, r)| r.min.x)
        .expect("description is drawn");
    let rect = |label: &str| {
        texts
            .iter()
            .find(|(t, r)| t.eq_ignore_ascii_case(label) && r.min.x >= detail_x - 0.5)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{label:?} is not drawn"))
    };
    let inset = th.border_width.value() + th.spacing_md.value();
    let lg = th.spacing_lg.value();
    let description = rect("Tails log files.");
    let title = rect(t("plugins.attn_health_label"));
    let blurb = rect(t("plugins.attn_health_blurb"));
    let header = rect(t("plugins.attn_error"));
    for (what, gap, want) in [
        (
            "description → banner",
            title.min.y - description.max.y,
            lg + inset,
        ),
        ("banner → detail", header.min.y - blurb.max.y, inset + lg),
    ] {
        assert!((gap - want).abs() < 0.5, "{what}: {gap} != {want}");
    }
}

/// 서명이 깨진 번들의 매니페스트 글은 보이지 않는다. 나머지 사유는 보인다.
#[test]
fn only_a_broken_signature_hides_the_manifest_text() {
    assert!(!AttentionKind::SignatureInvalid.shows_manifest_text());
    for kind in [AttentionKind::UnknownKey, AttentionKind::HealthError] {
        assert!(kind.shows_manifest_text(), "{kind:?}");
    }
}

/// 목록 행 끝의 severity 점과 액션 바의 점은 같은 status-dot-size 지름이다.
#[test]
fn every_severity_dot_is_status_dot_sized() {
    crate::i18n::init("en");
    let th = theme::theme();
    let color = egui::Color32::from(th.accent_warning());
    let out = draw_output(entry(AttentionKind::HealthError));
    fn walk(shape: &egui::Shape, color: egui::Color32, out: &mut Vec<f32>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, out)),
            egui::Shape::Circle(c) if c.fill == color => out.push(c.radius),
            _ => {}
        }
    }
    let mut radii = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, color, &mut radii);
    }
    assert_eq!(radii.len(), 2, "list row dot and action bar dot: {radii:?}");
    let want = th.status_dot_size.value() * 0.5;
    for r in radii {
        assert!((r - want).abs() < 0.01, "dot radius {r} != {want}");
    }
}

/// 서명이 깨진 사유는 설명과 homepage 를 숨기고 설명 자리에 숨김 안내를 둔다. 신뢰하지 않은 키는
/// 둘 다 보인다. 웹 주소가 아닌 homepage 는 Attention 메타 줄에 싣지 않는다.
#[test]
fn a_broken_signature_hides_the_description_and_homepage() {
    crate::i18n::init("en");
    let has = |texts: &[(String, egui::Rect)], label: &str| texts.iter().any(|(t, _)| t == label);
    let hidden = t("plugins.attn_desc_hidden");

    let broken = draw(entry(AttentionKind::SignatureInvalid));
    assert!(!has(&broken, t("plugins.attn_register_anyway")));
    let mut unsigned = entry(AttentionKind::SignatureInvalid);
    unsigned.unverified = Some("unsigned");
    assert!(has(&draw(unsigned), t("plugins.attn_register_anyway")));
    assert!(has(&broken, hidden), "{broken:?}");
    assert!(!has(&broken, "Tails log files."), "{broken:?}");
    assert!(!has(&broken, "example.com/log-tailer"), "{broken:?}");

    let unknown = draw(entry(AttentionKind::UnknownKey));
    assert!(!has(&unknown, hidden), "{unknown:?}");
    assert!(has(&unknown, "Tails log files."), "{unknown:?}");
    assert!(has(&unknown, "example.com/log-tailer"), "{unknown:?}");

    let mut plain = entry(AttentionKind::UnknownKey);
    plain.homepage = "file:///tmp/log-tailer".into();
    let plain = draw(plain);
    assert!(
        !plain.iter().any(|(t, _)| t.contains("/tmp/log-tailer")),
        "{plain:?}"
    );
}

/// 예약 id 사유는 danger 이고 매니페스트 글을 숨긴다.
#[test]
fn the_reserved_reason_is_danger_and_hides_manifest_text() {
    assert!(AttentionKind::ReservedId.is_danger());
    assert!(!AttentionKind::ReservedId.shows_manifest_text());
}

fn window_step(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(720.0, 480.0),
        )),
        events,
        ..Default::default()
    };
    let owner = ui_state.folder_chooser.key_owner(
        ctx,
        crate::adapters::ui::popup::window_keys::WindowFocusRecord::read(ctx),
    );
    // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
    crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
        .raw_pass_keys(ctx, owner, &mut raw.events);
    ctx.run(raw, |ctx| {
        crate::plugins_ui::draw_plugins_panel(ctx, snapshot, ui_state, actions);
    })
}

fn two_folders_snapshot() -> PluginsSnapshot {
    PluginsSnapshot {
        attention: vec![
            reserved("one", "com.tasty.same"),
            reserved("two", "com.tasty.same"),
        ],
        ..Default::default()
    }
}

fn attention_state() -> PluginsUiState {
    PluginsUiState {
        active_tab: super::super::PluginsTab::Attention,
        ..Default::default()
    }
}

/// 상세에는 폴더 이름 · id · 숨김 안내 · 배너 · Folder 절 · Remove 만 있다.
#[test]
fn the_reserved_detail_offers_only_remove() {
    crate::i18n::init("en");
    let texts = draw(reserved("com.tasty.agent-stream-plus", "com.tasty.fake"));
    let has = |label: &str| texts.iter().any(|(t, _)| t == label);
    for label in [
        "com.tasty.fake",
        t("plugins.attn_reserved_desc_hidden"),
        t("plugins.attn_not_registered"),
        t("plugins.attn_remove"),
        "/plugins/com.tasty.agent-stream-plus",
    ] {
        assert!(has(label), "{label:?}: {texts:?}");
    }
    for label in [
        t("plugins.attn_register_anyway"),
        t("plugins.configure"),
        t("plugins.open_folder"),
        t("plugins.attn_desc_hidden"),
    ] {
        assert!(!has(label), "{label:?}: {texts:?}");
    }
}

/// 같은 id 의 두 폴더를 각각 고를 수 있다.
#[test]
fn two_folders_with_one_id_are_selected_separately() {
    crate::i18n::init("en");
    let snapshot = two_folders_snapshot();
    let mut ui_state = attention_state();
    ui_state.attention_selected = Some(snapshot.attention[1].key());
    let ctx = egui::Context::default();
    let mut actions = Vec::new();
    for _ in 0..2 {
        drop(window_step(
            &ctx,
            &snapshot,
            &mut ui_state,
            &mut actions,
            Vec::new(),
        ));
    }
    assert_eq!(
        ui_state.attention_selected,
        Some(snapshot.attention[1].key())
    );
    assert_ne!(snapshot.attention[0].key(), snapshot.attention[1].key());
}

fn escape() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 왼쪽 목록의 `index` 행을 누르는 이벤트. 행 높이와 시작 위치는 공용 상수에서 가져온다.
fn click_row_events(ctx: &egui::Context, index: usize) -> Vec<egui::Event> {
    let th = theme::theme();
    let top = ctx.available_rect().top() + th.spacing_sm.value();
    let row = PLUGIN_LIST_ROW_HEIGHT.value() + th.plugins_list_row_gap().value();
    let at = egui::pos2(
        th.spacing_lg.value() * 2.0,
        top + row * index as f32 + th.spacing_lg.value(),
    );
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// 지우는 중에는 Esc 를 소비하지 않고 다른 행을 눌러도 선택과 진행 상태가 그대로다.
#[test]
fn esc_and_selection_are_ignored_while_removing() {
    crate::i18n::init("en");
    let snapshot = two_folders_snapshot();
    let first = snapshot.attention[0].folder.clone();
    let mut ui_state = attention_state();
    ui_state.attention_selected = Some(snapshot.attention[0].key());
    ui_state.confirm_remove_folder = first.clone();
    ui_state.removing_folder = first.clone();
    let ctx = egui::Context::default();
    let mut actions = Vec::new();
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));

    let mut left = false;
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(720.0, 480.0),
        )),
        events: vec![escape()],
        ..Default::default()
    };
    let owner = ui_state.folder_chooser.key_owner(
        &ctx,
        crate::adapters::ui::popup::window_keys::WindowFocusRecord::read(&ctx),
    );
    // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
    crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
        .raw_pass_keys(&ctx, owner, &mut raw.events);
    drop(ctx.run(raw, |ctx| {
        crate::plugins_ui::draw_plugins_panel(ctx, &snapshot, &mut ui_state, &mut actions);
        left = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    }));
    assert!(left, "Esc must stay unconsumed while removing");
    assert_eq!(ui_state.confirm_remove_folder, first);

    let events = click_row_events(&ctx, 1);
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        events,
    ));
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));
    assert_eq!(
        ui_state.attention_selected,
        Some(snapshot.attention[0].key())
    );
    assert_eq!(ui_state.removing_folder, first);
    assert!(actions.is_empty(), "{actions:?}");
}

/// 지우기 전에는 Esc 와 다른 행 선택이 확인을 닫는다.
#[test]
fn esc_and_a_new_selection_cancel_the_confirm() {
    crate::i18n::init("en");
    let snapshot = two_folders_snapshot();
    let first = snapshot.attention[0].folder.clone();
    let ctx = egui::Context::default();
    let mut actions = Vec::new();

    let mut ui_state = attention_state();
    ui_state.attention_selected = Some(snapshot.attention[0].key());
    ui_state.confirm_remove_folder = first.clone();
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        vec![escape()],
    ));
    assert_eq!(ui_state.confirm_remove_folder, None);

    ui_state.confirm_remove_folder = first;
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));
    let events = click_row_events(&ctx, 1);
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        events,
    ));
    drop(window_step(
        &ctx,
        &snapshot,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));
    assert_eq!(ui_state.confirm_remove_folder, None);
    assert_eq!(
        ui_state.attention_selected,
        Some(snapshot.attention[1].key())
    );
}

/// 제거로 행이 빠지면 선택이 첫 항목으로 옮겨 가고 제거 상태도 지워진다.
#[test]
fn a_removed_row_clears_the_removing_state() {
    crate::i18n::init("en");
    let before = two_folders_snapshot();
    let first = before.attention[0].folder.clone();
    let mut ui_state = attention_state();
    ui_state.attention_selected = Some(before.attention[0].key());
    ui_state.confirm_remove_folder = first.clone();
    ui_state.removing_folder = first;
    let after = PluginsSnapshot {
        attention: vec![before.attention[1].clone()],
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let mut actions = Vec::new();
    drop(window_step(
        &ctx,
        &after,
        &mut ui_state,
        &mut actions,
        Vec::new(),
    ));
    assert_eq!(ui_state.removing_folder, None);
    assert_eq!(ui_state.confirm_remove_folder, None);
    assert_eq!(ui_state.attention_selected, Some(after.attention[0].key()));
}

/// 실패로 끝나면 바가 평소로 돌아간다.
#[test]
fn finishing_a_removal_returns_the_bar_to_rest() {
    let mut ui_state = attention_state();
    let dir = Some(std::path::PathBuf::from("/plugins/one"));
    ui_state.confirm_remove_folder = dir.clone();
    ui_state.removing_folder = dir;
    ui_state.cancel_remove_confirm();
    assert!(ui_state.confirm_remove_folder.is_some(), "no cancel path");
    ui_state.finish_remove_reserved();
    assert_eq!(ui_state.confirm_remove_folder, None);
    assert_eq!(ui_state.removing_folder, None);
}

/// 글자 도형마다 (글, 첫 구간 색) 을 모은다.
fn text_colors(out: &egui::FullOutput) -> Vec<(String, egui::Color32)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Color32)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => {
                let color = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map_or(t.fallback_color, |s| s.format.color);
                out.push((t.galley.text().to_owned(), color));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut found);
    }
    found
}

/// 실행 오류 상세는 로그 경로를 Folder 와 같은 muted mono 로 보인다. 오류 색 상자로 감싸지 않는다.
#[test]
fn a_runtime_error_shows_the_log_path_in_muted_mono() {
    crate::i18n::init("en");
    let th = theme::theme();
    let mut health = entry(AttentionKind::HealthError);
    let path = "/home/u/.tasty/plugins-logs/com.example.log-tailer.log";
    health.health_detail = Some(path.into());
    let colors = text_colors(&draw_output(health));
    let (_, ink) = colors
        .iter()
        .find(|(t, _)| t == path)
        .unwrap_or_else(|| panic!("log path is not drawn: {colors:?}"));
    assert_eq!(*ink, egui::Color32::from(th.text_muted()));
}

/// 사유 색으로 쓰는 글자(실행 오류 배너 제목, 상태 문구)는 사유마다 raised 잉크다. 점은 그대로 accent 색이다.
/// 예약 id 배너는 서명 오류와 같은 신뢰 상자라 제목이 text-primary 이고, 선택된 목록 라벨은
/// text-on-active 라서 예약 id 는 상태 문구만 본다.
#[test]
fn every_reason_text_uses_the_raised_ink() {
    crate::i18n::init("en");
    let th = theme::theme();
    for (kind, keys, ink) in [
        (
            AttentionKind::HealthError,
            &["plugins.attn_health_label", "plugins.attn_needs_review"][..],
            egui::Color32::from(th.accent_warning_raised()),
        ),
        (
            AttentionKind::ReservedId,
            &["plugins.attn_not_registered"][..],
            egui::Color32::from(th.accent_danger_raised()),
        ),
    ] {
        let e = if kind == AttentionKind::ReservedId {
            reserved("com.tasty.fake", "com.tasty.fake")
        } else {
            entry(kind)
        };
        let colors = text_colors(&draw_output(e));
        for &key in keys {
            let want = t(key);
            assert!(
                colors.iter().any(|(t, c)| t == want && *c == ink),
                "{kind:?} {key}: {colors:?}"
            );
        }
    }
}

fn latte() -> theme::Theme {
    let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
    let (partial, is_light) = file.to_partial();
    let mut colors = tasty_themes::mocha_fallback_colors();
    colors.apply_partial(&partial);
    theme::Theme::with_colors(colors, is_light.unwrap_or(true))
}

/// Mocha 는 raised 와 plain accent 가 같은 값이라 화면 시험으로는 둘을 가르지 못한다. 두 값이 갈리는
/// Latte 에서 글자 잉크는 raised, 점·선택 가장자리 색은 plain 인지 본다.
#[test]
fn reason_ink_is_raised_and_the_dot_stays_plain_where_latte_separates_them() {
    let th = latte();
    for (kind, raised, plain) in [
        (
            AttentionKind::HealthError,
            egui::Color32::from(th.accent_warning_raised()),
            egui::Color32::from(th.accent_warning()),
        ),
        (
            AttentionKind::ReservedId,
            egui::Color32::from(th.accent_danger_raised()),
            egui::Color32::from(th.accent_danger()),
        ),
    ] {
        assert_ne!(raised, plain, "{kind:?}: Latte must separate the two inks");
        assert_eq!(sev_ink(&th, kind), raised, "{kind:?} text ink");
        assert_eq!(sev_color(&th, kind), plain, "{kind:?} dot colour");
    }
}

/// 목록 패널은 첫 행 위에 `spacing_sm` 만 둔다(정본 목록 상자 위 여백 space-sm). 선택된 첫 행의
/// surface-active 채움이 그 자리에서 시작한다.
#[test]
fn the_attention_list_starts_space_sm_below_the_panel_top() {
    crate::i18n::init("en");
    let th = theme::theme();
    let out = draw_output(entry(AttentionKind::HealthError));
    let active = th.surface_active().to_egui();
    let list_w = th.plugins_attention_list_width().value();
    fn walk(shape: &egui::Shape, fill: egui::Color32, list_w: f32, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, fill, list_w, out)),
            egui::Shape::Rect(r) if r.fill == fill && r.rect.right() <= list_w => out.push(r.rect),
            _ => {}
        }
    }
    let mut rows = Vec::new();
    for clipped in &out.shapes {
        walk(&clipped.shape, active, list_w, &mut rows);
    }
    let row = rows.first().copied().expect("선택된 목록 행 채움이 없다");
    assert!(
        (row.top() - th.spacing_sm.value()).abs() < 0.5,
        "목록 첫 행 {row:?} 의 위가 패널 위에서 spacing_sm 이 아니다"
    );
}

#[test]
fn recovery_offers_two_actions_and_escape_cancels_only_the_confirmation() {
    use tasty_host_plugin::install_approval::record::Problem;
    for reason in [Problem::Missing, Problem::Changed, Problem::Damaged] {
        let item = entry(AttentionKind::ApprovalRequired(reason));
        let text = draw(item.clone());
        for label in [
            reason_text(item.kind).0,
            "plugins.attn_approve_files",
            "plugins.attn_reinstall_pick",
        ] {
            assert!(
                text.iter().any(|(line, _)| line == t(label)),
                "{label}: {text:?}"
            );
        }
        let mut state = attention_state();
        state.attention_selected = Some(item.key());
        state.approve_current = Some((item.id.clone(), item.manifest_sha256.clone()));
        let mut snapshot = two_folders_snapshot();
        snapshot.attention = vec![item];
        let mut actions = Vec::new();
        let ctx = egui::Context::default();
        window_step(&ctx, &snapshot, &mut state, &mut actions, vec![]);
        window_step(&ctx, &snapshot, &mut state, &mut actions, vec![escape()]);
        assert!(state.approve_current.is_none());
        assert!(actions.is_empty());
    }
}

/// 이 창에서 인증에 성공한 뒤에는 시스템 확인을 안내하지 않는다. 버튼 자리는 그대로다.
#[test]
fn an_approved_window_does_not_announce_a_system_confirmation() {
    use tasty_host_plugin::install_approval::{AuthResult, Operation, Origin, Request, record};
    crate::i18n::init("en");
    let snapshot = PluginsSnapshot {
        attention: vec![entry(AttentionKind::ApprovalRequired(
            record::Problem::Missing,
        ))],
        ..Default::default()
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut state = attention_state();
    let shown = |state: &mut PluginsUiState| {
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                draw_attention_tab(ctx, &snapshot, state, &mut Vec::new());
            });
            texts = visible_text_rects(&out, screen);
        }
        texts
    };
    let find = |texts: &[(String, egui::Rect)], key: &str| {
        texts
            .iter()
            .find(|(text, _)| text == t(key))
            .map(|(_, r)| *r)
    };

    let before = shown(&mut state);
    assert!(find(&before, "plugins.attn_recover_note").is_some());
    state.add_in_flight = true;
    let waiting = shown(&mut state);
    assert!(find(&waiting, "plugin_auth.waiting").is_some());
    state.add_in_flight = false;

    let request = Request::new(
        Operation::Install,
        Origin::Host,
        [("a".into(), "1".into())].into(),
    );
    state
        .os_auth
        .grant()
        .authorize(request, |r| r.finish(AuthResult::Approved));
    let after = shown(&mut state);
    assert!(find(&after, "plugins.attn_recover_note").is_none());
    let button = find(&before, "plugins.attn_approve_files");
    assert!(button.is_some());
    assert_eq!(find(&after, "plugins.attn_approve_files"), button);
    state.add_in_flight = true;
    let installing = shown(&mut state);
    assert!(find(&installing, "plugin_auth.installing").is_some());
    assert!(find(&installing, "plugin_auth.waiting").is_none());
}
