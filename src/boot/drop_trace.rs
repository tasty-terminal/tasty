//! GUI 종료의 마지막 구간인 App Drop의 시간을 기록한다.

use crate::App;

/// event_loop 종료 이후 App Drop도 기다릴 수 있어 별도 시간으로 측정한다.
pub(super) fn drop_app_with_trace(app: App) {
    use std::time::Instant;

    use crate::app::shutdown::shutdown_trace;

    // 여러 destructor 호출의 시간을 전역 누적기 전후 차이로 합산한다.
    let before = DropTailCounters::snapshot();

    let t_drop = Instant::now();
    drop(app);
    let drop_ms = shutdown_trace::elapsed_ms(t_drop);

    DropTailCounters::snapshot().log_delta(&before);
    tracing::info!(
        target: "tasty::shutdown",
        ms = drop_ms,
        "S5 drop_tail (run_app return -> App drop 완료)"
    );
    if let Some(t0) = shutdown_trace::started_at() {
        tracing::info!(
            target: "tasty::shutdown",
            ms = shutdown_trace::elapsed_ms(t0),
            "shutdown_total_with_drop (사용자 체감 종료 시간)"
        );
    }
    #[cfg(debug_assertions)]
    crate::app::loop_measurement::finish();
}

struct DropTailCounters {
    pty: (std::time::Duration, u64),
    ssh: (std::time::Duration, u64),
}

impl DropTailCounters {
    fn snapshot() -> Self {
        Self {
            pty: tasty_terminal::pty_drop_totals(),
            ssh: tasty_remote::ssh::tunnel_drop_totals(),
        }
    }

    fn log_delta(&self, before: &Self) {
        use crate::app::shutdown::shutdown_trace::duration_ms;

        tracing::info!(
            target: "tasty::shutdown",
            ms = duration_ms(self.pty.0.saturating_sub(before.pty.0)),
            // layout surface 수가 아니라 실제 PTY를 가진 backend 수다.
            ptys = self.pty.1 - before.pty.1,
            "S5b pty_drop (Pty::drop 합계)"
        );
        tracing::info!(
            target: "tasty::shutdown",
            ms = duration_ms(self.ssh.0.saturating_sub(before.ssh.0)),
            tunnels = self.ssh.1 - before.ssh.1,
            "S5c ssh_tunnel_drop (터널 해제 합계)"
        );
    }
}
