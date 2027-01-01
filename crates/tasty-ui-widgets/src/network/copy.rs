//! 호스트가 선택한 언어의 문구. 수를 받는 단수형은 기준 문구로 대체할 수 있다.
use super::{Machine, NetworkRole, NodeConfigState, ReachKind, Verdict, is_self};
type Fill = fn(&str, &[&str]) -> String;

#[derive(Clone, Copy, Default)]
pub struct NetworkWindowCopy<'a> {
    pub title: &'a str,
    pub tab_configure: &'a str,
    pub tab_nodes: &'a str,
    pub tab_network: &'a str,
    pub close: &'a str,
    pub this_computer: &'a str,
    pub this_role: &'a str,
    pub role_master: &'a str,
    pub role_hub: &'a str,
    pub role_leaf: &'a str,
    pub timeout_label: &'a str,
    pub timeout_unit: &'a str,
    pub timeout_range: &'a str,
    pub limit_label: &'a str,
    pub limit_range: &'a str,
    pub configure_button: &'a str,
    pub configure_hint: &'a str,
    pub configuring: &'a str,
    pub last_configured: &'a str,
    pub never_configured: &'a str,
    pub never_body: &'a str,
    pub attempt_failed: &'a str,
    pub attempt_kept: &'a str,
    pub retry: &'a str,
    pub view_attempt: &'a str,
    pub attempt_banner: &'a str,
    pub back_to_current: &'a str,
    pub not_master_title: &'a str,
    pub not_master_body: &'a str,
    pub reading: &'a str,
    pub read_error: &'a str,
    pub find: &'a str,
    pub reach_self: &'a str,
    pub reach_ok: &'a str,
    pub reach_silent: &'a str,
    pub reach_blocked: &'a str,
    pub reach_blocked_by: &'a str,
    pub reach_first: &'a str,
    pub reach_retry: &'a str,
    pub reach_unknown: &'a str,
    pub reach_outside: &'a str,
    pub reach_none: &'a str,
    pub state_connected: &'a str,
    pub state_no_flow: &'a str,
    pub state_other_network: &'a str,
    pub state_rejected: &'a str,
    pub state_left: &'a str,
    pub state_no_membership: &'a str,
    pub state_excluded: &'a str,
    pub state_old_version: &'a str,
    pub state_other_master: &'a str,
    pub state_too_large: &'a str,
    pub state_no_response: &'a str,
    pub state_unreachable: &'a str,
    pub state_unreachable_unidentified: &'a str,
    pub state_already_visited: &'a str,
    pub state_can_change: &'a str,
    pub unidentified: &'a str,
    pub legend_flow: &'a str,
    pub legend_link: &'a str,
    pub legend_failed: &'a str,
    pub graph_label: &'a str,
    pub list_label: &'a str,
    pub view_in_nodes: &'a str,
    pub view_in_graph: &'a str,
    pub close_details: &'a str,
    pub back_to_list: &'a str,
    pub field_names: &'a str,
    pub field_device_id: &'a str,
    pub field_role: &'a str,
    pub field_depth: &'a str,
    pub field_parent: &'a str,
    pub field_path: &'a str,
    pub field_version: &'a str,
    pub field_labels: &'a str,
    pub field_config: &'a str,
    pub field_config_detail: &'a str,
    pub field_reach: &'a str,
    pub field_last_success: &'a str,
    pub field_failing_since: &'a str,
    pub field_reason: &'a str,
    pub field_links: &'a str,
    pub name_on: &'a str,
    pub link_to: &'a str,
    pub link_from: &'a str,
    pub link_ok: &'a str,
    pub not_provided: &'a str,
    pub via_hub_no_time: &'a str,
    pub copy_id: &'a str,
    pub col_machine: &'a str,
    pub col_cpu: &'a str,
    pub col_memory: &'a str,
    pub resources_caption: &'a str,
    pub cores: &'a str,
    pub cores_one: &'a str,
    pub breakdown: &'a str,
    pub over: &'a str,
    pub budget_reading: &'a str,
    pub budget_failed: &'a str,
    pub budget_stale: &'a str,
    pub omitted: &'a str,
    pub omitted_one: &'a str,
    pub no_labels: &'a str,
    pub direction_fixed: &'a str,
    pub zoom_out: &'a str,
    pub zoom_in: &'a str,
    pub zoom_fit: &'a str,
    pub lod_names: &'a str,
    pub lod_blocks: &'a str,
    pub no_limit: &'a str,
    pub fill: Option<Fill>,
}
impl NetworkWindowCopy<'_> {
    pub fn format(&self, template: &str, args: &[&str]) -> String {
        if let Some(fill) = self.fill {
            return fill(template, args);
        }
        let mut parts = template.split("{}");
        let mut text = parts.next().unwrap_or_default().to_owned();
        for (i, part) in parts.enumerate() {
            text.push_str(args.get(i).copied().unwrap_or("{}"));
            text.push_str(part);
        }
        text
    }
}
impl<'a> NetworkWindowCopy<'a> {
    pub fn role(&self, r: NetworkRole) -> &'a str {
        match r {
            NetworkRole::Master => self.role_master,
            NetworkRole::Hub => self.role_hub,
            NetworkRole::Leaf => self.role_leaf,
        }
    }
    pub fn reach(&self, k: ReachKind) -> &'a str {
        use ReachKind::*;
        match k {
            Local => self.reach_self,
            Ok => self.reach_ok,
            Silent => self.reach_silent,
            Blocked => self.reach_blocked,
            Retry => self.reach_retry,
            First => self.reach_first,
            Unknown => self.reach_unknown,
            Outside => self.reach_outside,
        }
    }
    pub fn result(&self, k: NodeConfigState) -> &'a str {
        use NodeConfigState::*;
        match k {
            Connected => self.state_connected,
            NoFlow => self.state_no_flow,
            OtherNetwork => self.state_other_network,
            Rejected => self.state_rejected,
            Left => self.state_left,
            NoMembership => self.state_no_membership,
            Excluded => self.state_excluded,
            OldVersion => self.state_old_version,
            OtherMaster => self.state_other_master,
            TooLarge => self.state_too_large,
            NoResponse => self.state_no_response,
            Unreachable => self.state_unreachable,
            UnreachableUnidentified => self.state_unreachable_unidentified,
        }
    }
    pub fn name(&self, n: &Machine) -> String {
        if is_self(n) {
            self.this_computer.into()
        } else {
            n.names
                .first()
                .map(|a| a.machine.clone())
                .unwrap_or_else(|| short(&n.key))
        }
    }
    pub fn by_key(&self, list: &[Machine], key: &str) -> String {
        list.iter()
            .find(|m| m.key == key)
            .map(|m| self.name(m))
            .unwrap_or_else(|| short(key))
    }
    pub fn status(&self, list: &[Machine], v: Verdict<'_>) -> String {
        if v.kind == ReachKind::Blocked
            && let Some(id) = v.observation.and_then(|r| r.behind.as_deref())
        {
            self.format(self.reach_blocked_by, &[&self.by_key(list, id)])
        } else {
            self.reach(v.kind).into()
        }
    }
}
fn short(id: &str) -> String {
    format!("{}…", id.chars().take(8).collect::<String>())
}
