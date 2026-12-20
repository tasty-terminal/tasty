#![cfg(target_os = "linux")]

//! Linux NotificationSoundPlayer impl.
//!
//! 외부 의존성 없이 `std::process::Command` 로 paplay → aplay → TTY `\a`
//! 3 단 폴백. detection 결과는 `OnceLock` 으로 캐시.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::ports::notification_sound::NotificationSoundPlayer;

#[derive(Clone, Copy)]
enum Strategy {
    Paplay,
    Aplay,
    TtyBell,
}

const PAPLAY_SOUND: &str = "/usr/share/sounds/freedesktop/stereo/bell.oga";

static STRATEGY: OnceLock<Strategy> = OnceLock::new();

fn cmd_available(bin: &str) -> bool {
    Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn detect_strategy() -> Strategy {
    if cmd_available("paplay") && Path::new(PAPLAY_SOUND).exists() {
        Strategy::Paplay
    } else if cmd_available("aplay") {
        Strategy::Aplay
    } else {
        Strategy::TtyBell
    }
}

pub struct LinuxBeepPlayer;

impl NotificationSoundPlayer for LinuxBeepPlayer {
    fn play(&self) {
        let strat = *STRATEGY.get_or_init(detect_strategy);
        if matches!(strat, Strategy::TtyBell) {
            if let Err(error) = std::io::stderr().write_all(b"\x07") {
                tracing::debug!(%error, "TTY bell write failed");
            }
            return;
        }
        // 재생이 끝날 때까지 UI를 막지 않고 자식 프로세스를 회수한다.
        if let Err(error) = std::thread::Builder::new()
            .name("bell".into())
            .spawn(move || {
                if let Err(error) = play_external(strat) {
                    tracing::warn!(%error, "notification sound playback failed");
                }
            })
        {
            tracing::warn!(%error, "cannot start notification sound thread");
        }
    }
}

// 8 kHz 모노, 125 ms. 처음과 끝의 진폭을 줄여 클릭음을 피한다.
fn bell_pcm() -> [u8; 2000] {
    let mut pcm = [0; 2000];
    for (n, sample) in pcm.chunks_exact_mut(2).enumerate() {
        let t = n as f32 / 8000.0;
        let wave = (std::f32::consts::TAU * 880.0 * t).sin();
        let gain = (t / 0.005).min(1.0) * (1.0 - t / 0.125).powi(2);
        sample.copy_from_slice(&((6000.0 * wave * gain) as i16).to_le_bytes());
    }
    pcm
}

fn play_external(strategy: Strategy) -> std::io::Result<()> {
    let status = match strategy {
        Strategy::Paplay => Command::new("paplay")
            .arg(PAPLAY_SOUND)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?,
        Strategy::Aplay => {
            let mut child = Command::new("aplay")
                .args(["-t", "raw", "-f", "S16_LE", "-r", "8000", "-c", "1"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let write = child
                .stdin
                .take()
                .expect("piped stdin")
                .write_all(&bell_pcm());
            let status = child.wait()?;
            write?;
            status
        }
        Strategy::TtyBell => unreachable!("TTY bell needs no external player"),
    };
    if !status.success() {
        return Err(std::io::Error::other(status.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn bell_is_a_short_fading_tone() {
        let pcm = super::bell_pcm();
        let samples: Vec<_> = pcm
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(samples.len(), 1000);
        assert_eq!(samples[0], 0);
        assert_eq!(samples[999], 0);
        let cycles = samples.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count();
        assert!((108..=110).contains(&cycles));
    }
}
