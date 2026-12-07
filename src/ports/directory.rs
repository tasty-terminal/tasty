//! One local listing belongs to the picker that requested it. Dropping its receipt
//! disconnects the worker's reply, including when a picker revisits the same path.
use crate::core::fs_list::DirEntryInfo;
use std::{io, path::PathBuf, sync::mpsc};

pub(crate) struct DirectoryRequest {
    pub(crate) path: PathBuf,
    pub(crate) reply: mpsc::SyncSender<io::Result<Vec<DirEntryInfo>>>,
}

pub(crate) trait DirectoryReader {
    /// Return the original request when the worker pool has no room this round.
    fn submit_directory(&mut self, request: DirectoryRequest) -> Result<(), DirectoryRequest>;
}

pub(crate) struct DirectoryRead {
    pending: Option<DirectoryRequest>,
    result: mpsc::Receiver<io::Result<Vec<DirEntryInfo>>>,
}

impl DirectoryRead {
    pub(crate) fn new(path: PathBuf) -> Self {
        let (reply, result) = mpsc::sync_channel(1);
        Self {
            pending: Some(DirectoryRequest { path, reply }),
            result,
        }
    }

    pub(crate) fn poll(
        &mut self,
        reader: &mut dyn DirectoryReader,
    ) -> Option<io::Result<Vec<DirEntryInfo>>> {
        if let Some(request) = self.pending.take()
            && let Err(request) = reader.submit_directory(request)
        {
            self.pending = Some(request);
            return None;
        }
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(io::Error::other("local read worker disconnected")))
            }
        }
    }
}
