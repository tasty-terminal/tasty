//! IPC 서버와 포트 파일 설정, 부팅 초기에 선점한 웹훅 소켓을 보관한다.

use crate::adapters::production::tcp_ipc_server::TcpIpcServer;
use crate::ipc::server::IpcWaker;
use crate::ports::ipc_server::IpcServerPort;
use tasty_ipc::host_call::HostIpcInjector;
use tasty_ipc::stream_hub::StreamContext;

pub(crate) struct Hub {
    #[cfg(feature = "gui")]
    pub(crate) reverse_mirrors:
        std::collections::HashMap<u32, crate::app::attach::attach_client::offers::ReverseMirror>,
    #[cfg(feature = "gui")]
    pub(crate) reverse_connection: Option<crate::app::attach::attach_client::offers::Incoming>,
    pub ipc_server: Option<Box<dyn IpcServerPort>>,
    pub port_file: Option<String>,
    /// 부팅 초기에 선점한 웹훅 소켓. IPC가 열린 뒤 리스너를 시작할 때 꺼낸다.
    pub webhook: Option<crate::webhook::Reservation>,
}

impl Hub {
    pub(crate) fn new(port_file: Option<String>) -> Self {
        Self {
            #[cfg(feature = "gui")]
            reverse_mirrors: Default::default(),
            #[cfg(feature = "gui")]
            reverse_connection: None,
            ipc_server: None,
            port_file,
            webhook: None,
        }
    }

    /// 서버와 같은 명령 큐를 쓰는 injector를 반환한다. 시작 실패는 None이다.
    /// waker와 연결 통계는 GUI·headless 호출자가 주입한다.
    pub(crate) fn start_ipc(
        &mut self,
        ipc_waker: IpcWaker,
        stream_ctx: StreamContext,
        connections: std::sync::Arc<tasty_telemetry::ConnectionStats>,
    ) -> Option<HostIpcInjector> {
        match TcpIpcServer::start_with_port_file(
            self.port_file.take(),
            Some(ipc_waker.clone()),
            stream_ctx,
            connections,
        ) {
            Ok(ipc) => {
                tracing::info!("IPC server started on port {}", ipc.port());
                // 작업 스레드가 남긴 알림도 IPC와 같은 깨우기로 메인 루프에 전달한다.
                crate::system_notice::install_waker(ipc_waker.clone());
                // 소켓 요청과 내부 요청이 같은 큐의 바이트 한도를 공유해야 한다.
                let injector = HostIpcInjector::new(ipc.command_sender(), ipc_waker)
                    .with_admission(ipc.admission());
                self.ipc_server = Some(Box::new(ipc));
                Some(injector)
            }
            Err(e) => {
                tracing::warn!("Failed to start IPC server: {}", e);
                None
            }
        }
    }
}
