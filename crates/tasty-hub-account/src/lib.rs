#![forbid(unsafe_code)]

//! 이 컴퓨터의 Tasty Hub 로그인.
//!
//! - [`Account`]: 로그인, 저장된 로그인 잇기, 로그아웃.
//! - [`Login`]: 성립한 로그인 하나와 그 요청.
//! - [`Snapshot`]: 한 번에 읽은 계정의 상태와 저장 칸 셋.
//! - [`RequestError`]: 그 요청의 실패. 서버가 보낸 글은 담지 않는다.
//! - [`Local`]: 키 저장소와 기록 파일을 혼자 다루는 worker. 기기 이름을 읽고 바꾼다.
//! - [`KeyStore`]: 비밀을 두는 곳. 앱은 [`OsKeyStore`]를 쓴다.
//! - [`RecordsProblem`]: 기록 파일 `hub-account.json`을 쓸 수 없는 까닭.
//!
//! refresh token과 데이터 키는 OS의 키 저장소에만 둔다. 저장하지 못하면 [`Local`]이 사라질 때까지 메모리에만 둔다.
//! 기록 파일에는 비밀이 아닌 것만 적는다.
//!
//! 기록 파일에 쓰지 못해도 일은 된다. 쓰지 못한 것은 메모리에 두고 다음에 쓸 때와 끝날 때 다시 쓰며, 결과와
//! [`Local::record`]가 [`RecordWrite`]로 알린다. 로그아웃할 때 데이터 키를 지우지도, 버린다고 적지도 못한 채 꺼지면 다음
//! 실행에서 같은 계정에 그 키가 쓰일 수 있다([`LeftItems::key_unmarked`]). 막을 방법이 없어 알리기만 한다.
//!
//! 저장 칸의 작업은 모두 [`Snapshot`]에서 시작한다. [`Login::read`]가 한 번에 읽은 상태를 주고, 거기서 만든 대상으로
//! 저장하고([`Login::save`]), 비우고([`Login::clear`]), 받는다([`Login::fetch`]). 대상을 만들 수 없는 상태면 `None`이므로
//! 잠겼거나 막힌 칸에 쓸 수 없다. 기록보다 옛 상태를 받으면 [`Block`]이고, 그 기록은 스스로 낮아지지 않는다.
//!
//! 공유 암호의 작업([`KeyTask`])도 [`Snapshot`]에서 만들어 [`Login::run`]으로 한다. 손상된 칸을 비워야 하면
//! [`Cleanup`]을 주고, 바뀌었는지 모르면 [`PendingChange`]를 준다. 앱은 뒤의 것을 결과가 나올 때까지 들고 있는다.

mod account;
mod describe;
mod local;
mod login;
mod noted;
mod password;
mod records;
mod request;
mod shown;
mod slots;
mod snapshot;
mod standing;
#[cfg(test)]
mod tests;
mod vault;
mod work;

pub use account::{Account, AccountOpened, ForgetEnd, HubLink, Login, SignOutEnd, StoredAt};
pub use local::{
    Kept, LeftItems, Local, LoginMark, NotSignedIn, RecordWrite, Reply, Stopped, Storage,
};
pub use login::{
    AuthorizeUrl, CancelReason, DeviceNameProblem, Pages, SIGN_IN_LIMIT, SignIn, SignInFailure,
    SignInOptions, parse_device_name,
};
pub use password::{
    ChangeEnd, ChangeFate, Cleaned, Cleanup, KeyOperation, KeyTask, Moved, NewKey, NewPassword,
    NewPasswordProblem, OwnClears, PendingChange, Tried, UnknownClear,
};
pub use records::RecordsProblem;
pub use request::{Reason, RefreshFailure, RequestError, RequestFailure};
pub use slots::{ClearEnd, ClearTarget, FetchEnd, FetchTarget, SaveEnd, SaveTarget};
pub use snapshot::{
    ForgetAccountEnd, ForgetTarget, ReadError, Sharing, Slot, SlotChange, SlotShape, Snapshot,
    SnapshotMark, UnlockEnd, UnlockTarget,
};
pub use standing::Block;
pub use tasty_account_doc::Document;
pub use tasty_account_envelope::{Mode, Password, RecoveryKey, RecoveryKeyError};
pub use vault::{Item, KeyError, KeyStore, OsKeyStore};
pub use work::Finished;
