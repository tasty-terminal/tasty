//! Remembers, for one window, that the person in front of it already passed an OS prompt.
//! Only that fact is kept, and only in memory. Every operation still needs its own reply.
use super::{ApprovalReply, AuthResult, Request};
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
};

/// Owned by the window. Clones belong to the same window; dropping the last one ends it,
/// so no closing path has to clear anything.
#[derive(Debug, Clone, Default)]
pub struct WindowAuth(Arc<AtomicBool>);

/// What a queued operation carries. It cannot keep the window's approval alive.
#[derive(Debug, Clone)]
pub struct WindowGrant(Weak<AtomicBool>);

impl WindowAuth {
    pub fn grant(&self) -> WindowGrant {
        WindowGrant(Arc::downgrade(&self.0))
    }
    pub fn approved(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl WindowGrant {
    /// Judged when the operation runs, not when it was queued. Runs `ask` unless the
    /// window is still open and already approved. Remembers nothing but a success.
    pub fn authorize(
        &self,
        request: Request,
        ask: impl FnOnce(Request) -> ApprovalReply,
    ) -> ApprovalReply {
        let approved = self.0.upgrade().is_some_and(|w| w.load(Ordering::Acquire));
        if approved && !request.packages().is_empty() {
            return request.finish(AuthResult::Approved);
        }
        let reply = ask(request.clone());
        if request.inspect(&reply) == Some(&AuthResult::Approved)
            && let Some(window) = self.0.upgrade()
        {
            window.store(true, Ordering::Release);
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Operation, Origin};
    use super::*;
    use std::cell::Cell;

    fn request(operation: Operation) -> Request {
        Request::new(operation, Origin::Host, [("a".into(), "1".into())].into())
    }
    /// The reply always has to match its own request. Returns whether the OS was asked.
    fn ask(grant: &WindowGrant, operation: Operation, result: AuthResult) -> bool {
        let asked = Cell::new(false);
        let request = request(operation);
        let reply = grant.authorize(request.clone(), |r| {
            asked.set(true);
            r.finish(result.clone())
        });
        let expected = if asked.get() {
            result
        } else {
            AuthResult::Approved
        };
        assert_eq!(request.accept(reply), Some(expected));
        asked.get()
    }

    #[test]
    fn one_success_covers_every_operation_of_the_same_window_only() {
        let window = WindowAuth::default();
        let other = WindowAuth::default();
        assert!(!window.approved());
        assert!(ask(
            &window.grant(),
            Operation::Install,
            AuthResult::Approved
        ));
        assert!(window.approved());
        for operation in [Operation::Install, Operation::Remove, Operation::Update] {
            assert!(!ask(&window.grant(), operation, AuthResult::Cancelled));
        }
        assert!(!other.approved());
        assert!(ask(
            &other.grant(),
            Operation::Install,
            AuthResult::Cancelled
        ));
    }

    #[test]
    fn anything_but_a_success_asks_again() {
        let window = WindowAuth::default();
        for result in [
            AuthResult::Cancelled,
            AuthResult::Failed("x".into()),
            AuthResult::Unavailable("x".into()),
        ] {
            assert!(ask(&window.grant(), Operation::Install, result));
            assert!(!window.approved());
        }
        assert!(ask(
            &window.grant(),
            Operation::Install,
            AuthResult::Approved
        ));
    }

    #[test]
    fn a_reply_for_another_request_is_not_remembered() {
        let window = WindowAuth::default();
        let mine = request(Operation::Install);
        let reply = window.grant().authorize(mine.clone(), |_| {
            request(Operation::Install).finish(AuthResult::Approved)
        });
        assert_eq!(mine.accept(reply), None);
        assert!(!window.approved());
    }

    #[test]
    fn a_closed_window_neither_reuses_nor_receives_an_approval() {
        let window = WindowAuth::default();
        let queued = window.grant();
        assert!(ask(&queued, Operation::Install, AuthResult::Approved));
        drop(window);
        assert!(ask(&queued, Operation::Install, AuthResult::Approved));

        let window = WindowAuth::default();
        let waiting = window.grant();
        let request = request(Operation::Install);
        let reply = waiting.authorize(request.clone(), |r| {
            drop(window);
            r.finish(AuthResult::Approved)
        });
        assert_eq!(request.accept(reply), Some(AuthResult::Approved));
        let reopened = WindowAuth::default();
        assert!(ask(
            &reopened.grant(),
            Operation::Install,
            AuthResult::Cancelled
        ));
    }

    #[test]
    fn an_empty_batch_is_never_approved_by_the_window() {
        let window = WindowAuth::default();
        assert!(ask(
            &window.grant(),
            Operation::Install,
            AuthResult::Approved
        ));
        let empty = Request::new(Operation::Install, Origin::Host, Default::default());
        let reply = window
            .grant()
            .authorize(empty.clone(), super::super::os::authorize);
        assert!(matches!(empty.accept(reply), Some(AuthResult::Failed(_))));
    }
}
