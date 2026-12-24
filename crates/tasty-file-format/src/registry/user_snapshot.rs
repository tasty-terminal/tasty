//! 편집하기 전의 사용자 설정을 메모리의 값 그대로 떠 두었다가 되돌린다.
//! 파일 글로 바꾸면 설치 순서와, 사용자 값이 덮은 기본 확장자 순서가 남지 않는다.

use std::collections::BTreeMap;

use super::{DetectorContribution, ExtensionPriorityEntry, FileFormatRegistry};
use crate::types::{DetectorId, RuleOrigin};

/// [`FileFormatRegistry::user_config_snapshot`]이 뜬 사용자 설정.
pub struct UserConfigSnapshot {
    detectors: Vec<(DetectorId, Option<u64>, DetectorContribution)>,
    /// 확장자마다 항목이 하나라 사용자 값이 기본값을 덮는다. 덮기 전의 기본값도 되돌리도록 모두 담는다.
    extension_priority: BTreeMap<String, ExtensionPriorityEntry>,
}

impl FileFormatRegistry {
    pub fn user_config_snapshot(&self) -> UserConfigSnapshot {
        let inner = self.lock_read();
        let detectors = inner
            .contributions
            .iter()
            .filter_map(|(id, contribs)| {
                let user = contribs
                    .iter()
                    .find(|c| matches!(c.origin, RuleOrigin::User))?;
                let order = inner.install_order.get(id).copied();
                Some((id.clone(), order, user.clone()))
            })
            .collect();
        UserConfigSnapshot {
            detectors,
            extension_priority: inner.extension_priority.clone(),
        }
    }

    /// 사용자 설정만 떠 둔 값으로 바꾼다. 그사이에 바뀐 host와 plugin의 선언은 그대로 둔다.
    pub fn restore_user_config(&self, snapshot: UserConfigSnapshot) {
        let mut inner = self.lock_write();
        Self::purge_user_contributions(&mut inner);
        for (id, order, user) in snapshot.detectors {
            if let Some(order) = order {
                inner.install_order.insert(id.clone(), order);
            }
            inner.contributions.entry(id).or_default().push(user);
        }
        inner.extension_priority = snapshot.extension_priority;
        inner.dirty = true;
    }
}
