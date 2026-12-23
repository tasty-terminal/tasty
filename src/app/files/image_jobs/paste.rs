//! 로컬 터미널 이미지 붙여넣기. PNG 파일 저장은 worker 가 하고, 경로 입력은 완료 시 원 대상을
//! 다시 확인한 App 이 한다. 원격 mirror 의 이미지 붙여넣기는 `image_upload` 가 따로 맡는다.

use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineId;
use crate::runtime::surfaces::surface_binding::SurfaceBinding;
use tasty_utils::local_path::LocalPathExt as _;

/// 붙여넣기 시점에 고정한 저장 요청. engine 이 App 에 넘기기 전까지 들고 있는 값이다.
#[derive(Clone, Debug)]
pub(crate) struct PendingImageSave {
    pub(crate) target: SurfaceBinding,
    /// 실패·포화 안내를 표시할 View. 경로 입력 여부에는 쓰지 않는다.
    pub(crate) origin_view: std::sync::Weak<()>,
    pub(crate) bracketed: bool,
    pub(crate) file_name: String,
    pub(crate) png_bytes: Vec<u8>,
    /// 연속 캡처 대기열의 붙여넣기. 바이트 대신 원본 파일의 사본을 저장한다.
    pub(crate) queue_ticket: Option<crate::app::screenshot::screenshot_queue::run::QueueTicket>,
}

/// worker 가 저장을 마친 결과. 경로를 전달하지 않고 버리면 임시 디렉터리와 파일이 지워진다.
pub(crate) struct SavedPaste {
    pub(crate) engine: EngineId,
    pub(crate) request: PasteRequest,
    pub(crate) file: Result<SavedFile, String>,
}

/// 저장 요청에서 바이트를 뺀 나머지. 완료 때 대상 확인과 안내에 쓴다.
pub(crate) struct PasteRequest {
    pub(crate) target: SurfaceBinding,
    pub(crate) origin_view: std::sync::Weak<()>,
    /// 번호표가 없는 붙여넣기만 쓴다. 대기열 붙여넣기는 입력 직전의 터미널 모드를 읽는다.
    pub(crate) bracketed: bool,
    pub(crate) queue_ticket: Option<crate::app::screenshot::screenshot_queue::run::Ticket>,
}

/// 요청마다 따로 만든 임시 디렉터리 안의 PNG. 같은 파일명의 붙여넣기가 서로 덮어쓰지 않는다.
pub(crate) struct SavedFile {
    directory: tempfile::TempDir,
    path: std::path::PathBuf,
}

impl SavedFile {
    #[cfg(test)]
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
}

/// worker 에서 실행한다. 디렉터리 생성과 파일 쓰기는 GUI 호출 스택에서 하지 않는다.
pub(crate) fn save(file_name: &str, png_bytes: &[u8]) -> Result<SavedFile, String> {
    let directory = tempfile::Builder::new()
        .prefix("tasty-clipboard-")
        .tempdir()
        .map_err(|error| format!("clipboard image directory creation failed: {error}"))?;
    let path = directory.path().join_local(file_name);
    std::fs::write(&path, png_bytes)
        .map_err(|error| format!("clipboard image save failed: {error}"))?;
    Ok(SavedFile { directory, path })
}

/// worker 에서 실행한다. 대기열 원본은 저장소가 계속 소유하므로 요청마다 사본을 만든다.
pub(crate) fn save_copy(file_name: &str, source: &std::path::Path) -> Result<SavedFile, String> {
    let directory = tempfile::Builder::new()
        .prefix("tasty-clipboard-")
        .tempdir()
        .map_err(|error| format!("clipboard image directory creation failed: {error}"))?;
    let path = directory.path().join_local(file_name);
    std::fs::copy(source, &path).map_err(|error| format!("capture image copy failed: {error}"))?;
    Ok(SavedFile { directory, path })
}

/// 경로 입력 결과.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PasteDelivery {
    /// 원 터미널에 경로를 입력했다. 받는 셸이 나중에 읽으므로 파일을 남긴다.
    Delivered,
    /// 원 터미널이 닫혔거나 같은 번호의 새 터미널로 바뀌었다. 파일은 회수했다.
    TargetRetired,
    /// 다른 client 가 그 터미널을 점유하고 있다. 파일은 회수했다.
    HardOccupied,
    /// 터미널 입력 경로가 쓰기를 받지 않았다(대기열 붙여넣기만 판정한다). 파일은 회수했다.
    InputClosed,
    /// 붙여넣기를 시작한 창이 닫혔다(대기열 붙여넣기만 판정한다). 파일은 회수했다.
    OriginClosed,
    /// 그 터미널을 최소화했다. 파일은 회수했다.
    Minimized,
}

/// 대기열 번호표의 결과. 입력 경로가 쓰기를 받았을 때만 받아진 것이다.
pub(crate) fn ticket_outcome(
    delivery: &PasteDelivery,
) -> crate::app::screenshot::screenshot_queue::run::TicketOutcome {
    use crate::app::screenshot::screenshot_queue::run::{PasteRejection, TicketOutcome};
    match delivery {
        PasteDelivery::Delivered => TicketOutcome::Accepted,
        PasteDelivery::TargetRetired => TicketOutcome::Rejected(PasteRejection::TargetRetired),
        PasteDelivery::HardOccupied => TicketOutcome::Rejected(PasteRejection::HardOccupied),
        PasteDelivery::Minimized => TicketOutcome::Rejected(PasteRejection::Unsupported),
        PasteDelivery::InputClosed => TicketOutcome::Rejected(PasteRejection::InputClosed),
        PasteDelivery::OriginClosed => TicketOutcome::Rejected(PasteRejection::Shutdown),
    }
}

/// 경로를 입력하고, 대기열 붙여넣기면 그 번호표의 결과를 돌려준다. 경로를 입력하지 못한 파일은 여기서
/// 버려져 회수된다. `engine`이 None이면 저장하거나 기다리는 동안 engine이 끝난 것이다.
pub(crate) fn finish(
    engine: Option<&mut EngineMut<'_>>,
    request: &PasteRequest,
    file: SavedFile,
) -> Option<crate::app::screenshot::screenshot_queue::run::TicketEnd> {
    use crate::app::screenshot::screenshot_queue::run::{PasteRejection, TicketEnd, TicketOutcome};
    let outcome = match engine {
        Some(engine) => {
            let delivery = deliver(engine, request, file);
            if delivery != PasteDelivery::Delivered {
                tracing::debug!(
                    ?delivery,
                    "clipboard image path not delivered; file removed"
                );
            }
            ticket_outcome(&delivery)
        }
        None => {
            tracing::debug!("clipboard image saved after its engine retired; file removed");
            TicketOutcome::Rejected(PasteRejection::Shutdown)
        }
    };
    request
        .queue_ticket
        .map(|ticket| TicketEnd { ticket, outcome })
}

/// 저장·업로드를 마친 이미지 경로를 `surface` 본문에 넣는지. 최소화한 대상에는 넣지 않는다. 로컬 저장 완료와 mirror
/// 업로드 완료가 같은 판정을 쓴다.
pub(crate) fn takes_finished_path(live: &crate::core::live::LiveDomainState, surface: u32) -> bool {
    !live.suppresses_body_input(surface)
}

/// 원 대상의 세대와 현재 점유를 다시 확인한 뒤에만 경로를 입력한다.
pub(crate) fn deliver(
    engine: &mut EngineMut<'_>,
    request: &PasteRequest,
    file: SavedFile,
) -> PasteDelivery {
    let surface = request.target.surface_id();
    if request.queue_ticket.is_some()
        && crate::app::screenshot::screenshot_queue::run::origin_closed(&request.origin_view)
    {
        // 창이 닫혀도 그 engine과 터미널은 남아 있을 수 있다. 대기열 붙여넣기는 그 창의 일이라 쓰지 않는다.
        return PasteDelivery::OriginClosed;
    }
    if !request.target.current(&engine.as_ref()) {
        return PasteDelivery::TargetRetired;
    }
    if engine.live.occupancy.is_hard_occupied(surface) {
        return PasteDelivery::HardOccupied;
    }
    if !takes_finished_path(engine.live, surface) {
        return PasteDelivery::Minimized;
    }
    let Some(terminal) = engine.runtime.terminals.get_mut(surface) else {
        return PasteDelivery::TargetRetired;
    };
    if request.queue_ticket.is_some() {
        // 대기열 붙여넣기는 이 순간의 터미널 모드로 감싸고 입력 경로의 접수 결과를 본다.
        let path = file.path.to_string_lossy();
        let text = if terminal.bracketed_paste() {
            format!("\x1b[200~{path}\x1b[201~")
        } else {
            path.into_owned()
        };
        if terminal.try_send_key_with_ack(&text).is_err() {
            return PasteDelivery::InputClosed;
        }
    } else {
        let mut bytes = Vec::new();
        if request.bracketed {
            bytes.extend_from_slice(b"\x1b[200~");
        }
        bytes.extend_from_slice(file.path.to_string_lossy().as_bytes());
        if request.bracketed {
            bytes.extend_from_slice(b"\x1b[201~");
        }
        terminal.send_bytes(&bytes);
    }
    // 이유: 받는 셸은 이 입력 뒤에 파일을 읽는다. 언제 읽을지 알 수 없어 운영체제의 임시 폴더 정리 때까지 남긴다.
    drop(file.directory.keep());
    PasteDelivery::Delivered
}
