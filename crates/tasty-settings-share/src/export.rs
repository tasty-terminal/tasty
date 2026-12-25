//! 지금 설정에서 고른 섹션을 문서에 넣을 꼴로 만든다.

use tasty_account_doc::{Section, SectionError, SectionKind};

use crate::{Source, sections, theme};

/// 문서에 넣을 섹션과 사용자에게 알릴 것.
///
/// 새 문서는 [`Document::create`](tasty_account_doc::Document::create)로, 이미 있는 문서의 일부만 바꾼 것은
/// [`Document::overwrite`](tasty_account_doc::Document::overwrite)로 만든다. 둘 다 `sections`가 비어 있으면 부르지
/// 않는다.
#[derive(Debug, Clone)]
pub struct MadeSections {
    /// 문서에 바로 쓸 수 있는 섹션. 고른 순서다.
    pub sections: Vec<Section>,
    /// 범위 밖이라 기본값이나 끝값으로 바꿔 쓴 값의 경로. 앱의 설정은 바뀌지 않는다.
    pub repaired: Vec<String>,
    /// 고른 섹션 가운데 만들지 못한 것.
    pub skipped: Vec<SkippedSection>,
}

/// 만들지 못한 섹션과 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSection {
    pub kind: SectionKind,
    pub error: SectionError,
}

/// `chosen` 섹션을 만든다. 규칙에 맞게 쓸 수 없는 섹션은 빼고 이유를 돌려준다.
///
/// 문서를 쓸 때의 플랫폼은 `source.platform`과 같아야 한다.
pub fn make_sections(source: &Source<'_>, chosen: &[SectionKind]) -> MadeSections {
    let mut out = MadeSections {
        sections: Vec::new(),
        repaired: Vec::new(),
        skipped: Vec::new(),
    };
    for kind in chosen {
        let mut repaired = Vec::new();
        let section = to_section(*kind, source, &mut repaired).and_then(|mut section| {
            repaired.extend(section.repair());
            section.check(source.platform).map(|()| section)
        });
        match section {
            Ok(section) => {
                out.sections.push(section);
                out.repaired.extend(repaired);
            }
            Err(error) => out.skipped.push(SkippedSection { kind: *kind, error }),
        }
    }
    out
}

/// 섹션 하나를 문서의 꼴로 바꾼다. 목록에 없는 문자열처럼 이 단계에서 기본값으로 바꾼 값은 `repaired`에 적는다.
pub(crate) fn to_section(
    kind: SectionKind,
    source: &Source<'_>,
    repaired: &mut Vec<String>,
) -> Result<Section, SectionError> {
    let settings = source.settings;
    Ok(match kind {
        SectionKind::Language => sections::small::language(settings).into(),
        SectionKind::Keybindings => {
            sections::keybindings::to_doc(settings, source.shortcuts)?.into()
        }
        SectionKind::General => {
            sections::general::to_doc(&settings.general, source.platform, repaired).into()
        }
        SectionKind::TerminalInput => sections::small::terminal_input(settings)?.into(),
        SectionKind::Appearance => {
            sections::appearance::to_doc(&settings.appearance, repaired).into()
        }
        SectionKind::Theme => theme::to_doc(source).into(),
        SectionKind::Notification => sections::small::notification(settings).into(),
        SectionKind::Accessibility => sections::small::accessibility(settings).into(),
        SectionKind::Overlay => sections::small::overlay(settings).into(),
        SectionKind::ModifierHint => sections::small::modifier_hint(settings).into(),
        SectionKind::RemoteAttach => sections::small::remote_attach(settings).into(),
        SectionKind::Bars => sections::bars::to_doc(&settings.bars, repaired).into(),
        SectionKind::TaskPipeline => sections::small::task_pipeline(settings).into(),
        SectionKind::AnomalyDetection => sections::small::anomaly_detection(settings).into(),
        SectionKind::ChildGraph => sections::small::child_graph(settings).into(),
        SectionKind::Performance => sections::small::performance(settings).into(),
        SectionKind::PluginSettings => sections::plugin_settings::to_doc(settings).into(),
        other => {
            return Err(sections::error(
                other.name(),
                tasty_account_doc::Problem::WouldBeDropped(
                    tasty_account_doc::DropReason::NotOnThisPlatform,
                ),
            ));
        }
    })
}
