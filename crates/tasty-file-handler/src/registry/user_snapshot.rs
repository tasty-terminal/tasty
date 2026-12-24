//! 편집하기 전의 사용자 설정을 메모리의 값 그대로 떠 두었다가 되돌린다.

use super::{FileHandlerRegistry, HandlerContribution, push_contribution};
use crate::types::{HandlerId, HandlerOwner};

/// [`FileHandlerRegistry::user_config_snapshot`]이 뜬 사용자 설정.
pub struct UserConfigSnapshot(Vec<(HandlerId, HandlerContribution)>);

impl FileHandlerRegistry {
    pub fn user_config_snapshot(&self) -> UserConfigSnapshot {
        let inner = self.lock_read();
        let users = inner.contributions.iter().filter_map(|(id, contribs)| {
            let user = contribs
                .iter()
                .find(|c| matches!(c.owner, HandlerOwner::User))?;
            Some((id.clone(), user.clone()))
        });
        UserConfigSnapshot(users.collect())
    }

    /// 사용자 설정만 떠 둔 값으로 바꾼다. 그사이에 바뀐 host와 plugin의 선언은 그대로 둔다.
    pub fn restore_user_config(&self, snapshot: UserConfigSnapshot) {
        let mut inner = self.lock_write();
        Self::purge_user_owned(&mut inner);
        for (id, user) in snapshot.0 {
            push_contribution(&mut inner, id, user);
        }
        inner.dirty = true;
    }
}
