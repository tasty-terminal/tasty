//! 전하지 못한 해제의 기록.
//!
//! 해제를 넘기다 다음 노드에 닿지 못한 쪽이 그 해제를 적어 두고 주기적으로 다시 보낸다. 기록은 해제 대상,
//! 마스터, 끝내려는 소속의 `config_id`, 닿지 못한 다음 노드부터 대상까지의 남은 길이다. 다음 노드가 받아
//! 전했거나 자기 기록으로 적어 두었다고 답하면 지운다. 파일로 읽고 쓰는 일은 이 crate가 하지 않는다.

use serde::{Deserialize, Serialize};

/// 전하지 못한 해제 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undelivered {
    /// 해제 대상의 기기 ID.
    pub target: String,
    pub master: String,
    /// 끝내려는 소속의 `config_id`.
    pub config_id: String,
    /// 닿지 못한 다음 노드부터 대상까지의 기기 ID. 마지막이 대상이다.
    pub route: Vec<String>,
}

impl Undelivered {
    /// `route`(다음 노드부터 대상까지)로 보내려던 해제의 기록. 길이 비었으면 없다.
    pub fn new(master: &str, config_id: &str, route: &[String]) -> Option<Self> {
        Some(Self {
            target: route.last()?.clone(),
            master: master.to_string(),
            config_id: config_id.to_string(),
            route: route.to_vec(),
        })
    }

    fn same(&self, other: &Self) -> bool {
        self.target == other.target
            && self.master == other.master
            && self.config_id == other.config_id
    }
}

/// 한 노드가 가진 전하지 못한 해제 전부.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndeliveredList {
    #[serde(default)]
    pub records: Vec<Undelivered>,
    /// 이 노드가 소속을 벗으면서 하위에 보낼 해제. 소속을 지우기 전에 여기에 적고, 지운 뒤에 `records`로
    /// 옮긴다. 여기에 있는 동안에는 보내지 않는다. 적은 뒤 소속을 지우기 전에 꺼진 노드는 소속이 그대로
    /// 있으므로 다시 켜질 때 이것을 버린다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaving: Vec<Undelivered>,
}

impl UndeliveredList {
    /// 기록을 더한다. 같은 대상 · 마스터 · `config_id`의 기록이 있으면 남은 길만 바꾼다. 바뀌었으면
    /// 참이다.
    pub fn add(&mut self, record: Undelivered) -> bool {
        match self.records.iter_mut().find(|kept| kept.same(&record)) {
            Some(kept) if kept.route == record.route => false,
            Some(kept) => {
                kept.route = record.route;
                true
            }
            None => {
                self.records.push(record);
                true
            }
        }
    }

    /// 전했거나 다음 노드가 적어 둔 해제의 기록을 지운다. 지웠으면 참이다.
    pub fn settle(&mut self, record: &Undelivered) -> bool {
        let before = self.records.len();
        self.records.retain(|kept| !kept.same(record));
        self.records.len() != before
    }

    /// 같은 마스터가 그 노드를 `config_id`로 다시 편입했다. 그 노드의 앞 소속을 끝내려던 기록을 지운다.
    /// 방금 적용한 `config_id`를 끝내려는 기록은 그 뒤에 생긴 해제이므로 남긴다. 지웠으면 참이다.
    pub fn applied_again(&mut self, master: &str, target: &str, config_id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|kept| {
            !(kept.master == master && kept.target == target && kept.config_id != config_id)
        });
        self.records.len() != before
    }

    /// 소속을 벗으면서 하위에 보낼 해제를 적어 둔다. 앞서 적어 둔 것은 바꾼다. 바뀌었으면 참이다.
    pub fn stage(&mut self, leaving: Vec<Undelivered>) -> bool {
        let changed = self.leaving != leaving;
        self.leaving = leaving;
        changed
    }

    /// 소속을 지웠다. 적어 둔 해제를 다시 보낼 기록으로 옮긴다. 바뀌었으면 참이다.
    pub fn commit_staged(&mut self) -> bool {
        let staged = std::mem::take(&mut self.leaving);
        let changed = !staged.is_empty();
        for record in staged {
            self.add(record);
        }
        changed
    }

    /// 소속을 지우지 못했다. 적어 둔 해제를 버린다. 바뀌었으면 참이다.
    pub fn drop_staged(&mut self) -> bool {
        let changed = !self.leaving.is_empty();
        self.leaving.clear();
        changed
    }

    /// 그 마스터의 네트워크에서 해제를 전하지 못한 대상의 기기 ID.
    pub fn targets(&self, master: &str) -> Vec<String> {
        let mut targets: Vec<String> = self
            .records
            .iter()
            .filter(|kept| kept.master == master)
            .map(|kept| kept.target.clone())
            .collect();
        targets.sort();
        targets.dedup();
        targets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apply_keeps_the_release_that_ends_the_membership_it_just_stored() {
        let mut list = UndeliveredList::default();
        list.add(record("b", "c1", &["b"]));
        list.add(record("b", "c2", &["b"]));
        // c2를 적용한 답이 뒤늦게 정리될 때, 그 뒤에 적힌 c2의 해제는 남는다.
        assert!(list.applied_again("m", "b", "c2"));
        assert_eq!(list.records, [record("b", "c2", &["b"])]);
        assert!(!list.applied_again("m", "b", "c2"));
    }

    #[test]
    fn the_releases_of_a_leaving_node_wait_until_its_membership_is_gone() {
        let mut list = UndeliveredList::default();
        assert!(list.stage(vec![record("a", "c1", &["a"]), record("b", "c1", &["b"])]));
        // 적어 둔 동안에는 다시 보낼 기록이 아니다.
        assert!(list.records.is_empty());
        assert_eq!(list.targets("m"), Vec::<String>::new());
        let mut left = list.clone();
        assert!(left.commit_staged());
        assert_eq!(left.targets("m"), ["a", "b"]);
        assert!(left.leaving.is_empty());
        assert!(!left.commit_staged());
        // 소속을 지우지 못했으면 버린다.
        assert!(list.drop_staged());
        assert!(list.records.is_empty() && list.leaving.is_empty());
        assert!(!list.drop_staged());
    }

    fn record(target: &str, config_id: &str, route: &[&str]) -> Undelivered {
        let route: Vec<String> = route.iter().map(|id| (*id).to_string()).collect();
        let record = Undelivered::new("m", config_id, &route).expect("a route");
        assert_eq!(record.target, target);
        record
    }

    #[test]
    fn a_record_names_the_target_at_the_end_of_the_route_left() {
        assert_eq!(Undelivered::new("m", "c1", &[]), None);
        let kept = record("leaf", "c1", &["hub", "leaf"]);
        assert_eq!(kept.route, ["hub", "leaf"]);
        assert_eq!((kept.master.as_str(), kept.config_id.as_str()), ("m", "c1"));
    }

    #[test]
    fn the_same_release_is_kept_once_and_a_new_route_replaces_the_old_one() {
        let mut list = UndeliveredList::default();
        assert!(list.add(record("leaf", "c1", &["hub", "leaf"])));
        assert!(!list.add(record("leaf", "c1", &["hub", "leaf"])));
        assert!(list.add(record("leaf", "c1", &["leaf"])));
        assert_eq!(list.records.len(), 1);
        assert_eq!(list.records[0].route, ["leaf"]);
        // 다른 소속을 끝내려는 해제는 따로 남는다.
        assert!(list.add(record("leaf", "c2", &["leaf"])));
        assert_eq!(list.records.len(), 2);
        assert_eq!(list.targets("m"), ["leaf"]);
        assert_eq!(list.targets("other"), Vec::<String>::new());
    }

    #[test]
    fn a_record_goes_when_the_release_is_passed_on_or_the_node_is_applied_again() {
        let mut list = UndeliveredList::default();
        list.add(record("a", "c1", &["a"]));
        list.add(record("b", "c1", &["h", "b"]));
        list.add(record("b", "c2", &["h", "b"]));
        assert!(list.settle(&record("a", "c1", &["a"])));
        assert!(!list.settle(&record("a", "c1", &["a"])));
        // 다른 마스터가 편입한 것은 기록을 지우지 않는다.
        assert!(!list.applied_again("other", "b", "c3"));
        assert!(list.applied_again("m", "b", "c3"));
        assert!(list.records.is_empty());
        let text = serde_json::to_string(&UndeliveredList::default()).unwrap();
        assert_eq!(text, r#"{"records":[]}"#);
    }
}
