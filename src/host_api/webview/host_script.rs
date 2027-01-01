//! 등록은 surface에, 한 문서의 요청 허용 여부는 native view에 속한다.
use std::cell::{Cell, RefCell};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::host_document::{RESERVED_HOST_SUFFIX, StartDecision};
use tasty_plugin_protocol::{
    MAX_WEBVIEW_SCRIPT_BYTES, MAX_WEBVIEW_SCRIPT_TOTAL_BYTES, MAX_WEBVIEW_SCRIPTS,
    WebviewScriptRegistered, webview_script::valid_script_name,
};

struct Script {
    url: String,
    name: String,
    bytes: Arc<[u8]>,
}

pub(crate) struct Scripts {
    surface: u32,
    entries: Mutex<Vec<Script>>,
}

impl Scripts {
    pub(crate) fn new(surface: u32) -> Self {
        Self {
            surface,
            entries: Mutex::default(),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Vec<Script>> {
        static POISONED: AtomicBool = AtomicBool::new(false);
        crate::poison::recover_mutex(self.entries.lock(), "WebView scripts", &POISONED)
    }

    pub(crate) fn set(
        &self,
        name: &str,
        source: &str,
    ) -> Result<WebviewScriptRegistered, &'static str> {
        if !valid_script_name(name) {
            return Err("invalid script name");
        }
        let bytes = source.len();
        if bytes > MAX_WEBVIEW_SCRIPT_BYTES {
            return Err("script exceeds byte limit");
        }
        let mut entries = self.entries();
        let old = entries.iter().position(|s| s.name == name);
        if let Some(index) = old {
            if entries[index].bytes.as_ref() == source.as_bytes() {
                return Ok(WebviewScriptRegistered {
                    url: entries[index].url.clone(),
                    bytes,
                });
            }
        } else if entries.len() >= MAX_WEBVIEW_SCRIPTS {
            return Err("too many scripts");
        }
        let other_bytes: usize = entries
            .iter()
            .filter(|s| s.name != name)
            .map(|s| s.bytes.len())
            .sum();
        if other_bytes + bytes > MAX_WEBVIEW_SCRIPT_TOTAL_BYTES {
            return Err("scripts exceed surface byte limit");
        }
        let token = rand::random::<u128>();
        let url = format!(
            "http://r{}-{token:032x}{RESERVED_HOST_SUFFIX}/{name}",
            self.surface
        );
        let entry = Script {
            url: url.clone(),
            name: name.into(),
            bytes: Arc::from(source.as_bytes()),
        };
        if let Some(index) = old {
            entries[index] = entry;
        } else {
            entries.push(entry);
        }
        Ok(WebviewScriptRegistered { url, bytes })
    }

    pub(crate) fn remove(&self, name: &str) -> bool {
        let mut entries = self.entries();
        let len = entries.len();
        entries.retain(|s| s.name != name);
        entries.len() != len
    }

    fn lookup(&self, uri: &str) -> Option<Arc<[u8]>> {
        // 예약 호스트 여부는 URL 파서가 이미 확인했다. 정규화 전 원문도 발급한 주소와 같아야 한다.
        self.entries()
            .iter()
            .find(|s| s.url == uri)
            .map(|s| s.bytes.clone())
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries().is_empty()
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Phase {
    #[default]
    Closed,
    Waiting,
    Requested,
    Started,
}

#[derive(Default)]
pub(crate) struct Grant {
    scripts: RefCell<Weak<Scripts>>,
    phase: Cell<Phase>,
    owner: RefCell<Option<(Weak<AtomicU64>, u64)>>,
}

impl Grant {
    pub(super) fn bind(&self, scripts: Weak<Scripts>) {
        *self.scripts.borrow_mut() = scripts;
    }

    pub(super) fn request(&self, owner: Option<&Arc<AtomicU64>>) {
        *self.owner.borrow_mut() =
            owner.map(|epoch| (Arc::downgrade(epoch), epoch.load(Ordering::Acquire)));
        self.phase.set(if owner.is_some() {
            Phase::Waiting
        } else {
            Phase::Closed
        });
    }

    /// 바탕 포커스 스크립트를 기다리는 동안에는 앞 문서의 탐색에 허용을 넘기지 않는다.
    pub(super) fn sending(&self, current: bool) {
        if current && self.phase.get() == Phase::Waiting {
            self.phase.set(Phase::Requested);
        }
    }

    pub(super) fn started(&self, decision: StartDecision, uri: &str) {
        // NavigateToString의 본문이 URI에 들어 있어도 로그에 남기지 않는다.
        let scheme = uri
            .split_once(':')
            .map(|(s, _)| s)
            .filter(|s| s.len() <= 16 && s.bytes().all(|c| c.is_ascii_alphabetic()));
        tracing::debug!(?scheme, "WebView script navigation");
        let eligible = decision == StartDecision::HostLoad
            || (decision == StartDecision::NotReserved
                && (uri == "about:blank"
                    || uri.starts_with("data:text/html,")
                    || uri.starts_with("data:text/html;")));
        self.phase
            .set(if self.phase.get() == Phase::Requested && eligible {
                Phase::Started
            } else {
                Phase::Closed
            });
    }

    pub(super) fn respond(&self, uri: &str, get: bool, script: bool) -> Option<Arc<[u8]>> {
        if !get || !script || self.phase.get() != Phase::Started {
            return None;
        }
        let owner = self.owner.borrow();
        let (epoch, expected) = owner.as_ref()?;
        if epoch.upgrade()?.load(Ordering::Acquire) != *expected {
            return None;
        }
        self.scripts.borrow().upgrade()?.lookup(uri)
    }
}

#[cfg(test)]
mod tests;
