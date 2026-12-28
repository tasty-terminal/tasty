//! handshake v2 attach 링크 위의 프레임 연결(거는 쪽).
//!
//! 링크는 [`crate::remote_link::dial_link`]가 연다. 이 타입은 순서 채널의 reader·writer와 링크를
//! 함께 쥔다. 링크를 버리면 라이브러리가 채널을 양방향으로 닫으므로, 연결을 쓰는 동안 링크가
//! 살아 있어야 한다. Ping 송신과 읽기 시간 제한은 라이브러리 채널이 맡는다.

pub mod reverse;
use std::io;
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Result, bail};

use crate::remote_link::{
    self, AttachOptions, AttachTarget, AttemptCancel, ChannelConfig, ChannelReader, ChannelWriter,
    DialConfig, EndReason, Endpoint, Link, LinkCloser, LinkError, RawChannel,
};
use crate::stream::{StreamFrame, StreamTag};

/// attach 링크의 순서 채널 연결.
pub struct StreamConnection {
    reader: ChannelReader,
    writer: StreamWriter,
    /// handshake로 연 링크. [`StreamConnection::from_framed`]로 만든 연결(시험·도구)은 없다.
    link: Option<Arc<Mutex<Link>>>,
    closer: LinkCloser,
}

impl StreamConnection {
    /// `endpoint`에 `target` attach 링크를 열고 ACK의 연결 번호를 돌려준다. surface·workspace
    /// attach면 ACK 다음의 attached/attach_error Control을 따로 읽어야 한다.
    pub fn open(
        endpoint: &Endpoint,
        config: &DialConfig,
        target: AttachTarget,
        cancel: &AttemptCancel,
    ) -> Result<(Self, u32)> {
        let link = remote_link::dial_link(endpoint, config, target, cancel)?;
        Self::from_link(link)
    }

    /// 이미 연 첫 채널로 `target` attach 링크를 연다. [`Self::open`]과 같고 `options`를 함께 싣는다.
    pub fn open_on(
        connection: remote_link::Connection,
        config: &DialConfig,
        target: AttachTarget,
        options: &AttachOptions,
        cancel: &AttemptCancel,
    ) -> Result<(Self, u32)> {
        let link = remote_link::dial_link_on(connection, config, target, options, cancel)?;
        Self::from_link(link)
    }

    /// handshake 상대가 밝힌 인스턴스 ID(대조용 원문). handshake 없이 감싼 연결은 없다.
    pub fn peer_instance_id(&self) -> Option<String> {
        let link = self.link.as_ref()?;
        let link = link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(link.peer().instance_id().to_string())
    }

    /// 열린 링크에서 순서 채널을 꺼낸다.
    pub fn from_link(mut link: Link) -> Result<(Self, u32)> {
        let Some((reader, writer)) = link.take_ordered() else {
            bail!("the attach link has no ordered channel");
        };
        let client_id = link.client_id().unwrap_or(0);
        let closer = link.closer();
        Ok((
            Self {
                reader,
                writer: StreamWriter::new(writer, closer.clone()),
                link: Some(Arc::new(Mutex::new(link))),
                closer,
            },
            client_id,
        ))
    }

    /// handshake 없이 채널을 프레임 연결로 감싼다. 상대를 스스로 확인한 채널(시험·도구)에만 쓴다.
    /// bulk 채널은 열 수 없다.
    pub fn from_framed(channel: RawChannel, config: &ChannelConfig) -> Result<Self> {
        let framed = channel.framed(config)?;
        Ok(Self {
            reader: framed.reader,
            writer: StreamWriter::new(framed.writer, framed.closer.clone()),
            link: None,
            closer: framed.closer,
        })
    }

    /// 다른 스레드에서 쓸 수 있는 writer 사본. 같은 채널에 쓴다.
    pub fn writer(&self) -> StreamWriter {
        self.writer.clone()
    }

    /// 이 링크 아래에 bulk 채널을 여는 손잡이. 링크를 살려 두지 않는다.
    pub fn bulk_opener(&self) -> BulkOpener {
        BulkOpener(
            self.link.as_ref().map(Arc::downgrade).unwrap_or_default(),
            Some(self.writer.clone()),
        )
    }

    /// 링크의 닫개. 막힌 읽기를 깨우거나 링크를 강제로 끝낼 때 쓴다.
    pub fn closer(&self) -> LinkCloser {
        self.closer.clone()
    }

    /// 링크 소유권. 연결을 reader와 writer로 나눠 여러 스레드에 줄 때, 이것을 쥔 쪽이 끝까지
    /// 들고 있다가 버린다. 버리면 링크가 양방향으로 닫힌다.
    pub fn into_parts(self) -> (ChannelReader, StreamWriter, LinkHold) {
        (
            self.reader,
            self.writer.clone(),
            LinkHold {
                writer: self.writer.clone(),
                link: self.link,
                closer: self.closer,
            },
        )
    }

    /// 프레임 하나를 쓴다.
    pub fn send(&mut self, tag: StreamTag, payload: &[u8]) -> Result<()> {
        self.writer.send(tag, payload)?;
        Ok(())
    }

    /// 다음 프레임(Ping 제외)을 기다린다.
    pub fn recv(&mut self) -> Result<StreamFrame> {
        Ok(self.reader.read_frame()?)
    }

    /// 서버에 정상 종료를 알린다.
    pub fn detach(&mut self) -> Result<()> {
        self.send(StreamTag::Detach, &[])
    }
}

/// [`StreamConnection::into_parts`]의 링크 소유권. 버리면 링크가 닫힌다.
pub struct LinkHold {
    writer: StreamWriter,
    link: Option<Arc<Mutex<Link>>>,
    closer: LinkCloser,
}

impl LinkHold {
    pub fn closer(&self) -> LinkCloser {
        self.closer.clone()
    }

    pub fn bulk_opener(&self) -> BulkOpener {
        BulkOpener(
            self.link.as_ref().map(Arc::downgrade).unwrap_or_default(),
            Some(self.writer.clone()),
        )
    }

    /// 링크의 모든 채널을 양방향으로 닫고 막힌 읽기를 깨운다.
    pub fn close_both(&self) {
        self.closer.force_close(EndReason::Forced);
    }
}

/// 한 채널의 writer를 여러 스레드가 나눠 쓴다. 쓰기 쪽 닫기(`shutdown_write`)도 여기서 한다.
#[derive(Clone)]
pub struct StreamWriter {
    inner: Arc<Mutex<ChannelWriter>>,
    closer: LinkCloser,
}

impl StreamWriter {
    pub fn new(writer: ChannelWriter, closer: LinkCloser) -> Self {
        Self {
            inner: Arc::new(Mutex::new(writer)),
            closer,
        }
    }

    /// 프레임 하나를 쓰고 flush한다.
    pub fn send(&self, tag: StreamTag, payload: &[u8]) -> io::Result<()> {
        self.lock().write_frame(tag, payload)
    }

    /// 지금까지 쓴 프레임 뒤에 보내는 방향을 닫는다. 상대는 남은 프레임을 다 읽은 뒤 EOF를 본다.
    pub fn shutdown_write(&self) -> io::Result<()> {
        self.lock().half_close()
    }

    /// 링크의 모든 채널을 양방향으로 닫고 막힌 읽기를 깨운다.
    pub fn close_both(&self) {
        self.closer.force_close(EndReason::Forced);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ChannelWriter> {
        // 쓰기 도중 panic한 스레드가 있어도 채널 상태는 라이브러리가 지킨다.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 부모 attach 링크 아래에 bulk 채널을 연다. 부모가 끝났으면 열지 않는다. 기본값은 부모가 없다.
#[derive(Clone, Default)]
pub struct BulkOpener(Weak<Mutex<Link>>, Option<StreamWriter>);

impl BulkOpener {
    /// `workspace`로 가는 bulk 채널. 부모 링크가 이미 끝났으면 오류다.
    pub fn open(&self, workspace: u32, cancel: &AttemptCancel) -> Result<BulkConnection> {
        let Some(owner) = self.0.upgrade() else {
            bail!("the parent attach link has ended");
        };
        // 링크는 Sync가 아니라 잠가서 연다. bulk 열기는 드물고 순서 채널은 잠그지 않는다.
        let link = owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(parent) = link.client_id() else {
            bail!("the parent attach link has no connection number");
        };
        if link.peer().holder() == Some(remote_link::Holder::Acceptor) && link.peer().local_holds()
        {
            if AttachTarget::parse(link.ext()).ok() != Some(AttachTarget::Workspace(workspace)) {
                bail!("not an offered workspace")
            }
            drop(link);
            drop(owner);
            return reverse::request(
                self.1
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("no parent writer"))?,
                remote_link::BulkTarget { workspace, parent },
                cancel,
                &self.0,
            );
        }
        let ext = remote_link::bulk_ext(remote_link::BulkTarget { workspace, parent });
        let channel = link
            .open_bulk_with_cancel(Some(&ext), cancel)
            .map_err(LinkError::from)?;
        Ok(BulkConnection {
            reader: channel.reader,
            writer: channel.writer,
            closer: channel.closer,
        })
    }
}

/// 부모 링크 아래의 bulk 채널. 부모가 끝나면 함께 닫힌다.
pub struct BulkConnection {
    reader: ChannelReader,
    writer: ChannelWriter,
    closer: LinkCloser,
}

impl BulkConnection {
    pub fn send(&mut self, tag: StreamTag, payload: &[u8]) -> Result<()> {
        self.writer.write_frame(tag, payload)?;
        Ok(())
    }

    pub fn recv(&mut self) -> Result<StreamFrame> {
        Ok(self.reader.read_frame()?)
    }

    pub fn detach(&mut self) -> Result<()> {
        self.send(StreamTag::Detach, &[])
    }

    pub fn closer(&self) -> LinkCloser {
        self.closer.clone()
    }
}
