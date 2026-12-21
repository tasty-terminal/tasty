# 크레이트 안 위치 프로브

`*.probe`는 `in-crate-probe` 바이너리가 대상 파일 끝에 잠시 붙여 `cargo check`로 컴파일하는 시험 본문이다.
파일 모양과 판정 규칙은 `crates/tasty-doc-guards/src/in_crate_probe.rs` 머리 주석에 있다. 확장자를 `.rs`로 두지
않는 것은 소스 가드가 이 본문을 제품 소스로 세지 않게 하려는 것이다.

- `selftest/`: 지금 있는 `ScopePath`(비공개 필드, `src/adapters/ui/popup/key_input/route.rs`)로 실행기를 확인한다. 같은
  리터럴이 정의 모듈 안에서는 컴파일되고 형제 모듈에서는 E0451로 실패한다. 위치가 결과를 바꾼다는 대조다.
- `u2a/`: 처리기 문맥 타입(E2-9 (1)~(7))을 실제 처리기 모듈 `src/input/tree/handlers.rs` 끝에 붙여 잰다. 실패
  프로브마다 같은 자리의 통과 대조(자기 Reach로 포커스·닫기, 자기 팝업 열기, Flow를 돌려주는 surface 처리기)를 둔다.
  본문의 이름은 디스패처(`src/input/tree/dispatch.rs`)·연결 표(`src/input/tree/links.rs`)의 실제 이름이다. 이름이
  바뀌면 WRONG_ERROR로 드러난다.

실행(저장소 루트, 빌드 머신에서):

```sh
cargo run --locked -q -p tasty-doc-guards --bin in-crate-probe -- crates/tasty-doc-guards/probes/selftest
```

종료 코드 0은 모두 OK, 1은 OK가 아닌 판정, 2는 입력 오류, 3은 실행하지 못한 프로브가 있음(통과 아님)이다.
