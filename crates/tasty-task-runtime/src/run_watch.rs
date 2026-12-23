//! 끝났거나 나아간 실행을 알리는 자리.

/// 실행의 알림을 받는 쪽.
///
/// 끝났다는 알림은 저장돼 있고, 받은 쪽이 `done(true)` 를 부른 뒤에 지운다. `done(false)` 이거나 부르지 않으면 다음에
/// 다시 알린다. 그래서 같은 실행을 여러 번 알릴 수 있다. 저장소의 결과를 거두는 스레드에서 부르므로 저장소나
/// 파일을 기다리지 않고 바로 돌아와야 한다.
pub trait RunWatcher: Send + Sync {
    fn finished(&self, task_run: &str, done: Box<dyn FnOnce(bool) + Send>);

    /// 네트워크의 머신에 맡긴 실행의 자리가 바뀌었거나, 채운 값이 그 머신에 닿았다. 저장하지 않으므로 다시 알리지
    /// 않는다. 러너의 스레드에서도 부르므로 바로 돌아와야 한다.
    fn progressed(&self, task_run: &str);
}
