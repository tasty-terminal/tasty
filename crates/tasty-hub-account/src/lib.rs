#![forbid(unsafe_code)]

//! 이 컴퓨터의 Tasty Hub 로그인.
//!
//! - [`Account`]: 로그인, 저장된 로그인 잇기, 로그아웃.
//! - [`Login`]: 성립한 로그인 하나와 그 요청.
//! - [`RequestError`]: 그 요청의 실패. 서버가 보낸 글은 담지 않는다.
//! - [`Local`]: 키 저장소와 기록 파일을 혼자 다루는 worker. 기기 이름, 계정 기록, 데이터 키를 읽고 바꾼다.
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
//! 저장 칸을 읽고 쓰는 요청은 아직 없다.

mod account;
mod describe;
mod local;
mod login;
mod records;
mod request;
#[cfg(test)]
mod tests;
mod vault;

pub use account::{Account, AccountOpened, ForgetEnd, HubLink, Login, SignOutEnd};
pub use local::{
    DataKeyRead, KeyStateHash, KeyWork, LateKey, LeftItems, Local, LoginMark, NotSignedIn,
    RecordWrite, Reply, Stopped, Storage,
};
pub use login::{
    AuthorizeUrl, CancelReason, DeviceNameProblem, Pages, SIGN_IN_LIMIT, SignIn, SignInFailure,
    SignInOptions, parse_device_name,
};
pub use records::RecordsProblem;
pub use request::{RefreshFailure, RequestError, RequestFailure};
pub use vault::{Item, KeyError, KeyStore, OsKeyStore};
