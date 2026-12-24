//! 출처별 detector 선언을 보관하고 파일 형식을 판정한다.
//! 변경 시 dirty로 표시하고 다음 조회 전에 병합한다. 플러그인을 지우면 다른 출처의 선언은 남는다.

mod cleanup;
mod helpers;
mod install;
mod io;
mod path_glob;
mod priority;
mod query;
mod snapshot;
#[cfg(test)]
mod tests;
mod user_edit;
mod user_snapshot;

use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::AtomicU64;

use helpers::rule_kind_eq;
use path_glob::PathGlobCache;
pub use snapshot::{ContributionSnapshot, DetectorSnapshot};
pub use user_snapshot::UserConfigSnapshot;

use super::config::DetectorDecl;
use super::info::DetectorInfo;
use super::types::{DetectorId, DetectorRule, DetectorRuleKind, FileFormatDetector, RuleOrigin};

/// 한 출처가 단일 detector 에 기여한 내용.
#[derive(Debug, Clone)]
pub(super) struct DetectorContribution {
    pub(super) origin: RuleOrigin,
    pub(super) display_name_i18n_key: Option<String>,
    pub(super) icon: Option<String>,
    /// `disabled` 는 명시된 출처만 적용 (patch). `None` 이면 무시.
    pub(super) disabled_override: Option<bool>,
    pub(super) rules: Vec<DetectorRuleKind>,
}

/// 확장자별 우선순위 항목 (출처 메타 포함). user export 시 origin 으로 필터.
#[derive(Debug, Clone)]
pub(super) struct ExtensionPriorityEntry {
    pub(super) order: Vec<DetectorId>,
    pub(super) origin: RuleOrigin,
}

pub(super) struct Inner {
    /// detector id → 출처별 contribution. install 순서대로 push 한다 — 병합 순서는 이
    /// 순서가 아니라 [`merge_order`] 가 정한다.
    pub(super) contributions: BTreeMap<DetectorId, Vec<DetectorContribution>>,
    /// detector id → 최초 install 시점의 monotonic counter 값. 후속 patch 에 의해 변하지
    /// 않는다 (`install_one` 이 entry 가 비었을 때만 부여).
    pub(super) install_order: BTreeMap<DetectorId, u64>,
    /// 같은 확장자는 마지막 설치값을 쓴다(host → user). 저장할 때는 user 항목만 내보낸다.
    pub(super) extension_priority: BTreeMap<String, ExtensionPriorityEntry>,
    /// finalize 결과 cache. dirty 시 lazy 재계산.
    pub(super) finalized: BTreeMap<DetectorId, FileFormatDetector>,
    /// 전체 PathGlob 패턴을 하나로 묶어 컴파일한 매처. `finalized` 와 함께
    /// dirty 시에만 재구성 — `identify` 는 파일마다 재컴파일하지 않고 재사용한다.
    pub(super) path_globs: PathGlobCache,
    pub(super) dirty: bool,
}

pub struct FileFormatRegistry {
    pub(super) inner: RwLock<Inner>,
    /// poison 을 이미 보고했는가 — 로그 폭주 방지용 1 회 게이트.
    pub(super) poison_reported: std::sync::atomic::AtomicBool,
    /// 다음 install 시 부여할 monotonic 카운터. install_one 이 새 detector id 에 대해
    /// fetch_add 로 받아온다.
    pub(super) next_install_order: AtomicU64,
}

impl FileFormatRegistry {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(Inner {
                contributions: BTreeMap::new(),
                install_order: BTreeMap::new(),
                extension_priority: BTreeMap::new(),
                finalized: BTreeMap::new(),
                path_globs: PathGlobCache::default(),
                dirty: false,
            }),
            next_install_order: AtomicU64::new(0),
            poison_reported: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// poison을 보고하고 읽기 락을 복구한다. 임계구역이 메모리 자료구조만 바꾸므로
    /// 파일/소켓의 부분 쓰기처럼 스트림을 손상시키는 상황은 없다.
    pub(super) fn lock_read(&self) -> std::sync::RwLockReadGuard<'_, Inner> {
        tasty_utils::poison::recover_read(
            self.inner.read(),
            "file format registry",
            &self.poison_reported,
        )
    }

    /// Poison 을 복구해 write guard 를 잡는다. 근거는 [`Self::lock_read`] 와 같다.
    pub(super) fn lock_write(&self) -> std::sync::RwLockWriteGuard<'_, Inner> {
        tasty_utils::poison::recover_write(
            self.inner.write(),
            "file format registry",
            &self.poison_reported,
        )
    }

    pub(super) fn ensure_finalized(&self) {
        let needs_finalize = self.lock_read().dirty;
        if !needs_finalize {
            return;
        }
        let mut inner = self.lock_write();
        if !inner.dirty {
            return;
        }
        let mut next = BTreeMap::new();
        for (id, contribs) in inner.contributions.iter() {
            let mut display = None;
            let mut icon = None;
            let mut disabled = false;
            let mut rules: Vec<DetectorRule> = Vec::new();
            for c in merge_order(contribs) {
                if c.display_name_i18n_key.is_some() {
                    display = c.display_name_i18n_key.clone();
                }
                if c.icon.is_some() {
                    icon = c.icon.clone();
                }
                if let Some(d) = c.disabled_override {
                    disabled = d;
                }
                for kind in &c.rules {
                    let candidate = DetectorRule {
                        kind: kind.clone(),
                        origin: c.origin.clone(),
                    };
                    // dedupe — 동일 kind 두 번 등록되면 처음 origin 만 보존.
                    if !rules.iter().any(|r| rule_kind_eq(&r.kind, &candidate.kind)) {
                        rules.push(candidate);
                    }
                }
            }
            let install_order = inner.install_order.get(id).copied().unwrap_or(u64::MAX);
            next.insert(
                id.clone(),
                FileFormatDetector {
                    id: id.clone(),
                    display_name_i18n_key: display,
                    icon,
                    rules,
                    disabled,
                    install_order,
                },
            );
        }
        inner.path_globs = PathGlobCache::rebuild(next.values().flat_map(|det| {
            det.rules.iter().filter_map(|r| match &r.kind {
                DetectorRuleKind::PathGlob { pattern } => Some(pattern.as_str()),
                _ => None,
            })
        }));
        inner.finalized = next;
        inner.dirty = false;
    }
}

/// Host → Plugin → User 순으로 병합하고 같은 출처 안에서는 설치 순서를 유지한다.
/// 플러그인이 사용자 설정 뒤에 시작되거나 재시작해도 사용자 값이 마지막에 적용돼야 한다.
/// 같은 ID에 여러 출처가 규칙을 추가할 수 있다.
fn merge_order(contribs: &[DetectorContribution]) -> Vec<&DetectorContribution> {
    let mut ordered: Vec<&DetectorContribution> = contribs.iter().collect();
    ordered.sort_by_key(|c| match c.origin {
        RuleOrigin::HostDefault => 0u8,
        RuleOrigin::Plugin(_) => 1,
        RuleOrigin::User => 2,
    });
    ordered
}

impl DetectorInfo for FileFormatRegistry {
    fn advertised_extensions(&self, detector: &DetectorId) -> Vec<String> {
        self.ensure_finalized();
        let inner = self.lock_read();
        let Some(det) = inner.finalized.get(detector) else {
            return Vec::new();
        };
        let mut out: Vec<String> = det
            .rules
            .iter()
            .filter_map(|r| match &r.kind {
                DetectorRuleKind::Extension { values } => Some(values.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn detectors_for_extension(&self, ext: &str) -> Vec<DetectorId> {
        self.ensure_finalized();
        let ext_lower = ext.trim_start_matches('.').to_ascii_lowercase();
        if ext_lower.is_empty() {
            return Vec::new();
        }
        let inner = self.lock_read();
        let mut hits: Vec<(u64, DetectorId)> = inner
            .finalized
            .iter()
            .filter(|(_, det)| !det.disabled)
            .filter_map(|(id, det)| {
                let advertises = det.rules.iter().any(|r| {
                    matches!(
                        &r.kind,
                        DetectorRuleKind::Extension { values } if values.iter().any(|v| v == &ext_lower),
                    )
                });
                advertises.then(|| (det.install_order, id.clone()))
            })
            .collect();
        hits.sort_by(|(a_ord, a_id), (b_ord, b_id)| a_ord.cmp(b_ord).then_with(|| a_id.cmp(b_id)));
        hits.into_iter().map(|(_, id)| id).collect()
    }

    fn all_advertised_extensions(&self) -> Vec<String> {
        self.ensure_finalized();
        let inner = self.lock_read();
        let mut out: Vec<String> = inner
            .finalized
            .values()
            .filter(|det| !det.disabled)
            .flat_map(|det| {
                det.rules.iter().filter_map(|r| match &r.kind {
                    DetectorRuleKind::Extension { values } => Some(values.clone()),
                    _ => None,
                })
            })
            .flatten()
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn is_enabled(&self, detector: &DetectorId) -> bool {
        self.ensure_finalized();
        let inner = self.lock_read();
        inner.finalized.get(detector).is_some_and(|d| !d.disabled)
    }
}

impl Default for FileFormatRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl tasty_plugin_protocol::host_port::FileFormatRegistryPort for FileFormatRegistry {
    fn install_plugin_detectors(&self, plugin_id: &str, detectors: &[serde_json::Value]) {
        let mut decls: Vec<DetectorDecl> = Vec::with_capacity(detectors.len());
        for v in detectors {
            match serde_json::from_value::<DetectorDecl>(v.clone()) {
                Ok(d) => decls.push(d),
                Err(e) => {
                    tracing::warn!("plugin '{plugin_id}' detector decode failed: {e} ({v:?})")
                }
            }
        }
        FileFormatRegistry::install_plugin_detectors(self, plugin_id, &decls);
    }

    fn uninstall_plugin(&self, plugin_id: &str) {
        FileFormatRegistry::uninstall_plugin(self, plugin_id);
    }
}
