//! 설정의 메모리 저장소 한도를 저장소가 받는 값으로 바꾼다.

use tasty_settings::MemorySettings;

const MIB: u64 = 1024 * 1024;
/// 단일 항목 한도의 하한. 이보다 작으면 task runner의 기록과 큰 결과가 매번 거절된다.
const MIN_ENTRY_MB: u64 = 1;
/// regular 전체 한도의 하한. 가장 큰 항목 하나와 그것을 바꿔 쓸 자리다.
const MIN_REGULAR_MB: u64 = 2;

/// 하한보다 작은 값은 하한으로 올리고 경고한다. 비밀 한도는 0이면 비밀을 저장하지 않는다는 뜻이므로 그대로 둔다.
pub(super) fn memory_config(settings: &MemorySettings) -> tasty_memory::MemoryConfig {
    tasty_memory::MemoryConfig {
        entry_max_bytes: at_least("entry_max_mb", settings.entry_max_mb, MIN_ENTRY_MB),
        secret_quota_per_owner_bytes: settings.secret_quota_mb_per_plugin.saturating_mul(MIB),
        regular_quota_total_bytes: at_least(
            "regular_quota_mb_total",
            settings.regular_quota_mb_total,
            MIN_REGULAR_MB,
        ),
    }
}

fn at_least(name: &str, set: u64, min: u64) -> u64 {
    if set < min {
        tracing::warn!("[memory] {name} = {set} is below the minimum; using {min}");
    }
    set.max(min).saturating_mul(MIB)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_below_the_minimum_are_raised_and_others_are_kept() {
        let zero = MemorySettings {
            entry_max_mb: 0,
            secret_quota_mb_per_plugin: 0,
            regular_quota_mb_total: 0,
        };
        let config = memory_config(&zero);
        assert_eq!(config.entry_max_bytes, MIB);
        assert_eq!(config.secret_quota_per_owner_bytes, 0);
        assert_eq!(config.regular_quota_total_bytes, 2 * MIB);

        let set = MemorySettings {
            entry_max_mb: 3,
            secret_quota_mb_per_plugin: 4,
            regular_quota_mb_total: 5,
        };
        let config = memory_config(&set);
        assert_eq!(config.entry_max_bytes, 3 * MIB);
        assert_eq!(config.secret_quota_per_owner_bytes, 4 * MIB);
        assert_eq!(config.regular_quota_total_bytes, 5 * MIB);
    }
}
