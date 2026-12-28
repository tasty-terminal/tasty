use super::*;

impl PreparedConnection {
    /// 다음 자동 연결이 이을 이 연결의 번호와 서버. 서버 인스턴스를 모르면 이을 수 없어 없다.
    pub fn resume_claim(&self) -> Option<remote_link::ResumeClaim> {
        self.server_instance
            .map(|instance| remote_link::ResumeClaim {
                client: self.client_id,
                instance,
                explicit: false,
            })
    }

    pub fn connect(
        cancel: super::super::outbound::AttemptToken,
        mut endpoint: AttachEndpoint,
        workspace: u32,
        options: &remote_link::AttachOptions,
        wake: Arc<dyn Fn() + Send + Sync>,
        decode: fn(&[u8]) -> Option<MirrorEvent>,
        heartbeat_timeout: std::time::Duration,
    ) -> anyhow::Result<Self> {
        let handshake = attach_handshake(
            &mut endpoint,
            workspace,
            options,
            "remote pending connection",
            &cancel,
            heartbeat_timeout,
        )?;
        let identity = endpoint.verified.take();
        let mut prepared = Self::start(
            handshake,
            endpoint.port,
            endpoint.into_endpoint(),
            workspace,
            wake,
            decode,
            heartbeat_timeout,
        );
        prepared.transport.offer_key = identity;
        Ok(prepared)
    }

    /// Called off the UI thread only after the accepting user approved the link.
    /// No outgoing endpoint is synthesized for an inbound mirror.
    pub fn from_offer(
        link: remote_link::Link,
        wake: Arc<dyn Fn() + Send + Sync>,
        decode: fn(&[u8]) -> Option<MirrorEvent>,
        heartbeat_timeout: std::time::Duration,
    ) -> anyhow::Result<Self> {
        if !link.peer().local_holds() || link.peer().holder() != Some(remote_link::Holder::Acceptor)
        {
            anyhow::bail!("expected an accepted reverse link");
        }
        let target = AttachTarget::parse(link.ext());
        let Ok(AttachTarget::Workspace(workspace) | AttachTarget::Surface(workspace)) = target
        else {
            anyhow::bail!("expected a workspace offer");
        };
        let (conn, client_id) = StreamConnection::from_link(link)?;
        let handshake = receive_descriptor(conn, client_id, "reverse workspace", Some(workspace))?;
        if let Ok(AttachTarget::Surface(id)) = target
            && !matches!(handshake.surfaces.as_slice(),[surface] if surface["role"]=="terminal" && surface["remote_id"].as_u64()==Some(u64::from(id)))
        {
            anyhow::bail!("single terminal descriptor does not match the offer");
        }
        Ok(Self::start(
            handshake,
            SSH_ENDPOINT_PORT,
            None,
            workspace,
            wake,
            decode,
            heartbeat_timeout,
        ))
    }

    fn start(
        handshake: AttachHandshake,
        port: u16,
        endpoint: Option<Endpoint>,
        workspace: u32,
        wake: Arc<dyn Fn() + Send + Sync>,
        decode: fn(&[u8]) -> Option<MirrorEvent>,
        heartbeat_timeout: std::time::Duration,
    ) -> Self {
        let AttachHandshake {
            conn,
            client_id,
            server_instance,
            write_half,
            name,
            surfaces,
            tree,
            resize_acks,
            input_acks,
            paste_receipts,
            favorite_support,
            explorer_write,
            workspace_close,
            split_placement,
            file_workspace,
            agent_children,
            graph_hop,
            graph_hop_workflow,
            terminal_read,
            file_download,
            inherit_cwd,
            mesh_edit_relay,
            mesh_input_chunks,
            notification_sounds,
            resize_redraw,
            win32_console_input,
            path_syntax,
            html,
        } = handshake;
        let (reader_half, _writer, control) = conn.into_parts();
        let (frame_tx, frame_rx) = super::super::connection::channel();
        frame_tx.enable_input_receipts(input_acks);
        frame_tx.enable_paste_receipts(paste_receipts);
        frame_tx.set_win32_console_input(win32_console_input);
        let end = Arc::new(TransportEnd::new());
        frame_tx.bind_failure(end.clone(), wake.clone());
        let output = MirrorOutbox::new(frame_tx.epoch());
        let detach_sent = Arc::new(AtomicBool::new(false));
        let reader_finished = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let reader_probe = ReaderProbe {
            recv_entries: Arc::default(),
            finished: reader_finished.clone(),
            ended_at: Arc::default(),
            first_recv_at: Arc::default(),
            end_os_error: Arc::default(),
        };
        let writer = spawn_attach_write_thread(
            write_half,
            frame_rx,
            AttachWriterEnd {
                transport_end: end.clone(),
                detach_sent: detach_sent.clone(),
                reader_finished: reader_finished.clone(),
                reader_wait_cap: heartbeat_timeout,
                #[cfg(test)]
                seams: WriterSeams::default(),
            },
            wake.clone(),
            "",
        );
        let reader = spawn_attach_reader_thread(
            reader_half,
            output.clone(),
            frame_tx.clone(),
            wake,
            decode,
            AttachReaderEnd {
                remote_workspace: workspace,
                heartbeat_timeout,
                detach_sent,
                transport_end: end.clone(),
                finished: reader_finished,
                #[cfg(test)]
                gate: None,
                #[cfg(test)]
                probe: Some(reader_probe.clone()),
            },
        );
        let workers = ConnectionWorkers::new(control, vec![writer, reader]);
        Self {
            port,
            remote_workspace: workspace,
            client_id,
            server_instance,
            name,
            surfaces,
            tree,
            resize_acks,
            transport: super::super::client_session::ClientTransport {
                offer_key: None,
                offer_queries: Vec::new(),
                workers,
                output,
                end,
                frame_tx,
                endpoint,
                favorite_support,
                favorites_requested: None,
                explorer_write,
                workspace_close,
                split_placement,
                file_workspace,
                agent_children,
                graph_hop,
                graph_hop_workflow,
                terminal_read,
                file_download,
                inherit_cwd,
                mesh_edit_relay,
                mesh_input_chunks,
                notification_sounds,
                resize_redraw,
                path_syntax,
                agent_hello_sent: false,
                explorer_inbox: Vec::new(),
                html,
                #[cfg(test)]
                reader_probe,
            },
        }
    }
}
