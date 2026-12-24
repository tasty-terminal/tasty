//! 다른 작업이 끝날 때까지 쥐고 있는 저장의 상한과, 그 뒤 한 번만 하는 저장.

use super::*;

/// 저장한 값을 차례로 적는다.
#[derive(Default)]
struct Log(Mutex<Vec<u64>>);
impl SettingsStorage for Log {
    fn load(&self) -> Settings {
        Settings::default()
    }
    fn save(&self, settings: &Settings) -> anyhow::Result<()> {
        self.0.lock().unwrap().push(settings.remote_transfer.max_mb);
        Ok(())
    }
}

fn held(limits: Limits) -> (Arc<Log>, SettingsSaves) {
    let log = Arc::new(Log::default());
    let mut saves = SettingsSaves::new(None, log.clone());
    saves.limits = limits;
    saves.hold();
    (log, saves)
}

#[test]
fn changes_held_together_are_written_once_and_all_answered() {
    let (log, mut saves) = held(Limits::default());
    for value in 1..=3 {
        saves.submit(settings(value), None, None);
    }
    saves.adopt_written(settings(10), &settings(13));
    assert_eq!(*log.0.lock().unwrap(), [13]);
    let settled = saves.reap();
    assert_eq!(settled.len(), 3);
    for save in settled {
        assert_eq!(save.saved, Ok(()));
        assert_eq!(save.reply.settings.remote_transfer.max_mb, 13);
    }
    assert_eq!(saves.unsaved(), None);
    assert_eq!(saves.latest().unwrap().remote_transfer.max_mb, 13);
}

#[test]
fn a_change_over_the_queue_limits_is_refused_while_saves_are_held() {
    let one = settings_bytes(&settings(1));
    for limits in [
        Limits {
            queue_items: 2,
            ..Limits::default()
        },
        Limits {
            queue_bytes: one * 2 + one / 2,
            ..Limits::default()
        },
    ] {
        let (log, mut saves) = held(limits);
        for value in 1..=3 {
            saves.submit(settings(value), None, None);
        }
        let refused = saves.reap();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].reply.settings.remote_transfer.max_mb, 3);
        assert!(
            refused[0]
                .saved
                .as_ref()
                .unwrap_err()
                .cause()
                .starts_with("busy")
        );
        assert_eq!(saves.pending(), 2);
        saves.release();
        assert_eq!(*log.0.lock().unwrap(), [1, 2]);
        assert!(
            saves.unsaved().is_some(),
            "the refused change is still newer"
        );
    }
}
