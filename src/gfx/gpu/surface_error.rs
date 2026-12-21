//! 화면 텍스처를 얻지 못한 까닭. wgpu가 오류 타입 대신 상태 열거를 돌려주므로 여기서 오류로 옮긴다.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceError {
    Timeout,
    /// 창이 가려져 있다(최소화, 다른 창 뒤). 오류가 아니라 이번 프레임을 건너뛸 까닭이다.
    Occluded,
    Outdated,
    Lost,
    // wgpu 30은 메모리 부족을 알리지 않는다. debug 빌드의 오류 주입만 이 값을 만든다.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    OutOfMemory,
    Other,
    /// 표면의 복구 상태가 아직 다시 시도하지 말라고 했다. 획득하지 않았다.
    Waiting,
    /// 획득하며 표면을 다시 구성해 크기가 바뀌었다. 옛 크기로 만든 프레임을 그리지 않았다.
    SizeChanged,
}

impl std::fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Timeout => "A timeout was encountered while trying to acquire the next frame",
            Self::Occluded => "The window is occluded",
            Self::Outdated => "The underlying surface has changed, and therefore the swap chain must be updated",
            Self::Lost => "The swap chain has been lost and needs to be recreated",
            Self::OutOfMemory => "There is no more memory left to allocate a new frame",
            Self::Other => "Acquiring a texture failed with a generic error. Check error callbacks for more information",
            Self::Waiting => "The surface is waiting for its next recovery attempt",
            Self::SizeChanged => "The surface changed size after the frame was laid out",
        })
    }
}

impl std::error::Error for SurfaceError {}

/// 다음 화면 텍스처를 얻는다.
pub(crate) fn acquire(surface: &wgpu::Surface<'_>) -> Result<wgpu::SurfaceTexture, SurfaceError> {
    use wgpu::CurrentSurfaceTexture as Current;
    match surface.get_current_texture() {
        Current::Success(texture) | Current::Suboptimal(texture) => Ok(texture),
        Current::Timeout => Err(SurfaceError::Timeout),
        Current::Occluded => Err(SurfaceError::Occluded),
        Current::Outdated => Err(SurfaceError::Outdated),
        Current::Lost => Err(SurfaceError::Lost),
        Current::Validation => Err(SurfaceError::Other),
    }
}
