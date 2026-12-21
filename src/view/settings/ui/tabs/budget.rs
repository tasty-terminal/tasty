//! Misc › Resource budget — 장비 예산과 세션 종류별 사용량 값. 저장소는 `AgentSettings` 의 `budget_*` 다.
//!
//! 칸은 CLI(`tasty agent budget-set`)가 받는 글자를 그대로 받는다. 예산은 내림, 세션 사용량은 올림으로
//! 읽는다(IPC `agent.budget_set` 과 같다). 빈 칸도 값이다: 예산은 제한 없음, 세션 사용량은 0 이다.
//! 입력 중에는 보정하지 않고 blur·Enter 에서 확정한다. 상한을 넘는 값은 상한으로 맞추고, 읽을 수 없는
//! 글자는 마지막 값으로 되돌린다. 잰 값은 읽기 전용이고 칸을 채우지 않는다.

use tasty_agent::budget::units::{
    FieldRead, MAX_CPU_MILLIS, MAX_MEMORY_MIB, Rounding, format_cpu, format_memory, parse_cpu,
    parse_memory, read_field,
};
use tasty_settings::SessionBudget;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    BudgetFieldCopy, BudgetFieldRead, BudgetMeasured, SettingsRow, budget_field,
    budget_section_caption, settings_apply_note, settings_label_column, vspace, warning_callout,
};

use super::remote_transfer::row_separator;
use crate::adapters::ui::chrome::icons;
use crate::i18n::{t, t_fmt};
use crate::settings::Settings;

/// 설정 창이 열릴 때 App 이 넣는, 이 장비와 실행 중인 세션에서 잰 값.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BudgetFacts {
    /// 논리 코어 수. 잴 수 없으면 없다.
    pub cores: Option<usize>,
    /// 전체 메모리(MiB). 잴 수 없으면 없다.
    pub memory_mib: Option<u64>,
    /// 세션 종류(provider namespace)마다 잰 평균.
    pub averages: std::collections::BTreeMap<String, SessionAverage>,
    /// 이 장비의 다른 Tasty 인스턴스가 예산을 설정해 돌고 있다.
    pub other_instance: bool,
}

/// 한 종류의 세션에서 잰 평균. 잰 적이 없는 축은 없다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionAverage {
    pub cpu_millis: Option<u32>,
    pub memory_mib: Option<u32>,
}

/// 사용량 값을 적는 세션 종류. 설정 키는 provider namespace 다.
const SESSIONS: [(&str, &str); 2] = [
    ("claude", "settings.budget.claude_session"),
    ("codex", "settings.budget.codex_session"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Cpu,
    Memory,
}

impl Axis {
    fn read(self, text: &str, rounding: Rounding) -> FieldRead {
        match self {
            Axis::Cpu => read_field(text, parse_cpu, rounding),
            Axis::Memory => read_field(text, parse_memory, rounding),
        }
    }

    fn max(self) -> u32 {
        match self {
            Axis::Cpu => MAX_CPU_MILLIS,
            Axis::Memory => MAX_MEMORY_MIB,
        }
    }

    /// 저장 값의 표기. 확정한 칸은 이 표기로 돌아온다.
    fn format(self, value: u32) -> String {
        match self {
            Axis::Cpu => format_cpu(value),
            Axis::Memory => format_memory(value),
        }
    }

    /// 범위 줄에 적는 상한.
    fn max_text(self) -> String {
        match self {
            Axis::Cpu => format!("{MAX_CPU_MILLIS}m"),
            Axis::Memory => format!("{MAX_MEMORY_MIB}Mi"),
        }
    }
}

/// 칸의 글자가 어떤 줄을 만드는지. 그리기와 확정이 같은 읽기를 쓴다.
fn look(axis: Axis, text: &str, rounding: Rounding) -> BudgetFieldRead {
    match axis.read(text, rounding) {
        FieldRead::Empty => BudgetFieldRead::Empty,
        FieldRead::Unreadable => BudgetFieldRead::Unreadable,
        FieldRead::Value(v) => BudgetFieldRead::Value { zero: v == 0 },
        FieldRead::Above => BudgetFieldRead::Above {
            note: crate::i18n::t_args(
                "settings.number.range_at_most",
                &[&axis.max_text(), &axis.format(axis.max())],
            ),
        },
    }
}

/// 확정했을 때 저장할 값. `None` 은 저장하지 않음(읽을 수 없는 글자), `Some(None)` 은 빈 값이다.
fn settle(axis: Axis, text: &str, rounding: Rounding) -> Option<Option<u32>> {
    match axis.read(text, rounding) {
        FieldRead::Empty => Some(None),
        FieldRead::Unreadable => None,
        FieldRead::Value(v) => Some(Some(v)),
        FieldRead::Above => Some(Some(axis.max())),
    }
}

/// 칸 하나. `stored` 가 `None` 이면 빈 칸이다. 확정으로 값이 바뀐 프레임에만 새 값을 돌려준다.
fn field(
    ui: &mut egui::Ui,
    th: &Theme,
    id: &str,
    (axis, rounding): (Axis, Rounding),
    stored: Option<u32>,
    copy: &BudgetFieldCopy<'_>,
) -> Option<Option<u32>> {
    let shown = stored.map(|v| axis.format(v)).unwrap_or_default();
    // 프레임 간 유지되는 편집 버퍼. 포커스가 없는 동안에는 저장 값의 표기로 되돌린다.
    let buf_id = egui::Id::unique(("settings_budget_buf", ui.scope_id(), id));
    let mut buf = ui
        .data_mut(|d| d.get_temp::<String>(buf_id))
        .unwrap_or_else(|| shown.clone());
    let read = look(axis, &buf, rounding);
    let resp = budget_field(ui, th, &mut buf, &read, copy);
    let mut changed = None;
    if resp.lost_focus() && buf != shown {
        if let Some(next) = settle(axis, &buf, rounding).filter(|next| *next != stored) {
            changed = Some(next);
            buf = next.map(|v| axis.format(v)).unwrap_or_default();
        } else {
            buf = shown;
        }
    } else if !ui.memory(|m| m.has_focus(resp.id)) && buf != shown {
        // Response::has_focus는 OS 창 포커스도 본다. 다른 창으로 옮겨 간 것만으로는 치던 글자를 버리지 않는다.
        buf = shown;
    }
    ui.data_mut(|d| d.insert_temp(buf_id, buf));
    changed
}

/// 전체 메모리나 평균 메모리의 표기 — GiB 소수 한 자리, 1 GiB 미만은 MiB.
fn memory_text(mib: u64) -> String {
    if mib >= 1024 {
        format!("{:.1} GiB", mib as f64 / 1024.0)
    } else {
        format!("{mib} MiB")
    }
}

fn head(ui: &mut egui::Ui, th: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(th.font_size_micro.value())
            .family(tasty_ui_widgets::label_font_family())
            .color(th.text_muted()),
    );
}

pub fn draw_budget_tab(ui: &mut egui::Ui, settings: &mut Settings, facts: &BudgetFacts) {
    let th = crate::theme::theme();
    vspace(ui, th.spacing_sm);
    ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();

    settings_apply_note(ui, &th, t("settings.budget.lower_note"));
    if facts.other_instance {
        ui.scope(|ui| {
            ui.set_max_width(th.measure_md.value().min(ui.available_width()));
            warning_callout(
                ui,
                &th,
                t("settings.budget.other_instance"),
                &|ui, rect, c| {
                    icons::ALERT_TRIANGLE
                        .image(rect.height(), c)
                        .paint_at(ui, rect);
                },
            );
        });
    }
    vspace(ui, th.spacing_xl - th.settings_row_gap());

    machine_section(ui, &th, settings, facts);
    vspace(ui, th.spacing_xl - th.settings_row_gap());
    sessions_section(ui, &th, settings, facts);
}

/// 장비 예산 칸의 문구. 빈 칸은 제한 없음이고, 0 으로 저장되는 값에 경고가 붙는다.
fn machine_copy(measured: &Option<String>) -> BudgetFieldCopy<'_> {
    BudgetFieldCopy {
        empty_word: t("settings.performance.no_limit"),
        measured_lead: Some(t("settings.budget.measured")),
        measured: measured.as_deref().map_or(
            BudgetMeasured::None(t("settings.budget.unmeasurable")),
            BudgetMeasured::Value,
        ),
        zero_warning: Some(t("settings.budget.rounds_to_zero")),
    }
}

/// 세션 사용량 칸의 문구. 빈 칸은 0 이고, 잰 평균이 없으면 머리말 없이 그 사실만 적는다.
fn session_copy(measured: &Option<String>) -> BudgetFieldCopy<'_> {
    BudgetFieldCopy {
        empty_word: t("settings.budget.unset"),
        measured_lead: measured.as_ref().map(|_| t("settings.budget.average")),
        measured: measured.as_deref().map_or(
            BudgetMeasured::None(t("settings.budget.average_none")),
            BudgetMeasured::Value,
        ),
        zero_warning: None,
    }
}

fn machine_section(ui: &mut egui::Ui, th: &Theme, settings: &mut Settings, facts: &BudgetFacts) {
    head(ui, th, t("settings.budget.machine_section"));
    let rows = [
        SettingsRow::new(t("settings.budget.cpu")).caption(t("settings.budget.cpu_desc")),
        SettingsRow::new(t("settings.budget.memory")).caption(t("settings.budget.memory_desc")),
    ];
    let col = settings_label_column(ui, th, &rows);
    let [cpu_row, memory_row] = rows;
    let cores = facts
        .cores
        .map(|n| t_fmt("settings.budget.measured_cores", &n.to_string()));
    let total = facts
        .memory_mib
        .map(|mib| t_fmt("settings.budget.measured_memory", &memory_text(mib)));
    let copy = machine_copy;
    let agent = &mut settings.agent;
    let (cpu_copy, memory_copy) = (copy(&cores), copy(&total));
    cpu_row.show(ui, th, col, |ui| {
        let axis = (Axis::Cpu, Rounding::Down);
        if let Some(v) = field(
            ui,
            th,
            "budget_cpu",
            axis,
            agent.budget_cpu_millicores,
            &cpu_copy,
        ) {
            agent.budget_cpu_millicores = v;
        }
    });
    row_separator(ui, th);
    memory_row.show(ui, th, col, |ui| {
        let axis = (Axis::Memory, Rounding::Down);
        if let Some(v) = field(
            ui,
            th,
            "budget_memory",
            axis,
            agent.budget_memory_mib,
            &memory_copy,
        ) {
            agent.budget_memory_mib = v;
        }
    });
}

fn sessions_section(ui: &mut egui::Ui, th: &Theme, settings: &mut Settings, facts: &BudgetFacts) {
    head(ui, th, t("settings.budget.sessions_section"));
    budget_section_caption(
        ui,
        th,
        &format!(
            "{} {}",
            t("settings.budget.sessions_desc"),
            t("settings.budget.sessions_apply")
        ),
    );
    let rows = [
        SettingsRow::new(t("settings.budget.cpu")),
        SettingsRow::new(t("settings.budget.memory")),
    ];
    let col = settings_label_column(ui, th, &rows);
    for (i, (kind, title)) in SESSIONS.into_iter().enumerate() {
        if i > 0 {
            row_separator(ui, th);
        }
        ui.label(
            egui::RichText::new(t(title))
                .size(th.font_size_body.value())
                .color(th.text_primary()),
        );
        let average = facts.averages.get(kind).copied().unwrap_or_default();
        let stored = settings
            .agent
            .budget_sessions
            .get(kind)
            .copied()
            .unwrap_or_default();
        let mut next = stored;
        ui.push_id(("settings_budget_session", kind), |ui| {
            session_rows(ui, th, col, (kind, average), &mut next);
        });
        if next != stored {
            // 두 축이 모두 0 이면 그 종류를 지운다(`budget-set --session` 과 같다).
            if next.is_zero() {
                settings.agent.budget_sessions.remove(kind);
            } else {
                settings
                    .agent
                    .budget_sessions
                    .insert(kind.to_string(), next);
            }
        }
    }
}

/// 세션 종류 하나의 CPU·메모리 행. 0 은 빈 칸으로 보인다(빈 값이 0 이다).
fn session_rows(
    ui: &mut egui::Ui,
    th: &Theme,
    col: LogicalPx,
    (kind, average): (&str, SessionAverage),
    amount: &mut SessionBudget,
) {
    let cpu = average.cpu_millis.map(format_cpu);
    let memory = average.memory_mib.map(|mib| memory_text(u64::from(mib)));
    let copy = session_copy;
    let (cpu_copy, memory_copy) = (copy(&cpu), copy(&memory));
    let stored = |v: u32| (v != 0).then_some(v);
    SettingsRow::new(t("settings.budget.cpu")).show(ui, th, col, |ui| {
        let (id, axis) = (format!("budget_{kind}_cpu"), (Axis::Cpu, Rounding::Up));
        if let Some(v) = field(ui, th, &id, axis, stored(amount.cpu_millicores), &cpu_copy) {
            amount.cpu_millicores = v.unwrap_or(0);
        }
    });
    SettingsRow::new(t("settings.budget.memory")).show(ui, th, col, |ui| {
        let (id, axis) = (
            format!("budget_{kind}_memory"),
            (Axis::Memory, Rounding::Up),
        );
        if let Some(v) = field(ui, th, &id, axis, stored(amount.memory_mib), &memory_copy) {
            amount.memory_mib = v.unwrap_or(0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 상한을 넘는 값은 상한으로 저장되고, 읽을 수 없는 글자는 저장되지 않으며, 빈 칸은 빈 값이다.
    #[test]
    fn commit_clamps_over_the_cap_and_keeps_the_last_value_for_unreadable_text() {
        let down = Rounding::Down;
        assert_eq!(settle(Axis::Cpu, "2000", down), Some(Some(MAX_CPU_MILLIS)));
        assert_eq!(settle(Axis::Cpu, "1500m", down), Some(Some(1500)));
        assert_eq!(settle(Axis::Cpu, "4 cores", down), None);
        assert_eq!(settle(Axis::Cpu, " ", down), Some(None));
        assert_eq!(
            settle(Axis::Memory, "4294967296Mi", down),
            Some(Some(MAX_MEMORY_MIB))
        );
        assert_eq!(settle(Axis::Memory, "512Ki", down), Some(Some(0)));
        assert_eq!(settle(Axis::Memory, "512Ki", Rounding::Up), Some(Some(1)));
    }

    /// 범위 줄은 상한과 저장될 표기를 적고, 0 으로 저장되는 값은 경고 대상이다.
    #[test]
    fn the_lines_under_a_field_follow_what_commit_would_save() {
        assert_eq!(
            look(Axis::Cpu, "2000", Rounding::Down),
            BudgetFieldRead::Above {
                note: "At most 1000000m. Value to save: 1000.".into()
            }
        );
        assert_eq!(
            look(Axis::Memory, "9999999999Gi", Rounding::Down),
            BudgetFieldRead::Above {
                note: "At most 4294967295Mi. Value to save: 4294967295Mi.".into()
            }
        );
        assert_eq!(
            look(Axis::Memory, "512Ki", Rounding::Down),
            BudgetFieldRead::Value { zero: true }
        );
        assert_eq!(
            look(Axis::Memory, "48Gi", Rounding::Down),
            BudgetFieldRead::Value { zero: false }
        );
        assert_eq!(look(Axis::Cpu, "", Rounding::Down), BudgetFieldRead::Empty);
        assert_eq!(
            look(Axis::Cpu, "four", Rounding::Down),
            BudgetFieldRead::Unreadable
        );
    }

    #[test]
    fn measured_memory_reads_in_gib_with_one_decimal() {
        assert_eq!(memory_text(64_205), "62.7 GiB");
        assert_eq!(memory_text(1229), "1.2 GiB");
        assert_eq!(memory_text(512), "512 MiB");
    }
}

/// 칸에 글자를 치고 Enter·blur 로 확정하는 경로. 창 없이 egui 패스를 직접 돌린다.
#[cfg(test)]
mod commit_tests {
    use super::*;

    const SCREEN: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::pos2(600.0, 300.0),
    };
    /// 칸 안의 한 점. 칸은 패널 왼쪽 위에서 시작하고 폭의 하한이 `number-field-min-width` 다.
    const IN_FIELD: egui::Pos2 = egui::pos2(40.0, 22.0);
    const OUTSIDE: egui::Pos2 = egui::pos2(500.0, 250.0);

    struct Page {
        ctx: egui::Context,
        theme: Theme,
        axis: (Axis, Rounding),
        stored: Option<u32>,
    }

    impl Page {
        fn new(axis: Axis, stored: Option<u32>) -> Self {
            crate::i18n::init("en");
            Self {
                ctx: tasty_egui_theme::new_context(),
                theme: tasty_themes::mocha_fallback(),
                axis: (axis, Rounding::Down),
                stored,
            }
        }

        fn pass(&mut self, events: Vec<egui::Event>) {
            self.pass_in_window(events, true);
        }

        /// 패스 하나를 그리고 그린 글자를 돌려준다. `focused`는 OS 창 포커스다.
        fn pass_in_window(&mut self, events: Vec<egui::Event>, focused: bool) -> Vec<String> {
            let Self {
                ctx,
                theme,
                axis,
                stored,
            } = self;
            let input = egui::RawInput {
                screen_rect: Some(SCREEN),
                focused,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let none = None;
                        let copy = machine_copy(&none);
                        if let Some(next) = field(ui, theme, "probe", *axis, *stored, &copy) {
                            *stored = next;
                        }
                    })
                });
            });
            out.textures_delta.clear();
            crate::view::plugins::ui::text_probe::visible_text_rects(&out, SCREEN)
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        }

        fn click(&mut self, at: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.pass(vec![egui::Event::PointerMoved(at)]);
            self.pass(vec![button(true)]);
            self.pass(vec![button(false)]);
        }

        fn type_text(&mut self, text: &str) {
            self.pass(vec![egui::Event::Text(text.to_string())]);
        }

        fn enter(&mut self) {
            self.pass(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.pass(Vec::new());
        }
    }

    #[test]
    fn enter_saves_the_typed_value_and_clamps_one_over_the_cap() {
        let mut page = Page::new(Axis::Cpu, None);
        page.pass(Vec::new());
        page.click(IN_FIELD);
        page.type_text("1500m");
        assert_eq!(page.stored, None, "typing alone saves nothing");
        page.enter();
        assert_eq!(page.stored, Some(1500));

        let mut page = Page::new(Axis::Cpu, None);
        page.pass(Vec::new());
        page.click(IN_FIELD);
        page.type_text("2000");
        page.enter();
        assert_eq!(page.stored, Some(MAX_CPU_MILLIS));
    }

    /// 글자를 친 채 다른 OS 창에 다녀와도 글자가 남고 Enter 로 들어간다.
    #[test]
    fn losing_window_focus_keeps_the_typed_text() {
        let mut page = Page::new(Axis::Memory, None);
        page.pass(Vec::new());
        page.click(IN_FIELD);
        page.type_text("48Gi");
        for focused in [false, false, true] {
            let events = vec![egui::Event::WindowFocused(focused)];
            let texts = page.pass_in_window(events, focused);
            assert!(texts.iter().any(|text| text == "48Gi"), "{texts:?}");
            assert_eq!(page.stored, None);
        }
        page.enter();
        assert_eq!(page.stored, Some(48 * 1024));
    }

    #[test]
    fn leaving_the_field_saves_and_unreadable_text_keeps_the_last_value() {
        let mut page = Page::new(Axis::Memory, None);
        page.pass(Vec::new());
        page.click(IN_FIELD);
        page.type_text("48Gi");
        page.click(OUTSIDE);
        page.pass(Vec::new());
        assert_eq!(page.stored, Some(48 * 1024));

        let mut page = Page::new(Axis::Memory, Some(2048));
        page.pass(Vec::new());
        page.click(IN_FIELD);
        page.type_text(" plus");
        page.enter();
        assert_eq!(page.stored, Some(2048), "\"2Gi plus\" is not a value");
    }
}
