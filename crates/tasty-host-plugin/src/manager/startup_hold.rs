//! 시작할 때의 번들 업데이트가 정해질 때까지 미루는 기동.
//!
//! 설치본이 번들로 바뀔 plugin 은 업데이트 검토의 결과가 나올 때까지 띄우지 않는다. 막는 자리는 모든 기동이
//! 지나는 `start_plugin_internal` 이라, 미룬 동안에는 요청별 기동이나 enable 로도 옛 판이 뜨지 않는다.
//! 호스트는 검토의 결과가 무엇이든 [`PluginManager::release_startup_holds`] 를 부른다.

use std::collections::HashSet;

use super::PluginManager;

impl PluginManager {
    /// `ids` 의 기동을 [`Self::release_startup_holds`] 까지 미룬다. 전체 기동 전에 부른다.
    pub fn hold_for_startup_update(&mut self, ids: impl IntoIterator<Item = String>) {
        self.startup_holds.extend(ids);
    }

    /// 시작할 때의 업데이트가 정해지기를 기다리는 plugin 인가.
    pub fn awaits_startup_update(&self, plugin_id: &str) -> bool {
        self.startup_holds.contains(plugin_id)
    }

    /// 미룬 plugin 이 등록할 surface kind. 부팅은 이 kind 의 등록을 기다리지 않는다.
    pub fn held_surface_kinds(&self) -> HashSet<String> {
        self.packages
            .iter()
            .filter(|p| self.awaits_startup_update(&p.manifest.id))
            .flat_map(|p| p.manifest.surface_kinds.iter().map(|k| k.kind.clone()))
            .collect()
    }

    /// 미룬 기동을 모두 풀고, 아직 띄울 plugin 을 지금 설치본으로 띄운다. 기동을 시도한 id 를 돌려준다.
    /// 실패는 부팅 기동과 같이 세어 다시 띄운다. 메인 루프에서 부르므로 연결을 기다리지 않는다.
    pub fn release_startup_holds(&mut self) -> Vec<String> {
        let held = std::mem::take(&mut self.startup_holds);
        let to_start: Vec<String> = self
            .packages
            .iter()
            .map(|p| &p.manifest.id)
            .filter(|id| {
                held.contains(*id)
                    && !self.config.is_disabled(id)
                    && !self.is_auto_disabled(id)
                    && !self.processes.contains_key(*id)
            })
            .cloned()
            .collect();
        if !to_start.is_empty() {
            tracing::info!(plugins = ?to_start, "startup update settled — starting held plugins");
            // 부팅 때 등록한 번역은 옛 판의 것이다. 미룬 동안 새 판으로 바뀌었을 수 있어 지금 패키지로 다시 등록한다.
            for pkg in &self.packages {
                if to_start.contains(&pkg.manifest.id) {
                    self.register_package_i18n(pkg);
                }
            }
            self.start_with_retry(&to_start);
        }
        to_start
    }

    /// 종료 중이라 띄울 일이 없을 때 미룬 기동을 버린다.
    pub fn discard_startup_holds(&mut self) {
        self.startup_holds.clear();
    }
}
