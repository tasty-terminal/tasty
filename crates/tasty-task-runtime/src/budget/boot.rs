//! 이 부팅을 가리키는 값. 장부에 적어 두고 앱 시작 때 다르면 외부 예약을 모두 반환한다
//! (재부팅을 넘어 산 주인은 없다). Linux 는 `/proc/sys/kernel/random/boot_id`, 다른 OS 는
//! 부팅 시각(초)이다. 읽지 못하면 확인하지 않는다.

#[cfg(target_os = "linux")]
pub(crate) fn boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn boot_id() -> Option<String> {
    Some(sysinfo::System::boot_time())
        .filter(|t| *t > 0)
        .map(|t| format!("boot-time-{t}"))
}
