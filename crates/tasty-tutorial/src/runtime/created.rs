//! The workspace made on a remote master that has not become the practice space yet.
use super::TutorialRuntime;

/// 만든 workspace와, 그것을 만든 호스트.
pub(super) struct CreatedPractice {
    profile: String,
    instance: String,
    workspace: u32,
}

impl TutorialRuntime {
    /// `profile`로 닿은 인스턴스 `instance`에 만든 workspace를 기억한다. 준비를 그만둔 뒤에 온 결과도 받아, 다시
    /// 누르면 새로 만들지 않고 그것에 연결하게 한다. 그사이 다른 프로필을 골랐으면 받지 않는다.
    pub fn remember_created(&mut self, profile: &str, instance: &str, workspace: u32) {
        if self
            .profile
            .as_deref()
            .is_none_or(|chosen| chosen == profile)
        {
            self.created = Some(CreatedPractice {
                profile: profile.to_owned(),
                instance: instance.to_owned(),
                workspace,
            });
        }
    }

    /// 같은 프로필의 같은 인스턴스에 만들어 둔 workspace.
    pub fn created_practice(&self, profile: &str, instance: &str) -> Option<u32> {
        self.created
            .as_ref()
            .filter(|made| made.profile == profile && made.instance == instance)
            .map(|made| made.workspace)
    }

    /// 만들어 둔 workspace를 잊는다. 연습 공간으로 열었거나, 이미 열려 있거나, 호스트에서 사라졌을 때 부른다.
    pub fn forget_created(&mut self) {
        self.created = None;
    }

    /// 확인한 호스트가 `instance`일 때, 다른 호스트에 만든 workspace를 잊는다.
    pub fn keep_created_on(&mut self, instance: Option<&str>) {
        self.created
            .take_if(|made| Some(made.instance.as_str()) != instance);
    }

    pub(super) fn keep_created_through(&mut self, profile: &str) {
        self.created.take_if(|made| made.profile != profile);
    }
}
