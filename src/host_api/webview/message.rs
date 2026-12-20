//! One owner request, one main-frame document. A navigation never inherits permission.
use super::{NavState, PlatformWebView};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

const MAX_PENDING: usize = 64;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Closed,
    Requested,
    Started,
    Installing(u128),
    Ready(u128),
}

#[derive(Default)]
pub(super) struct Channel {
    phase: Cell<Phase>,
    owner: std::cell::RefCell<Option<(Weak<AtomicU64>, u64)>>,
    budget: Rc<Budget>,
}

#[derive(Default)]
struct Budget {
    count: Cell<usize>,
    bytes: Cell<usize>,
}

struct Ticket(Rc<Budget>, usize);

impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.count.set(self.0.count.get() - 1);
        self.0.bytes.set(self.0.bytes.get() - self.1);
    }
}

impl Budget {
    fn reserve(self: &Rc<Self>, size: usize) -> Option<Ticket> {
        let bytes = self.bytes.get().checked_add(size)?;
        if self.count.get() >= MAX_PENDING || bytes > MAX_BYTES {
            return None;
        }
        self.count.set(self.count.get() + 1);
        self.bytes.set(bytes);
        Some(Ticket(self.clone(), size))
    }
}

impl Channel {
    fn request(&self, owner: Option<&Arc<AtomicU64>>) {
        *self.owner.borrow_mut() = owner.map(|o| (Arc::downgrade(o), o.load(Ordering::Acquire)));
        self.phase.set(if owner.is_some() {
            Phase::Requested
        } else {
            Phase::Closed
        });
    }

    pub(super) fn started(&self) {
        self.phase.set(match self.phase.get() {
            Phase::Requested => Phase::Started,
            _ => Phase::Closed,
        });
    }

    fn current(&self, owner: &Arc<AtomicU64>) -> bool {
        self.owner.borrow().as_ref().is_some_and(|(source, epoch)| {
            source.ptr_eq(&Arc::downgrade(owner)) && *epoch == owner.load(Ordering::Acquire)
        })
    }

    fn installed(&self, key: u128, ok: bool) {
        if self.phase.get() == Phase::Installing(key) {
            self.phase
                .set(if ok { Phase::Ready(key) } else { Phase::Closed });
        }
    }
}

fn matches_document(expected: &str, actual: Option<&str>) -> bool {
    if !super::is_navigable_url(expected) {
        return matches!(actual, None | Some("about:blank") | Some(""));
    }
    let (Ok(mut expected), Some(mut actual)) = (
        url::Url::parse(expected),
        actual.and_then(|s| url::Url::parse(s).ok()),
    ) else {
        return false;
    };
    expected.set_fragment(None);
    actual.set_fragment(None);
    expected == actual
}

fn install(key: u128) -> String {
    format!(
        r#"(()=>{{if(window!==top)throw Error();Object.defineProperty(document,"__tasty_document",{{value:"{key:x}"}});return true}})()"#
    )
}

fn delivery(key: u128, payload: &str) -> String {
    // Parse as JSON, never as an object literal (notably "__proto__"). The fresh property
    // belongs to the old Document, even if another page replaces it at the very same URL.
    let encoded = serde_json::Value::String(payload.to_owned());
    format!(
        r#"(()=>{{if(window!==top||document["__tasty_document"]!=="{key:x}")throw Error();window.dispatchEvent(new CustomEvent("tasty:message",{{detail:JSON.parse({encoded})}}));return true}})()"#
    )
}

impl PlatformWebView {
    pub(crate) fn message_request(&self, owner: Option<&Arc<AtomicU64>>) {
        self.messages().request(owner);
    }

    pub(crate) fn bind_messages(
        &self,
        expected: &str,
        actual: Option<&str>,
        owner: &Arc<AtomicU64>,
    ) {
        let channel = self.messages();
        if channel.phase.get() != Phase::Started || !channel.current(owner) {
            return;
        }
        if !matches_document(expected, actual) {
            channel.phase.set(Phase::Closed);
            return;
        }
        let key = rand::random::<u128>();
        channel.phase.set(Phase::Installing(key));
        let weak = Rc::downgrade(channel);
        self.evaluate_message(&install(key), move |ok| {
            if !ok {
                tracing::warn!("WebView message document binding failed");
            }
            if let Some(current) = weak.upgrade() {
                current.installed(key, ok);
            }
        });
    }

    pub(crate) fn post_message(
        &self,
        owner: &Arc<AtomicU64>,
        data: &serde_json::Value,
    ) -> Result<(), &'static str> {
        let channel = self.messages();
        let Phase::Ready(key) = channel.phase.get() else {
            return Err("document not ready");
        };
        if !channel.current(owner)
            || self.nav_state() != NavState::Done
            || !self.message_scripts_allowed()
        {
            return Err("document changed or scripts disabled");
        }
        let payload = data.to_string();
        let ticket = channel
            .budget
            .reserve(payload.len())
            .ok_or("message limit exceeded")?;
        self.evaluate_message(&delivery(key, &payload), move |ok| {
            let _pending_until_completion = &ticket;
            if !ok {
                tracing::warn!("WebView message delivery failed or document changed");
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_message_is_bound_to_one_owner_load_including_same_address_reload() {
        let channel = Channel::default();
        let owner = Arc::new(AtomicU64::new(1));
        channel.request(None);
        channel.started();
        assert!(channel.phase.get() == Phase::Closed);
        channel.request(Some(&owner));
        channel.started();
        assert!(channel.phase.get() == Phase::Started && channel.current(&owner));
        assert!(!channel.current(&Arc::new(AtomicU64::new(1))));
        channel.phase.set(Phase::Installing(74));
        channel.installed(74, true);
        assert!(channel.phase.get() == Phase::Ready(74));
        channel.started();
        channel.installed(74, true);
        assert!(channel.phase.get() == Phase::Closed);
        owner.store(2, Ordering::Release);
        assert!(!channel.current(&owner));
        assert!(matches_document("file:///a", Some("file:///a#part")));
        assert!(!matches_document(
            "https://example.org/a",
            Some("https://example.org/b")
        ));
        assert!(!matches_document("https://example.org", None));
        assert!(!matches_document("<p>hi", Some("https://example.org")));
        assert!(matches_document("<p>hi", Some("about:blank")));
    }

    #[test]
    fn post_message_limits_count_and_bytes_until_completion() {
        let budget = Rc::new(Budget::default());
        let full: Vec<_> = (0..64).map(|_| budget.reserve(2).unwrap()).collect();
        assert!(budget.reserve(1).is_none());
        drop(full);
        let large = budget.reserve(4 * 1024 * 1024).unwrap();
        assert!(budget.reserve(1).is_none());
        drop(large);
        assert!(budget.reserve(1).is_some());
    }

    #[test]
    fn post_message_native_script_rechecks_document_before_parsing_json() {
        let value = serde_json::json!({"__proto__":"한글","v":[null,"\n</script>"]});
        let send = delivery(12, &value.to_string());
        let body = format!(
            r#"
global.window=global.top=global;
global.document={{}};
global.CustomEvent=class {{constructor(name,opts){{this.name=name;this.detail=opts.detail;}}}};
const received=[];
global.dispatchEvent=e=>received.push(e);
{};
{};
global.document={{}};
try{{ {} }}catch{{}}
if(received.length!==1||received[0].name!=='tasty:message')process.exit(1);
console.log(JSON.stringify(received[0].detail));
"#,
            install(12),
            send,
            send
        );
        let output = std::process::Command::new("node")
            .args(["-e", &body])
            .output()
            .expect("node 를 실행하지 못했다. 이 시험은 node 가 필요하다. 설치해 PATH 에 넣는다");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            value
        );
    }
}
