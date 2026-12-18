fn log_vacuum_result(result: tasty_memory::Result<bool>) {
    match result {
        Ok(true) => tracing::info!("boot memory maintenance: vacuumed memory.db"),
        Ok(false) => {}
        Err(e) => tracing::warn!("boot memory maintenance: vacuum failed: {e}"),
    }
}

fn vacuum_if_needed(store: &mut tasty_memory::MemoryStore, pruned: u64) {
    if pruned == 0 {
        return;
    }
    tracing::info!("boot memory maintenance: pruned {pruned} stale log rows");
    log_vacuum_result(store.vacuum_if_fragmented(10_000));
}

/// VACUUM이 WAL을 늘릴 수 있어 그 뒤에 축소를 요청한다.
/// journal_size_limit은 WAL 재사용 때 적용되며 활성 WAL의 크기 상한은 아니다.
fn truncate_wal(store: &mut tasty_memory::MemoryStore) {
    match store.checkpoint_truncate() {
        Ok(true) => {}
        // 다른 연결 때문에 축소하지 못했어도 부팅은 계속한다.
        Ok(false) => {
            tracing::info!("boot memory maintenance: wal checkpoint was busy; wal left as is")
        }
        Err(e) => tracing::warn!("boot memory maintenance: wal checkpoint failed: {e}"),
    }
}

/// 런타임과 같은 로그 보존 정책을 적용하고 필요하면 VACUUM·WAL 축소를 시도한다.
pub(super) fn maintain_memory_at_boot(
    arc: &std::sync::Arc<std::sync::Mutex<tasty_memory::MemoryStore>>,
) {
    let mut store = crate::poison::recover_mutex(
        arc.lock(),
        crate::core::MEMORY_WHAT,
        &crate::core::MEMORY_POISONED,
    );
    // memory 값 상한이 task 결과 몫을 남기지 못하면 부팅 때 한 번 알린다.
    tasty_agent::task::record_limit::warn_if_no_result_room(store.config().entry_max_bytes);
    let now_ms = tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map(|value| value as u64)
        .unwrap_or(0);
    let mut pruned = 0u64;
    for policy in &crate::store::log_retention::ALL {
        pruned += policy.enforce(&mut *store, now_ms);
    }
    vacuum_if_needed(&mut store, pruned);
    truncate_wal(&mut store);
}
