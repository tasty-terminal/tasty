//! `View` trait — 엔진이 관리하는 render target 의 추상화.
//!
//! ```text
//! View (sealed trait)
//! ├── ModalView (supertrait)  — Settings, SetupWizard, Quit, Plugins, Accounts
//! ├── MainView                — 사이드바/워크스페이스 호스팅 (View + Sealed 직접 구현)
//! ├── NetworkView              — Modeless 네트워크 창
//! └── PresetView               — Modeless 에디터 (View + Sealed 직접 구현)
//! ```
//!
//! 구현체는 ViewBase로 공통 필드를 공유한다. 외부 크레이트는 View를 구현할 수 없다.
//! 모달은 ModalView를, MainView, NetworkView와 PresetView는 View와 sealed::Sealed를 구현한다.

/// Sealed 모듈 — 외부에서 `View` 를 직접 구현하지 못하게 차단한다.
/// 모달 계열은 `ModalView` supertrait 를 경유하고, 그 외 구현체는 `View` +
/// `sealed::Sealed` 를 직접 구현한다.
pub(crate) mod sealed {
    pub(crate) trait Sealed {}
}

use winit::event::WindowEvent;

use crate::view::repaint::RepaintSource;
use crate::view::{MainView, ViewAction, ViewBase, ViewCtx};

/// 새 보조 창의 첫 프레임을 요청한다.
/// Windows는 숨긴 창에 RedrawRequested가 오지 않아 직접 한 번 렌더링한 뒤 표시한다.
pub(crate) fn present_first_frame(view: &mut impl View) {
    #[cfg(windows)]
    view.render();
    #[cfg(not(windows))]
    view.mark_dirty();
}

/// 모든 View 타입이 공유하는 최상위 트레잇.
///
/// 모달 계열은 `ModalView` 를 구현하라. 그 외(`MainView`/`PresetView` 등)는 `View`
/// 를 직접 구현하면 된다. 각 구현체는 `impl sealed::Sealed for MyView {}` 를
/// 별도로 추가해야 한다.
pub(crate) trait View: sealed::Sealed + std::any::Any {
    fn base(&self) -> &ViewBase;
    fn base_mut(&mut self) -> &mut ViewBase;

    fn handle_event(&mut self, event: WindowEvent, ctx: &mut ViewCtx<'_>) -> ViewAction;
    fn render(&mut self);

    fn poll_directory_reads(&mut self, _reader: &mut dyn crate::ports::directory::DirectoryReader) {
    }

    /// 팝업 관리자를 가진 별도 창의 GPU 와 관리자. 사건 입구(`judged_window_event`, 별도 창 debug 키 주입)가 끊기·결속·
    /// Esc 적용에 쓴다. 관리자가 없는 창은 `None` 이다.
    fn window_input(
        &mut self,
    ) -> Option<(
        &mut crate::gpu::GpuState,
        &mut crate::adapters::ui::popup::PopupManager,
    )> {
        None
    }

    /// MainView 다운캐스트. MainView가 아니면 `None`.
    fn as_main(&self) -> Option<&MainView> {
        self.as_any().downcast_ref::<MainView>()
    }
    fn as_main_mut(&mut self) -> Option<&mut MainView> {
        self.as_any_mut().downcast_mut::<MainView>()
    }

    /// 작업 공간을 가진 창(MainView)의 역할. 모달·preset 같은 다른 창은 `None`이다. 창을 고르거나 세는 자리는
    /// `as_main()` 대신 이 값과 `crate::view::main::role::RoleScope`로 범위를 밝힌다.
    fn window_role(&self) -> Option<crate::view::main::role::WindowRole> {
        self.as_main().map(MainView::role)
    }

    /// `scope`에 드는 작업 공간 창이면 그 MainView. 여러 창 가운데 하나를 고르는 자리는 `as_main()` 대신 이것으로
    /// 범위를 밝힌다.
    fn main_in(&self, scope: crate::view::main::role::RoleScope) -> Option<&MainView> {
        self.as_main()
            .filter(|main| scope.admits(Some(main.role())))
    }
    fn main_in_mut(&mut self, scope: crate::view::main::role::RoleScope) -> Option<&mut MainView> {
        self.as_main_mut()
            .filter(|main| scope.admits(Some(main.role())))
    }

    /// 역할이 Main인 MainView. 디스플레이 윈도우는 `None`이다.
    // 쓰는 곳은 Linux gui 시험(window_access_role_tests)뿐이다. 그 밖의 조합에서는 아직 부르는 곳이 없다.
    #[cfg_attr(
        not(all(test, target_os = "linux", feature = "gui")),
        expect(
            dead_code,
            reason = "no caller needs a main-only MainView borrow until display windows open"
        )
    )]
    fn as_main_window(&self) -> Option<&MainView> {
        self.main_in(crate::view::main::role::RoleScope::MainOnly)
    }

    /// `std::any::Any` 다운캐스트용.
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;

    /// 사용자 입력에 따른 redraw 요청. 출력·애니메이션은 mark_dirty_from으로 분류한다.
    fn mark_dirty(&mut self) {
        self.mark_dirty_from(RepaintSource::Interactive);
    }

    /// 요청 원인에 따라 redraw를 미루되 dirty는 즉시 설정한다. 규칙은 [`ViewBase::mark_dirty_from`]과 같다.
    fn mark_dirty_from(&mut self, source: RepaintSource) {
        self.base_mut().mark_dirty_from(source);
    }
}
