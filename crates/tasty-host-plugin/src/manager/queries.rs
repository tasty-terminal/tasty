//! Plugin 메타데이터 조회: extension 재집계, tool / popup contribute 평탄 뷰.

use tasty_ipc::ipc_namespace::IpcNamespaceRegistry;

use tasty_plugin_protocol::events::payloads::{
    ExtensionActivated, ExtensionConflict, ExtensionPending,
};

use super::{PluginManager, PluginPackage};
use crate::extension_registry::ExtensionNotice;

const NAMESPACES_WHAT: &str = "the plugin IPC namespace table";
static NAMESPACES_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 켜진 플러그인이 선언한 계정 페이지 하나([`PluginManager::plugin_account_pages`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPageEntry {
    pub plugin_id: String,
    pub plugin_name: String,
    pub page_id: String,
    /// 제목의 번역 키. 카탈로그에 없으면 원문이 제목이다.
    pub title_key: String,
    pub popup_id: String,
}

impl PluginManager {
    /// Repeated rescans must leave an unchanged live process alone.
    pub fn running_installation_changed(&self, home: &std::path::Path, id: &str) -> bool {
        self.processes.get(id).is_some_and(|process| {
            !self.packages.iter().any(|p| p.manifest.id == id)
                || process.approval_revision
                    != crate::install_approval::record::revision(home, id).ok()
        })
    }

    /// 반복된 기동 실패로 자동 비활성화됐는지 확인한다. 수동 enable로 해제할 수 있다.
    pub fn is_auto_disabled(&self, plugin_id: &str) -> bool {
        self.auto_disabled.contains(plugin_id)
    }

    /// 신뢰 검사를 통과하지 못했거나 자동 비활성화됐거나 예약 id 로 막혀 확인이 필요한 항목 수.
    /// 플러그인 창의 확인 필요 탭 배지(스냅샷의 항목 수)와 같은 항목을 센다.
    pub fn attention_count(&self) -> usize {
        let health = self
            .packages
            .iter()
            .filter(|p| {
                self.is_auto_disabled(&p.manifest.id) && !self.config.is_disabled(&p.manifest.id)
            })
            .count();
        self.rejected.len() + self.reserved.len() + health
    }

    /// 설치 패키지의 읽기 전용 목록. 변경할 때는 refresh_packages를 거쳐
    /// namespace 소유자와 확장 상태도 함께 갱신해야 한다.
    pub fn packages(&self) -> &[PluginPackage] {
        &self.packages
    }

    /// 이 메서드의 namespace를 소유한 플러그인이 있는지 확인한다. 실행 여부는 별개다.
    pub fn owns_namespace(&self, method: &str) -> bool {
        self.namespaces_read().resolve(method).is_some()
    }

    /// 메서드의 namespace를 가진 플러그인 ID.
    pub fn namespace_owner(&self, method: &str) -> Option<String> {
        self.namespaces_read().resolve(method).map(str::to_string)
    }

    /// 자기 자신이 아닌 다른 플러그인의 namespace인지 한 번의 잠금으로 확인한다.
    pub fn namespace_belongs_to_other(&self, method: &str, plugin_id: &str) -> bool {
        self.namespaces_read()
            .resolve(method)
            .is_some_and(|owner| owner != plugin_id)
    }

    /// IPC 메서드 조회에 같은 namespace 표를 공유한다. 한 번만 설치할 수 있다.
    /// 이미 다른 표가 설치돼 있으면 이 매니저의 갱신은 조회에 반영되지 않으므로 경고한다.
    pub fn install_namespace_table_once(&self) {
        if !tasty_ipc::method_meta::install_namespace_table(std::sync::Arc::clone(
            &self.ipc_namespaces,
        )) {
            tracing::warn!(
                "namespace 소유 표가 이미 설치돼 있어 이 매니저의 표를 IPC 조회에 사용하지 않는다"
            );
        }
    }

    /// 잠금이 poison 상태여도 기존 namespace 표를 재사용한다.
    pub(crate) fn namespaces_read(&self) -> std::sync::RwLockReadGuard<'_, IpcNamespaceRegistry> {
        tasty_utils::poison::recover_read(
            self.ipc_namespaces.read(),
            NAMESPACES_WHAT,
            &NAMESPACES_POISON_REPORTED,
        )
    }

    /// 쓰기 잠금도 poison 상태에서 기존 표를 재사용한다.
    pub(crate) fn namespaces_write(&self) -> std::sync::RwLockWriteGuard<'_, IpcNamespaceRegistry> {
        tasty_utils::poison::recover_write(
            self.ipc_namespaces.write(),
            NAMESPACES_WHAT,
            &NAMESPACES_POISON_REPORTED,
        )
    }

    /// 설치 목록과 설정으로 계산한 확장 상태를 조회한다. 직접 변경할 수는 없다.
    pub fn extension_state(
        &self,
        extension_id: &str,
    ) -> Option<&crate::extension_registry::ExtensionState> {
        self.extensions.state(extension_id)
    }

    /// 전체 확장 상태를 읽는다.
    pub fn extensions_iter(
        &self,
    ) -> impl Iterator<Item = (&str, &crate::extension_registry::ExtensionState)> {
        self.extensions.iter()
    }

    /// 설치 목록·설정이 바뀐 뒤 부르는 파생 상태 갱신. 확장 상태, 상속 환경변수 제거 규칙,
    /// namespace 소유 상태를 함께 다시 계산한다.
    pub fn recompute_extensions(&mut self) {
        let fresh = self.freshly_computed_extensions();
        self.extensions = fresh;
        self.recompute_shared_tables();
        self.announce_extension_changes();
    }

    /// 앞 계산과 달라진 확장 상태만 id 순으로 알린다. 모든 설치·설정 변경이 재계산을 지나므로 경로마다
    /// 따로 알리지 않는다.
    fn announce_extension_changes(&mut self) {
        let now: std::collections::BTreeMap<String, ExtensionNotice> = self
            .packages
            .iter()
            .filter_map(|package| {
                let id = &package.manifest.id;
                let target = &package.manifest.extends.as_ref()?.plugin_id;
                let state = self.extensions.state(id)?;
                Some((id.clone(), ExtensionNotice::of(state, target)))
            })
            .collect();
        if now == self.extension_notices {
            return;
        }
        let before = std::mem::replace(&mut self.extension_notices, now.clone());
        for (extension_id, notice) in now {
            if before.get(&extension_id) == Some(&notice) {
                continue;
            }
            let scope = tasty_plugin_protocol::EventScope::System;
            match notice {
                ExtensionNotice::Activated { target_id } => self.emit_host_event(
                    "extension.activated",
                    &ExtensionActivated {
                        extension_id,
                        target_id,
                    },
                    scope,
                ),
                ExtensionNotice::Pending { target_id, reason } => self.emit_host_event(
                    "extension.pending",
                    &ExtensionPending {
                        extension_id,
                        target_id,
                        reason: reason.to_owned(),
                    },
                    scope,
                ),
                ExtensionNotice::Conflict {
                    target_id,
                    conflicting_id,
                } => self.emit_host_event(
                    "extension.conflict",
                    &ExtensionConflict {
                        extension_id,
                        target_id,
                        conflicting_id,
                    },
                    scope,
                ),
                ExtensionNotice::Disabled => {}
            }
        }
    }

    /// 이 매니저의 파생 상태를 다른 스레드가 읽는 공용 표에 반영하기 시작한다. 상속 환경변수
    /// 제거 규칙은 자식 생성 경로(터미널 셸·훅·작업 자식)가, namespace 소유 상태는 agent provider
    /// 자격 판정(작업 생성·러너)이 읽는다. 부팅이 엔진을 만들기 전에 한 번 부른다.
    /// 시험용 매니저는 부르지 않는다.
    pub fn publish_shared_tables(&mut self) {
        self.publishes_shared_tables = true;
        for (owner, rules) in &self.inherited_env {
            tasty_utils::process::set_plugin_inherited_env_rules(owner, rules.clone());
        }
        tasty_utils::plugin_namespaces::publish(self.namespace_owners.clone());
    }

    /// 설치된 플러그인의 namespace 별 소유 상태.
    pub fn namespace_owners(
        &self,
    ) -> &std::collections::BTreeMap<String, tasty_utils::plugin_namespaces::NamespaceOwner> {
        &self.namespace_owners
    }

    /// 설치·활성 플러그인별 상속 환경변수 제거 규칙.
    pub fn inherited_env_rules(
        &self,
    ) -> &std::collections::BTreeMap<String, tasty_utils::process::InheritedEnvRules> {
        &self.inherited_env
    }

    /// 설치 목록 갱신(`refresh_packages`)도 이 계산을 부른다. 설정만 바뀌면 `recompute_extensions`가 부른다.
    pub(super) fn recompute_shared_tables(&mut self) {
        let fresh = self.freshly_computed_inherited_env();
        if self.publishes_shared_tables {
            for owner in self.inherited_env.keys() {
                if !fresh.contains_key(owner) {
                    tasty_utils::process::set_plugin_inherited_env_rules(
                        owner,
                        tasty_utils::process::InheritedEnvRules::default(),
                    );
                }
            }
            for (owner, rules) in &fresh {
                if self.inherited_env.get(owner) != Some(rules) {
                    tasty_utils::process::set_plugin_inherited_env_rules(owner, rules.clone());
                }
            }
        }
        self.inherited_env = fresh;
        let owners = self.freshly_computed_namespace_owners();
        if self.publishes_shared_tables && owners != self.namespace_owners {
            tasty_utils::plugin_namespaces::publish(owners.clone());
        }
        self.namespace_owners = owners;
    }

    /// 설치된 모든 패키지의 namespace 를 담는다. 비활성 소유자도 남겨 "소유자 없음"과 구분한다.
    /// 프로세스 준비 여부와 무관하다.
    fn freshly_computed_namespace_owners(
        &self,
    ) -> std::collections::BTreeMap<String, tasty_utils::plugin_namespaces::NamespaceOwner> {
        let mut out = std::collections::BTreeMap::new();
        for package in &self.packages {
            let id = &package.manifest.id;
            for ns in &package.manifest.contributes.ipc_namespace {
                // 겹친 prefix 는 namespace 표처럼 먼저 등록한 패키지가 갖는다.
                out.entry(ns.prefix.clone()).or_insert_with(|| {
                    tasty_utils::plugin_namespaces::NamespaceOwner {
                        plugin_id: id.clone(),
                        enabled: !self.config.is_disabled(id),
                    }
                });
            }
        }
        out
    }

    /// 사용자 설정의 비활성만 제외한다. 기동 실패로 인한 자동 비활성화나 프로세스 준비 여부는
    /// 제품 세션 변수가 자식에 남는지와 관계없으므로 규칙을 유지한다.
    fn freshly_computed_inherited_env(
        &self,
    ) -> std::collections::BTreeMap<String, tasty_utils::process::InheritedEnvRules> {
        self.packages
            .iter()
            .filter(|p| !self.config.is_disabled(&p.manifest.id))
            .filter_map(|p| {
                let rules = p.manifest.contributes.strip_inherited_env.to_rules();
                (!rules.is_empty()).then(|| (p.manifest.id.clone(), rules))
            })
            .collect()
    }

    /// 설치 목록과 설정으로 확장 상태를 계산한다. 갱신과 debug 검사가 같은 계산을 쓴다.
    fn freshly_computed_extensions(&self) -> super::super::extension_registry::ExtensionRegistry {
        let manifests: Vec<&tasty_plugin_manifest::Manifest> =
            self.packages.iter().map(|p| &p.manifest).collect();
        let cfg = &self.config;
        let mut out = self.extensions.clone();
        out.recompute(&manifests, &|id| cfg.is_disabled(id));
        out
    }

    /// 설치 목록·설정을 마지막으로 바꾼 뒤 확장 상태도 갱신했는지 debug 빌드에서 확인한다.
    pub fn debug_assert_extensions_fresh(&self) {
        #[cfg(debug_assertions)]
        {
            let fresh = self.freshly_computed_extensions();
            assert!(
                fresh == self.extensions,
                "확장 집합이 낡았다 — packages 또는 config의 마지막 변경 뒤 recompute_extensions를 호출해야 한다"
            );
            assert!(
                self.freshly_computed_inherited_env() == self.inherited_env,
                "상속 환경변수 제거 규칙이 낡았다 — packages 또는 config의 마지막 변경 뒤 recompute_extensions를 호출해야 한다"
            );
            assert!(
                self.freshly_computed_namespace_owners() == self.namespace_owners,
                "namespace 소유 상태가 낡았다 — packages 또는 config의 마지막 변경 뒤 recompute_extensions를 호출해야 한다"
            );
        }
    }

    pub fn plugin_tool_items(&self) -> Vec<crate::tool_registry::ToolItem> {
        use crate::tool_registry::{ToolItem, ToolSource};
        let mut out = Vec::new();
        for pkg in &self.packages {
            if self.config.is_disabled(&pkg.manifest.id) {
                continue;
            }
            for tool in &pkg.manifest.contributes.tool {
                out.push(ToolItem {
                    source: ToolSource::Plugin {
                        plugin_id: pkg.manifest.id.clone(),
                        tool_id: tool.id.clone(),
                    },
                    key: format!("{}/{}", pkg.manifest.id, tool.id),
                    label_i18n_key: tool.label_i18n_key.clone(),
                    icon: tool.icon.clone(),
                    action: tool.action.clone(),
                    order_hint: tool.order_hint,
                });
            }
        }
        out
    }

    /// 계정 창에 보일 페이지 선언. 비활성 플러그인은 빼고, 멈춘 플러그인은 남긴다. 표시 순서는 번역한 제목으로
    /// 정하므로 호출부가 정렬한다.
    pub fn plugin_account_pages(&self) -> Vec<AccountPageEntry> {
        self.packages
            .iter()
            .filter(|pkg| !self.config.is_disabled(&pkg.manifest.id))
            .flat_map(|pkg| {
                let manifest = &pkg.manifest;
                manifest
                    .contributes
                    .account_pages
                    .iter()
                    .map(|page| AccountPageEntry {
                        plugin_id: manifest.id.clone(),
                        plugin_name: manifest.name.clone(),
                        page_id: page.id.clone(),
                        title_key: page.title_key.clone(),
                        popup_id: page.popup_id.clone(),
                    })
            })
            .collect()
    }

    /// surface 범위로 선언한 팝업의 `<plugin_id>/<popup_id>`. 도구·명령이 대상 없이 열지 않도록 쓴다.
    /// 실행 중 선언과 매니페스트 선언을 함께 본다.
    pub fn plugin_surface_popup_ids(&self) -> std::collections::HashSet<String> {
        self.declared_popup_keys()
            .into_iter()
            .filter(|(plugin, popup)| {
                self.popup_decl(plugin, popup).is_some_and(|d| {
                    d.scope_kind == tasty_plugin_protocol::popup_decl::PopupScopeKind::Surface
                })
            })
            .map(|(plugin, popup)| format!("{plugin}/{popup}"))
            .collect()
    }

    /// 팔레트에 표시할 전역 명령. 단축키 설정과 달리 비활성 플러그인은 제외한다.
    pub fn plugin_palette_commands(&self) -> Vec<crate::command_registry::PluginCommandEntry> {
        self.command_registry
            .iter_global()
            .filter(|e| !self.config.is_disabled(&e.plugin_id))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod palette_commands_tests {
    use super::*;
    use tasty_plugin_manifest::{
        BindingMode, CommandDecl, CommandScope, Contributes, Entry, Manifest,
    };

    fn mgr() -> PluginManager {
        PluginManager::new(std::sync::Arc::new(
            tasty_terminal::waker_factory::NoopWakerFactory,
        ))
    }

    fn manifest_with_commands(id: &str, cmds: Vec<CommandDecl>) -> Manifest {
        Manifest {
            manifest_version: 1,
            id: id.to_string(),
            name: id.to_string(),
            version: "0.1".to_string(),
            authors: vec![],
            description: String::new(),
            homepage: String::new(),
            api_version: "1".to_string(),
            min_tasty_version: None,
            entry: Entry::Process {
                command: "x".to_string(),
                args: vec![],
            },
            surface_kinds: vec![],
            event_subscribe: vec![],
            event_publish: vec![],
            events_emitted: vec![],
            contributes: Contributes {
                commands: cmds,
                ..Default::default()
            },
            extends: None,
            lang_dir: "lang".to_string(),
            bundle: true,
        }
    }

    fn cmd(id: &str, scope: CommandScope) -> CommandDecl {
        CommandDecl {
            id: id.to_string(),
            title_i18n_key: format!("{id}.title"),
            default_keybinding: None,
            binding_mode: BindingMode::Independent,
            scope,
            action: None,
        }
    }

    #[test]
    fn excludes_disabled_plugin_commands() {
        let mut m = mgr();
        m.command_registry.register_plugin(&manifest_with_commands(
            "com.example.a",
            vec![cmd("a.open", CommandScope::Global)],
        ));
        m.command_registry.register_plugin(&manifest_with_commands(
            "com.example.b",
            vec![cmd("b.open", CommandScope::Global)],
        ));
        m.config.disable("com.example.b");

        let commands = m.plugin_palette_commands();
        let ids: Vec<&str> = commands.iter().map(|e| e.command_id.as_str()).collect();
        assert_eq!(ids, vec!["a.open"]);
    }

    #[test]
    fn excludes_surface_scope_commands() {
        let mut m = mgr();
        m.command_registry.register_plugin(&manifest_with_commands(
            "com.example.a",
            vec![cmd("a.surface_only", CommandScope::Surface)],
        ));
        assert!(m.plugin_palette_commands().is_empty());
    }

    #[test]
    fn empty_registry_yields_empty_list() {
        let m = mgr();
        assert!(m.plugin_palette_commands().is_empty());
    }
}
