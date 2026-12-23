//! 지금 설정에서 고른 섹션으로 문서를 만든다.

use tasty_account_doc::{Document, SaveInfo, Section, SectionError, SectionKind, WriteError};

use crate::{Source, sections, theme};

/// 만든 문서와 사용자에게 알릴 것.
#[derive(Debug, Clone)]
pub struct Exported {
    /// 내보낼 수 있는 섹션이 하나도 없으면 `None`이다.
    pub document: Option<Document>,
    /// 문서에 담은 섹션.
    pub sections: Vec<SectionKind>,
    /// 범위 밖이라 기본값이나 끝값으로 바꿔 쓴 값의 경로. 앱의 설정은 바뀌지 않는다.
    pub repaired: Vec<String>,
    /// 고른 섹션 가운데 내보내지 못한 것.
    pub skipped: Vec<SkippedSection>,
}

/// 내보내지 못한 섹션과 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSection {
    pub kind: SectionKind,
    pub error: SectionError,
}

/// `chosen` 섹션으로 새 문서를 만든다. 규칙에 맞게 쓸 수 없는 섹션은 빼고 이유를 돌려준다.
///
/// `info.platform`은 `source.platform`과 같아야 한다.
pub fn export(
    source: &Source<'_>,
    chosen: &[SectionKind],
    info: &SaveInfo,
) -> Result<Exported, WriteError> {
    let mut out = Exported {
        document: None,
        sections: Vec::new(),
        repaired: Vec::new(),
        skipped: Vec::new(),
    };
    let mut ready = Vec::new();
    for kind in chosen {
        let mut repaired = Vec::new();
        let section = to_section(*kind, source, &mut repaired).and_then(|mut section| {
            repaired.extend(section.repair());
            section.check(source.platform).map(|()| section)
        });
        match section {
            Ok(section) => {
                ready.push(section);
                out.sections.push(*kind);
                out.repaired.extend(repaired);
            }
            Err(error) => out.skipped.push(SkippedSection { kind: *kind, error }),
        }
    }
    if !ready.is_empty() {
        out.document = Some(Document::create(info, &ready)?);
    }
    Ok(out)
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
