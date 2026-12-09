//! 플러그인 기동 기록. 매니저가 프로세스를 실제로 띄울 때마다 한 건을 쌓고, 호스트가 그 플러그인의 hello
//! 등록과 IPC 처리보다 먼저 꺼내 저장값을 그 기동의 선언에 맞춘다. 기록은 띄운 패키지의 설정 페이지 선언을
//! 사본으로 든다(교체 뒤 매니저가 든 패키지가 바뀌어도 그 기동의 선언이다).
//!
//! 띄울 때마다 새 기동 번호를 붙인다. 꺼낼 때 그 번호가 그 plugin id 의 지금 프로세스의 것이 아니면(그 뒤
//! 교체·재시작됐거나 프로세스가 없으면) 기록을 버린다. 옛 선언으로 맞추면 새 선언에 맞던 값이 바뀌기 때문이다.

use std::collections::HashMap;

use tasty_plugin_manifest::{PluginPackage, SettingsPageContribute};

use super::PluginManager;

/// 기동 한 번의 기록.
#[derive(Debug, Clone)]
pub struct PluginStartRecord {
    pub plugin_id: String,
    /// 그 기동이 띄운 패키지의 설정 페이지 선언.
    pub settings_pages: Vec<SettingsPageContribute>,
    spawn: u64,
}

#[derive(Debug, Default)]
pub(crate) struct StartRecords {
    next_spawn: u64,
    /// plugin id → 지금 프로세스를 띄운 기동 번호.
    current: HashMap<String, u64>,
    pending: Vec<PluginStartRecord>,
}

impl PluginManager {
    /// 프로세스를 띄운 직후 부른다. 그 기동의 기록을 쌓고 그 plugin id 의 지금 기동으로 삼는다.
    pub(super) fn record_start(&mut self, pkg: &PluginPackage) {
        let records = &mut self.start_records;
        records.next_spawn += 1;
        let spawn = records.next_spawn;
        records.current.insert(pkg.manifest.id.clone(), spawn);
        records.pending.push(PluginStartRecord {
            plugin_id: pkg.manifest.id.clone(),
            settings_pages: pkg.manifest.contributes.settings_pages.clone(),
            spawn,
        });
    }

    /// 쌓인 기동 기록을 쌓인 순서로 꺼낸다. 지금 프로세스를 띄운 기동의 기록만 돌려주고 나머지는 버린다.
    pub fn take_start_records(&mut self) -> Vec<PluginStartRecord> {
        let pending = std::mem::take(&mut self.start_records.pending);
        pending
            .into_iter()
            .filter(|record| self.start_record_is_current(record))
            .collect()
    }

    /// 꺼낼 기동 기록이 있는가(지금 프로세스의 것인지는 보지 않는다).
    pub fn has_start_records(&self) -> bool {
        !self.start_records.pending.is_empty()
    }

    fn start_record_is_current(&self, record: &PluginStartRecord) -> bool {
        self.processes.contains_key(&record.plugin_id)
            && self.start_records.current.get(&record.plugin_id) == Some(&record.spawn)
    }
}
