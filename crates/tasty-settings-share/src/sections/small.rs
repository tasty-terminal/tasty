//! 필드가 몇 개뿐인 섹션.

use tasty_account_doc::sections::{
    Accessibility, AnomalyDetection, ChildGraph, Language, ModifierHint, Notification, Overlay,
    Performance, RemoteAttach, TaskPipeline, TerminalInput, TerminalInputRule,
};
use tasty_account_doc::{DropReason, Problem, SectionError};
use tasty_settings::terminal_input::{TerminalInputSettings, normalize_app};
use tasty_settings::{
    AccessibilitySettings, AnomalyDetectionSettings, ChildGraphSettings, ModifierHintSettings,
    NotificationSettings, OverlaySettings, PerformanceSettings, RemoteAttachSettings, Settings,
    TaskPipelineSettings,
};

use super::{error, to_i64, to_u32, to_u64};

/// 설정에 언어가 비어 있을 때 문서에 적는 언어.
const FALLBACK_LANGUAGE: &str = "en";

pub(crate) fn language(settings: &Settings) -> Language {
    let code = &settings.general.language;
    Language {
        code: Some(if code.is_empty() {
            FALLBACK_LANGUAGE.to_owned()
        } else {
            code.clone()
        }),
    }
}

/// 문서에 언어가 없으면 기기의 언어를 따른다는 뜻이다. 데스크톱에는 그 기능이 없어 지금 언어를 남긴다.
pub(crate) fn apply_language(section: Language, settings: &mut Settings) {
    if let Some(code) = section.code {
        settings.general.language = code;
    }
}

/// 같은 앱을 가리키는 규칙이 둘이거나 다시 정리하면 달라지는 이름이 있으면 섹션을 내보내지 않는다. 하나를 골라
/// 쓰거나 이름을 바꾸면 받는 기기에서 다른 규칙이 된다.
pub(crate) fn terminal_input(settings: &Settings) -> Result<TerminalInput, SectionError> {
    let TerminalInputSettings {
        rules,
        // 플러그인이 기본 규칙을 넣은 이 기기의 이력.
        initialized_defaults: _,
    } = &settings.terminal_input;
    let mut out: Vec<TerminalInputRule> = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let refuse = |problem| Err(error(format!("terminal_input.rules[{index}].app"), problem));
        let app = normalize_app(&rule.app);
        if normalize_app(&app) != app {
            return refuse(Problem::WouldBeDropped(DropReason::UnstableName));
        }
        if out.iter().any(|seen| seen.app == app) {
            return refuse(Problem::Duplicate);
        }
        out.push(TerminalInputRule {
            app,
            shift_enter_newline: rule.shift_enter_newline,
        });
    }
    Ok(TerminalInput { rules: out })
}

pub(crate) fn apply_terminal_input(section: TerminalInput, settings: &mut Settings) {
    settings.terminal_input.rules = section
        .rules
        .into_iter()
        .map(|rule| tasty_settings::terminal_input::TerminalInputRule {
            app: rule.app,
            shift_enter_newline: rule.shift_enter_newline,
        })
        .collect();
}

pub(crate) fn notification(settings: &Settings) -> Notification {
    let NotificationSettings {
        enabled,
        sound,
        coalesce_ms,
    } = settings.notification;
    Notification {
        enabled,
        sound,
        coalesce_ms: to_i64(coalesce_ms),
    }
}

pub(crate) fn apply_notification(section: Notification, settings: &mut Settings) {
    settings.notification = NotificationSettings {
        enabled: section.enabled,
        sound: section.sound,
        coalesce_ms: to_u64(section.coalesce_ms),
    };
}

pub(crate) fn accessibility(settings: &Settings) -> Accessibility {
    let AccessibilitySettings { reduced_motion } = settings.accessibility;
    Accessibility { reduced_motion }
}

pub(crate) fn apply_accessibility(section: Accessibility, settings: &mut Settings) {
    settings.accessibility = AccessibilitySettings {
        reduced_motion: section.reduced_motion,
    };
}

pub(crate) fn overlay(settings: &Settings) -> Overlay {
    let OverlaySettings { toast_duration_ms } = settings.overlay;
    Overlay {
        toast_duration_ms: to_i64(toast_duration_ms),
    }
}

pub(crate) fn apply_overlay(section: Overlay, settings: &mut Settings) {
    settings.overlay = OverlaySettings {
        toast_duration_ms: to_u64(section.toast_duration_ms),
    };
}

pub(crate) fn modifier_hint(settings: &Settings) -> ModifierHint {
    let ModifierHintSettings {
        enabled,
        // 이 기기의 창 안에서 옮긴 자리와 크기.
        pos: _,
        size: _,
    } = settings.modifier_hint;
    ModifierHint { enabled }
}

pub(crate) fn apply_modifier_hint(section: ModifierHint, settings: &mut Settings) {
    settings.modifier_hint.enabled = section.enabled;
}

pub(crate) fn remote_attach(settings: &Settings) -> RemoteAttach {
    let RemoteAttachSettings {
        heartbeat_timeout_secs,
        reconnect_timeout_secs,
        // 이 기기의 점유를 내줄지, 이 기기의 workspace를 점유 중에 바꿀지는 기기마다 정한다.
        yield_first: _,
        allow_local_layout: _,
    } = settings.remote_attach;
    RemoteAttach {
        heartbeat_timeout_secs: to_u32(heartbeat_timeout_secs),
        reconnect_timeout_secs: to_u32(reconnect_timeout_secs),
    }
}

pub(crate) fn apply_remote_attach(section: RemoteAttach, settings: &mut Settings) {
    settings.remote_attach.heartbeat_timeout_secs = section.heartbeat_timeout_secs.into();
    settings.remote_attach.reconnect_timeout_secs = section.reconnect_timeout_secs.into();
}

pub(crate) fn task_pipeline(settings: &Settings) -> TaskPipeline {
    let TaskPipelineSettings {
        report_append_bytes,
        report_block_bytes,
    } = settings.task_pipeline;
    TaskPipeline {
        report_append_bytes: to_u32(report_append_bytes),
        report_block_bytes: to_u32(report_block_bytes),
    }
}

pub(crate) fn apply_task_pipeline(section: TaskPipeline, settings: &mut Settings) {
    settings.task_pipeline = TaskPipelineSettings {
        report_append_bytes: section.report_append_bytes.into(),
        report_block_bytes: section.report_block_bytes.into(),
    };
}

pub(crate) fn anomaly_detection(settings: &Settings) -> AnomalyDetection {
    let AnomalyDetectionSettings {
        rss_surge_notify,
        rss_surge_samples,
        rss_surge_min_mib,
        slow_loop_notify,
        slow_loop_window_secs,
        slow_loop_threshold,
        call_burst_notify,
        call_burst_window_secs,
        call_burst_threshold,
    } = settings.anomaly_detection;
    AnomalyDetection {
        rss_surge_notify,
        rss_surge_samples: to_u32(rss_surge_samples),
        rss_surge_min_mib: to_u32(rss_surge_min_mib),
        slow_loop_notify,
        slow_loop_window_secs: to_u32(slow_loop_window_secs),
        slow_loop_threshold: to_u32(slow_loop_threshold),
        call_burst_notify,
        call_burst_window_secs: to_u32(call_burst_window_secs),
        call_burst_threshold: to_u32(call_burst_threshold),
    }
}

pub(crate) fn apply_anomaly_detection(section: AnomalyDetection, settings: &mut Settings) {
    settings.anomaly_detection = AnomalyDetectionSettings {
        rss_surge_notify: section.rss_surge_notify,
        rss_surge_samples: section.rss_surge_samples.into(),
        rss_surge_min_mib: section.rss_surge_min_mib.into(),
        slow_loop_notify: section.slow_loop_notify,
        slow_loop_window_secs: section.slow_loop_window_secs.into(),
        slow_loop_threshold: section.slow_loop_threshold.into(),
        call_burst_notify: section.call_burst_notify,
        call_burst_window_secs: section.call_burst_window_secs.into(),
        call_burst_threshold: section.call_burst_threshold.into(),
    };
}

pub(crate) fn child_graph(settings: &Settings) -> ChildGraph {
    let ChildGraphSettings { show_full_tree } = settings.child_graph;
    ChildGraph { show_full_tree }
}

pub(crate) fn apply_child_graph(section: ChildGraph, settings: &mut Settings) {
    settings.child_graph = ChildGraphSettings {
        show_full_tree: section.show_full_tree,
    };
}

pub(crate) fn performance(settings: &Settings) -> Performance {
    let PerformanceSettings {
        targeted_pty_polling,
        // 기기 사양에 맞춘 값.
        scrollback_disk_swap: _,
        scrollback_disk_lines: _,
        output_redraw_fps: _,
        input_redraw_fps: _,
    } = settings.performance;
    Performance {
        targeted_pty_polling,
    }
}

pub(crate) fn apply_performance(section: Performance, settings: &mut Settings) {
    settings.performance.targeted_pty_polling = section.targeted_pty_polling;
}
