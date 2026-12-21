//! 플러그인 매니저와 본체의 engine·파일·단축키·모델을 연결한다.
//! tasty-host-plugin이 본체에 역으로 의존하지 않도록 이곳에서 조합한다.

#[cfg(feature = "gui")]
pub mod banner_render;
#[cfg(feature = "gui")]
pub mod key_dispatch;
pub mod manifest_validate;
pub mod mesh_forward;
#[cfg(feature = "gui")]
pub mod popup_render;
#[cfg(feature = "gui")]
pub(crate) mod popup_scope;
pub mod remote_kind;
pub mod remote_surface;
pub(crate) mod setting_value;
#[cfg(feature = "gui")]
pub(crate) mod user_navigation;
#[cfg(feature = "gui")]
pub(crate) mod window_covers;
#[cfg(feature = "gui")]
pub mod wire_scroll;

#[cfg(feature = "gui")]
pub use tasty_host_plugin::host_actions;
pub use tasty_host_plugin::host_cmd;

/// 플러그인 egui가 두 패스 사이의 실제 경과 시간을 계산하도록 mesh context의 `time`에 넣는 초.
/// host 프로세스 하나의 단조 시계라 로컬 pane·popup·banner·attach 미러가 같은 원점을 쓴다.
pub(crate) fn mesh_time_now() -> f64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// egui의 논리 사각형을 GPU mesh 합성용 물리 사각형으로 변환한다.
#[cfg(feature = "gui")]
pub(crate) fn mesh_region_of(
    content_rect: egui::Rect,
    pixels_per_point: f32,
) -> tasty_model::PhysicalRect {
    use tasty_model::{LogicalPx, LogicalRect};
    LogicalRect {
        x: LogicalPx(content_rect.min.x),
        y: LogicalPx(content_rect.min.y),
        width: LogicalPx(content_rect.width()),
        height: LogicalPx(content_rect.height()),
    }
    .to_physical(pixels_per_point)
}

/// 콘텐츠 안의 논리 좌표인 IME 캐럿을 창의 물리 좌표로 변환한다.
/// 콘텐츠 origin은 이미 물리 좌표이므로 배율을 다시 곱하지 않는다.
/// 입력 위젯 전체 rect 대신 cursor_rect를 써야 후보창이 캐럿 옆에 놓인다.
#[cfg(feature = "gui")]
pub(crate) fn mesh_ime_cursor_area(
    content_origin: tasty_model::PhysicalRect,
    ime: &tasty_plugin_protocol::ImeCursorWire,
    pixels_per_point: f32,
) -> tasty_model::PhysicalRect {
    let r = &ime.cursor_rect;
    mesh_cursor_area(
        content_origin,
        [r.x, r.y, r.width, r.height],
        pixels_per_point,
    )
}

#[cfg(feature = "gui")]
pub(crate) fn mesh_cursor_area(
    content_origin: tasty_model::PhysicalRect,
    [x, y, w, h]: [f32; 4],
    pixels_per_point: f32,
) -> tasty_model::PhysicalRect {
    use tasty_model::{LogicalPx, LogicalRect, PhysicalRect};
    let local = LogicalRect {
        x: LogicalPx(x),
        y: LogicalPx(y),
        width: LogicalPx(w),
        height: LogicalPx(h),
    }
    .to_physical(pixels_per_point);
    PhysicalRect {
        x: content_origin.x + local.x,
        y: content_origin.y + local.y,
        width: local.width,
        height: local.height,
    }
}

/// surface·popup·banner의 context 전송 상태.
/// 크기·테마 변경과 초기 렌더·전체 텍스처 재요청을 함께 관리한다.
/// 포커스·입력·강제 repaint는 요청 경로와 저장 위치가 달라 각 채널이 관리한다.
#[cfg(feature = "gui")]
#[derive(Default)]
pub(crate) struct MeshForwardCommon {
    /// 전송 기준으로 기록한 (width_px, height_px, ppp.to_bits()).
    pub(crate) last_geom: Option<(u32, u32, u32)>,
    /// 전송 기준으로 기록한 테마.
    pub(crate) last_theme: Option<tasty_plugin_protocol::ThemeWire>,
    /// 프레임을 받기 전 초기 context를 반복 요청하지 않도록 한다.
    /// 프레임을 확인하면 해제해 이후 프레임이 사라질 때 다시 요청할 수 있게 한다.
    pub(crate) bootstrap_sent: bool,
    /// 다음 context에 전체 텍스처 재전송 요청을 넣는다.
    pub(crate) pending_full: bool,
    /// 초기 context 요청 시각. 프레임이 없으면 BLANK_MESH_GRACE 후 경고한다.
    bootstrap_at: Option<std::time::Instant>,
    /// 같은 대상의 빈 화면 경고를 반복하지 않도록 한다. 프레임을 받으면 해제한다.
    blank_warned: bool,
    /// 포인터 hover·누름 기록. popup·banner 채널이 입력을 모을 때 쓴다.
    pub(crate) pointer: MeshPointerRoute,
}

/// 창 하나의 plugin 팝업 키 결속. egui 입력 순서(패스가 받는 사건 순서)에서 키마다 첫 누름을 받은 인스턴스를 남기고,
/// 그 키의 repeat·다시 누름·뗌은 지금 키 주인과 관계없이 그 인스턴스로 간다. 뗌이 결속을 푼다. 그래서 한 뗌은 누름을
/// 받은 인스턴스 하나에만 가고, 그 인스턴스가 지금 그려지지 않아도(범위 숨김·접힘) 간다. Esc 도 다른 키와 같다. 창이 넘긴
/// bare Esc 누름은 Esc 몫(`PopupManager::take_handed_escape`)으로 키 주인에게 가고, 그 키 주인에 결속해 뗌도 그리로 간다.
/// 정상 뗌과 모달 진입·OS 포커스 상실의 합성 뗌(`MainViewState::pair_key_release`·`release_on_window_focus`·
/// `release_on_modal_entry`)이 모두 egui 입력에 실려 이 한 결속을 지난다.
#[cfg(feature = "gui")]
#[derive(Clone, Debug, Default)]
pub(crate) struct PluginKeyBindings {
    bound: Vec<(egui::Key, u64)>,
}

/// 패스 하나의 키 사건 하나: 키와 눌림.
#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PassKey {
    pub(crate) key: egui::Key,
    pub(crate) pressed: bool,
}

#[cfg(feature = "gui")]
impl PluginKeyBindings {
    /// 패스의 키 사건마다(사건 순서) 받는 인스턴스를 정한다. `focus` 는 이 패스의 키 주인 plugin 인스턴스다.
    pub(crate) fn route(
        &mut self,
        keys: impl IntoIterator<Item = PassKey>,
        focus: Option<u64>,
    ) -> Vec<Option<u64>> {
        keys.into_iter()
            .map(|k| {
                let at = self.bound.iter().position(|(key, _)| *key == k.key);
                match at {
                    Some(i) if k.pressed => Some(self.bound[i].1),
                    Some(i) => Some(self.bound.swap_remove(i).1),
                    None if k.pressed => {
                        if let Some(instance) = focus {
                            self.bound.push((k.key, instance));
                        }
                        focus
                    }
                    None => None,
                }
            })
            .collect()
    }

    /// 닫힌 인스턴스의 결속을 지운다.
    pub(crate) fn retain(&mut self, live: impl Fn(u64) -> bool) {
        self.bound.retain(|(_, instance)| live(*instance));
    }
}

/// mesh 콘텐츠 하나의 포인터 경로 기록. 이동·누름은 포인터 대상이 이 콘텐츠일 때만 보내고, 뗌은 누름이 간
/// 곳으로 보낸다(이 콘텐츠에서 누른 버튼만, 뗀 좌표와 무관하게). 포인터가 콘텐츠를 떠나거나 팝업에 덮이면
/// PointerGone 으로 hover 를 푼다.
#[cfg(feature = "gui")]
#[derive(Clone, Debug, Default)]
pub(crate) struct MeshPointerRoute {
    owner: Option<tasty_model::NodeKey>,
    inside: bool,
    pressed: Vec<(egui::PointerButton, bool)>,
}

#[cfg(feature = "gui")]
impl MeshPointerRoute {
    pub(crate) fn bind_owner(&mut self, owner: tasty_model::NodeKey) {
        if self.owner != Some(owner) {
            *self = Self {
                owner: Some(owner),
                ..Self::default()
            };
        }
    }

    pub(crate) fn cancel_presses(&mut self) {
        for (_, mine) in &mut self.pressed {
            *mine = false;
        }
    }

    /// 이번 패스 시작 때 이미 눌려 있던 버튼을 복원한다. 드래그 도중 나타난 콘텐츠는
    /// 그 누름을 받지 않았으므로, 포인터가 위에 있어도 이동을 받지 않는다.
    pub(crate) fn begin_pass(&mut self, input: &egui::InputState) {
        use egui::PointerButton::{Middle, Primary, Secondary};
        for button in [Primary, Secondary, Middle] {
            let down = input
                .events
                .iter()
                .find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: b, pressed, ..
                    } if *b == button => Some(!pressed),
                    _ => None,
                })
                .unwrap_or_else(|| input.pointer.button_down(button));
            if !down {
                self.release(button);
            } else if !self.pressed.iter().any(|&(b, _)| b == button) {
                self.pressed.insert(0, (button, false));
            }
        }
    }

    pub(crate) fn motion(&self, inside: bool) -> bool {
        self.pressed.last().map_or(inside, |&(_, mine)| mine)
    }

    pub(crate) fn press(&mut self, button: egui::PointerButton, mine: bool) -> bool {
        if matches!(
            button,
            egui::PointerButton::Extra1 | egui::PointerButton::Extra2
        ) {
            return false;
        }
        self.release(button);
        self.pressed.push((button, mine));
        mine
    }

    pub(crate) fn release(&mut self, button: egui::PointerButton) -> bool {
        self.pressed
            .iter()
            .position(|&(b, _)| b == button)
            .is_some_and(|index| self.pressed.remove(index).1)
    }

    /// 이번 프레임 포인터가 이 콘텐츠의 대상인지 기록한다. 직전에 대상이었는데 아니게 됐으면 참이다(PointerGone
    /// 을 보낸다).
    pub(crate) fn hover(&mut self, inside: bool) -> bool {
        let gone = self.inside && !inside;
        self.inside = inside;
        gone
    }
}

/// 초기 context 요청 후 프레임 없이 기다리는 경고 유예 시간.
/// 느린 처리와 오류를 구별하는 기준은 아니며 원인은 플러그인 로그로 확인한다.
#[cfg(feature = "gui")]
const BLANK_MESH_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

#[cfg(feature = "gui")]
impl MeshForwardCommon {
    /// 프레임이 없으면 유예 시간 뒤 대상별로 한 번 경고한다.
    /// 프레임을 받으면 초기 요청과 경고 상태를 해제한다.
    pub(crate) fn watch_blank(
        &mut self,
        has_frame: bool,
        channel: std::fmt::Arguments<'_>,
        plugin_id: &str,
    ) {
        if has_frame {
            self.bootstrap_sent = false;
            self.bootstrap_at = None;
            self.blank_warned = false;
            return;
        }
        if self.blank_warned || !self.bootstrap_sent {
            return;
        }
        if self
            .bootstrap_at
            .is_none_or(|t| t.elapsed() < BLANK_MESH_GRACE)
        {
            return;
        }
        tracing::error!(
            "egui-mesh {channel} has received no frame {:.0}s after bootstrap. \
             Check the plugin's log: `tasty plugin logs {plugin_id}`",
            BLANK_MESH_GRACE.as_secs_f32(),
        );
        self.blank_warned = true;
    }

    pub(crate) fn geom_changed(&self, geom: (u32, u32, u32)) -> bool {
        self.last_geom != Some(geom)
    }

    pub(crate) fn theme_changed(&self, theme: &tasty_plugin_protocol::ThemeWire) -> bool {
        self.last_theme.as_ref() != Some(theme)
    }

    pub(crate) fn need_bootstrap(&self, has_frame: bool) -> bool {
        !has_frame && !self.bootstrap_sent
    }

    pub(crate) fn take_pending_full(&mut self) -> bool {
        std::mem::take(&mut self.pending_full)
    }

    /// context 전송 판단에 사용한 크기·테마와 초기 요청 시각을 기록한다.
    pub(crate) fn record_sent(
        &mut self,
        geom: (u32, u32, u32),
        theme: &tasty_plugin_protocol::ThemeWire,
        has_frame: bool,
    ) {
        self.last_geom = Some(geom);
        self.last_theme = Some(theme.clone());
        if !has_frame {
            self.bootstrap_sent = true;
            // 입력·리사이즈 때마다 시각을 갱신하면 경고가 계속 미뤄진다.
            self.bootstrap_at
                .get_or_insert_with(std::time::Instant::now);
        }
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::*;
    use tasty_model::{PhysicalPx, PhysicalRect};
    use tasty_plugin_protocol::{ImeCursorWire, RectWire};

    fn ime(cursor: RectWire) -> ImeCursorWire {
        ImeCursorWire {
            // 위젯 rect를 캐럿과 다르게 해 어느 값을 사용하는지 구분한다.
            rect: RectWire {
                x: 0.0,
                y: 0.0,
                width: 999.0,
                height: 999.0,
            },
            cursor_rect: cursor,
        }
    }

    #[test]
    fn ime_cursor_area_offsets_by_the_content_origin() {
        let origin = PhysicalRect {
            x: PhysicalPx(100.0),
            y: PhysicalPx(200.0),
            width: PhysicalPx(300.0),
            height: PhysicalPx(150.0),
        };
        let got = mesh_ime_cursor_area(
            origin,
            &ime(RectWire {
                x: 10.0,
                y: 20.0,
                width: 1.0,
                height: 18.0,
            }),
            1.0,
        );
        assert_eq!(got.x, PhysicalPx(110.0));
        assert_eq!(got.y, PhysicalPx(220.0));
        assert_eq!(got.width, PhysicalPx(1.0));
        assert_eq!(got.height, PhysicalPx(18.0));
    }

    // 이미 물리 좌표인 origin에 배율을 다시 곱하지 않는지 검사한다.
    #[test]
    fn ime_cursor_area_scales_only_the_local_rect() {
        let origin = PhysicalRect {
            x: PhysicalPx(100.0),
            y: PhysicalPx(200.0),
            width: PhysicalPx(600.0),
            height: PhysicalPx(300.0),
        };
        let got = mesh_ime_cursor_area(
            origin,
            &ime(RectWire {
                x: 10.0,
                y: 20.0,
                width: 2.0,
                height: 16.0,
            }),
            2.0,
        );
        assert_eq!(got.x, PhysicalPx(120.0));
        assert_eq!(got.y, PhysicalPx(240.0));
        assert_eq!(got.width, PhysicalPx(4.0));
        assert_eq!(got.height, PhysicalPx(32.0));
        assert_ne!(got.x, PhysicalPx(220.0));
    }

    #[test]
    fn ime_cursor_area_follows_the_caret_not_the_widget() {
        let origin = PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(400.0),
            height: PhysicalPx(100.0),
        };
        let got = mesh_ime_cursor_area(
            origin,
            &ime(RectWire {
                x: 250.0,
                y: 8.0,
                width: 1.0,
                height: 18.0,
            }),
            1.0,
        );
        assert_eq!(got.x, PhysicalPx(250.0));
        assert_ne!(got.x, PhysicalPx(0.0));
        assert_ne!(got.width, PhysicalPx(999.0));
    }
}
