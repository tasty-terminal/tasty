//! 버릴 때 앱을 끝내지 않는 표면.

use std::ops::Deref;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// 창이나 오버레이의 wgpu 표면.
///
/// 이미지를 획득한 뒤 present하기 전에 device를 잃으면 wgpu 30은 그 이미지를 돌려주지 않는다. present와
/// discard가 잃은 device에서 바로 돌아오기 때문이다. 그 표면을 버리면 Vulkan backend가 아직 쓰는
/// semaphore를 보고 패닉한다. 표면은 device를 잃은 창을 옮기거나 닫을 때 버리므로, 패닉을 여기서 막지
/// 않으면 모든 세션이 함께 끝난다. swapchain은 패닉이 풀리는 동안 회수된다.
pub(crate) struct WindowSurface(Option<wgpu::Surface<'static>>);

impl From<wgpu::Surface<'static>> for WindowSurface {
    fn from(surface: wgpu::Surface<'static>) -> Self {
        Self(Some(surface))
    }
}

impl Deref for WindowSurface {
    type Target = wgpu::Surface<'static>;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("the surface is taken only on drop")
    }
}

impl Drop for WindowSurface {
    fn drop(&mut self) {
        let surface = self.0.take();
        if catch_unwind(AssertUnwindSafe(|| drop(surface))).is_err() {
            tracing::warn!("a window surface was dropped with an image that wgpu never released");
        }
    }
}
