use std::path::PathBuf;

use super::surface_trait::Surface;
use super::terminal_surface::DeferredPlugin;
use crate::SurfaceId;

/// plugin 때문에 surface가 빈 자리가 된 까닭. 문구는 저장하지 않고 그릴 때 번역한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyCause {
    /// plugin이 꺼졌다.
    Disabled,
    /// plugin이 제거됐다.
    Removed,
    /// plugin 프로세스와 연결이 끊겼다.
    Disconnected,
}

impl EmptyCause {
    /// 공개 응답의 `empty_reason` 문자열 코드.
    pub fn code(self) -> &'static str {
        match self {
            Self::Disabled => "plugin_disabled",
            Self::Removed => "plugin_removed",
            Self::Disconnected => "plugin_disconnected",
        }
    }

    /// [`Self::code`]의 역변환. 모르는 코드는 None이다.
    pub fn from_code(code: &str) -> Option<Self> {
        [Self::Disabled, Self::Removed, Self::Disconnected]
            .into_iter()
            .find(|cause| cause.code() == code)
    }
}

/// 빈 자리가 된 사유: 종류와 그 plugin의 id·표시 이름.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyReason {
    pub cause: EmptyCause,
    pub plugin_id: String,
    pub plugin_name: String,
}

/// 비활성 빈 surface 또는 plugin kind 등록 뒤 복원을 기다리는 placeholder.
pub struct EmptySurface {
    pub id: SurfaceId,
    /// kind 등록을 기다리는 plugin surface의 복원 정보. 없으면 비활성 빈 surface다.
    pub deferred: Option<DeferredPlugin>,
    /// 호스트가 carry 한 시작 cwd. fresh empty 면 None — Surface cwd invariant
    /// (`docs/design/policies/cwd.md#surface-cwd-invariant`) 에 따라 다음 변환 시 후보로 사용.
    pub cwd: Option<PathBuf>,
    /// plugin 때문에 빈 자리가 됐으면 그 사유. 저장하지 않으며, 다른 kind로 바꾸면 객체가 바뀌어 사라진다.
    pub reason: Option<EmptyReason>,
    /// Private restore payload of an explicitly stopped surface. Not a lazy activation.
    pub powered_off: Option<serde_json::Value>,
}

impl EmptySurface {
    pub fn new(id: SurfaceId) -> Self {
        Self {
            id,
            powered_off: None,
            deferred: None,
            cwd: None,
            reason: None,
        }
    }

    /// plugin kind registry 등록을 기다리는 non-terminal placeholder를 생성.
    pub fn new_deferred_plugin(id: SurfaceId, plugin: DeferredPlugin) -> Self {
        Self {
            id,
            powered_off: None,
            deferred: Some(plugin),
            cwd: None,
            reason: None,
        }
    }

    /// plugin 때문에 빈 자리가 된 surface를 만든다. 원래 kind·인자는 `deferred`에 함께 넘긴다.
    pub fn with_reason(
        id: SurfaceId,
        reason: EmptyReason,
        deferred: Option<DeferredPlugin>,
    ) -> Self {
        Self {
            id,
            powered_off: None,
            deferred,
            cwd: None,
            reason: Some(reason),
        }
    }

    /// 호스트가 carry 한 cwd 를 부여 (builder).
    pub fn with_cwd(mut self, cwd: Option<PathBuf>) -> Self {
        self.cwd = cwd;
        self
    }

    /// plugin 복원 대기 상태인지 여부.
    pub fn is_deferred(&self) -> bool {
        self.deferred.is_some()
    }

    /// plugin 자리표시자면 그 kind/snapshot. 비활성 빈 surface면 None.
    pub fn deferred_plugin(&self) -> Option<&DeferredPlugin> {
        self.deferred.as_ref()
    }

    /// 빈 자리가 된 사유. 없으면 None이다.
    pub fn reason(&self) -> Option<&EmptyReason> {
        self.reason.as_ref()
    }

    /// 사유가 있으면 `empty_reason`·`empty_reason_plugin_id`를 싣는다. `list tree`와 `surface.list`가
    /// 같은 키를 쓰도록 두 응답이 이 함수를 부른다. 표시 이름은 싣지 않는다.
    pub fn write_reason_fields(&self, entry: &mut serde_json::Value) {
        if let Some(saved) = &self.powered_off {
            entry["powered_off"] = true.into();
            entry["original_kind"] = saved["kind"].clone();
        }
        let Some(reason) = &self.reason else {
            return;
        };
        entry["empty_reason"] = serde_json::json!(reason.cause.code());
        entry["empty_reason_plugin_id"] = serde_json::json!(reason.plugin_id);
    }
}

impl Surface for EmptySurface {
    crate::impl_surface_any!();

    fn kind(&self) -> &'static str {
        "empty"
    }
    fn type_name(&self) -> &'static str {
        "Empty"
    }
    fn surface_id(&self) -> Option<SurfaceId> {
        Some(self.id)
    }

    fn source_cwd(&self) -> Option<std::path::PathBuf> {
        self.cwd.clone()
    }

    fn to_tree_json(&self) -> serde_json::Value {
        let mut tree = match &self.deferred {
            Some(p) => {
                // 원래 kind는 유지하되 아직 사용할 수 없음을 ready:false로 알린다.
                serde_json::json!({
                    "type": "Pending",
                    "kind": p.kind,
                    "id": self.id,
                    "ready": false,
                    "pending_reason": "plugin_not_loaded",
                })
            }
            None => serde_json::json!({
                "type": "Empty",
                "kind": "empty",
                "id": self.id,
            }),
        };
        self.write_reason_fields(&mut tree);
        tree
    }
}
