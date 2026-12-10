//! 첫 실행 구성 마법사의 화면 없는 모델. 부팅 판정, 마법사 상태, CLI PATH 상태와 등록을 둔다.
//! 마법사 창과 부팅 연결은 이 모듈 밖에서 이 모델을 부른다. 그 연결이 들어오기 전까지는
//! 시험만 이 모델을 부르므로 시험 아닌 빌드에서 미사용 경고를 기대한다.

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the wizard CLI PATH step calls it once the design lands"
    )
)]
pub(crate) mod cli_path;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the approved bundle install connects it after the OS authorization work"
    )
)]
pub(crate) mod plugins_step;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the boot path calls it once the wizard window lands"
    )
)]
pub(crate) mod probe;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the wizard window drives it once the design lands"
    )
)]
pub(crate) mod wizard;
