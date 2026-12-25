//! 로그인이 만료돼도 남기는 것. 아직 보지 않은 변경, 저장 칸을 바꾸다 만난 충돌 가운데 보지 않은 것, 저장 칸에서 한 일의
//! 결과다.
//!
//! 같은 계정으로 다시 로그인해 목록을 읽으면 이어지고, 로그아웃하거나 다른 계정으로 로그인하면 버린다.

use std::collections::BTreeMap;

use tasty_account_hub::Uuid;
use tasty_hub_account::Login;

use super::HubAccount;

#[derive(Default)]
pub(super) struct Held {
    /// 마지막으로 로그인한 계정.
    account: Option<Uuid>,
    /// 이 컴퓨터가 바꿨거나 바꿨을 수 있는 칸과, 그때까지 보인 마지막 목록의 번호. 그 뒤의 목록에서 그 칸을 보면 지운다.
    unseen: BTreeMap<u8, Unseen>,
    /// 마지막으로 보인 목록의 번호.
    list: u64,
}

/// 아직 보지 않은 변경.
#[derive(Clone, Copy)]
struct Unseen {
    list: u64,
    /// 되었는지 모른다. 거짓이면 되었다.
    unsure: bool,
}

impl Held {
    pub(super) fn list_shown(&mut self, number: u64) {
        self.list = number;
    }

    /// 칸을 바꿨거나, `unsure`면 바꾸려 했는데 되었는지 모른다.
    pub(super) fn changed(&mut self, n: u8, unsure: bool) {
        let list = self.list;
        self.unseen.insert(n, Unseen { list, unsure });
    }

    /// 이 칸을 바꾸려 한 일이 되었는지 아직 모른다.
    pub(super) fn is_unsure(&self, n: u8) -> bool {
        self.unseen.get(&n).is_some_and(|change| change.unsure)
    }

    /// 사용자가 `list`번 목록에서 이 칸의 지금 내용을 보았다.
    pub(super) fn row_seen(&mut self, list: u64, n: u8) {
        if self.unseen.get(&n).is_some_and(|last| list > last.list) {
            self.unseen.remove(&n);
        }
    }

    pub(super) fn has_unseen(&self) -> bool {
        !self.unseen.is_empty()
    }
}

impl HubAccount {
    pub(super) fn use_login(&mut self, login: Login) {
        let account = login.account();
        if self.held.account != Some(account) {
            self.drop_held();
            self.held.account = Some(account);
        }
        self.login = Some(login);
    }

    pub(super) fn drop_held(&mut self) {
        self.held.unseen.clear();
        self.unsent.clear();
        self.state.conflict = None;
        self.state.returning = false;
        self.leave_results();
    }
}
