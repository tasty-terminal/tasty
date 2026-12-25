//! 로그인한 기기 하나와 가짜 Hub.

use std::sync::mpsc::{self, Receiver};

use crate::tests::api::{
    ChangeEnd, ClearEnd, FetchEnd, Finished, KeyOperation, Login, ReadError, SaveEnd, SlotShape,
    Snapshot,
};
use crate::tests::hub::FakeHub;
use crate::tests::sign_in::{WAIT, opened_login, sign_in};
use crate::tests::stored::{Stored, document};
use crate::tests::support::*;
use tasty_account_envelope::DeviceRecord;
use tasty_account_hub::SlotId;

pub const ONE: SlotId = SlotId::ALL[0];
pub const TWO: SlotId = SlotId::ALL[1];
pub const THREE: SlotId = SlotId::ALL[2];

pub struct Rig {
    pub hub: FakeHub,
    pub device: Device,
    pub login: Login,
}

/// `start`에 준 함수가 받은 답.
pub fn answer<T: Send + 'static>(start: impl FnOnce(Box<dyn FnOnce(T) + Send>)) -> Receiver<T> {
    let (sender, answer) = mpsc::channel();
    // 시험이 먼저 끝났을 수 있다.
    start(Box::new(move |result| drop(sender.send(result))));
    answer
}

pub fn wait<T>(answer: &Receiver<T>) -> T {
    answer.recv_timeout(WAIT).expect("an answer")
}

impl Rig {
    /// 아무것도 저장하지 않은 계정.
    pub fn new() -> Self {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        let login = sign_in(&device, &hub, account(1));
        Self { hub, device, login }
    }

    /// 칸 1에 문서가 있는 평문 계정.
    pub fn plain() -> Self {
        let rig = Self::new();
        rig.stored(|stored| stored.other_saves(0, &document("first")));
        rig
    }

    pub fn stored<T>(&self, use_it: impl FnOnce(&mut Stored) -> T) -> T {
        self.hub.stored(account(1), use_it)
    }

    pub fn begin_read(&self) -> Receiver<Result<Snapshot, ReadError>> {
        answer(|done| self.login.read(Vec::new(), done))
    }

    pub fn read(&self) -> Result<Snapshot, ReadError> {
        wait(&self.begin_read())
    }

    pub fn snapshot(&self) -> Snapshot {
        self.read().expect("a snapshot")
    }

    pub fn begin_save(
        &self,
        snapshot: &Snapshot,
        slot: SlotId,
        name: &str,
    ) -> Receiver<Finished<SaveEnd>> {
        let target = snapshot.to_save(slot).expect("it can be saved to");
        answer(|done| self.login.save(target, document(name), done))
    }

    pub fn save(&self, snapshot: &Snapshot, slot: SlotId, name: &str) -> Finished<SaveEnd> {
        wait(&self.begin_save(snapshot, slot, name))
    }

    pub fn clear(&self, snapshot: &Snapshot, slot: SlotId) -> Finished<ClearEnd> {
        let target = snapshot.to_clear(slot).expect("it can be cleared");
        wait(&answer(|done| self.login.clear(target, done)))
    }

    pub fn begin_fetch(&self, snapshot: &Snapshot, slot: SlotId) -> Receiver<FetchEnd> {
        let target = snapshot.to_fetch(slot).expect("it can be read");
        answer(|done| self.login.fetch(target, done))
    }

    pub fn begin_run(&self, operation: KeyOperation) -> Receiver<Finished<ChangeEnd>> {
        answer(|done| self.login.run(operation, done))
    }

    pub fn run(&self, operation: KeyOperation) -> Finished<ChangeEnd> {
        wait(&self.begin_run(operation))
    }

    /// 이 기기가 기억하는 것.
    pub fn record(&self) -> Option<DeviceRecord> {
        let read = self.device.local.device_record(account(1)).wait();
        read.expect("worker").expect("records")
    }

    pub fn generations(&self) -> [Option<u64>; 3] {
        let record = self.record().expect("a record");
        record.generations.map(|seen| seen.map(|seen| seen.get()))
    }

    /// 앱을 껐다 켠다.
    pub fn restart(&mut self) {
        self.device.restart();
        self.login = opened_login(&self.device);
    }
}

/// 칸의 모양. 연 칸은 문서의 이름이다.
pub fn shapes(snapshot: &Snapshot) -> [String; 3] {
    let slots = snapshot.slots().expect("not blocked");
    slots.each_ref().map(|slot| match &slot.shape {
        SlotShape::Open(document) => document.header().slot_name.clone().unwrap_or_default(),
        shape => format!("{shape:?}"),
    })
}
