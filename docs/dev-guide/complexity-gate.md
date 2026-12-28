# 복잡도 검사

큰 함수와 파일의 증가를 제한하고 기존 예외를 줄인다.
선택의 이유는 [CI와 복잡도 검사 결정](ci-gates.md)에 있다.

## 무엇을·도구·임계값

| 검사 | 도구 | 기준 | 예외 또는 기준값 |
|---|---|---|---|
| 함수 인지 복잡도 | clippy `cognitive_complexity` deny | 20 | 함수의 allow와 구체적 사유 |
| 파일 제품 SLOC | tokei와 `check-file-size.sh` | 1000 | `.complexity-file-allowlist` |

설정값은 `clippy.toml`과 검사 스크립트가 관리한다.
예외 개수는 본문에 복제하지 않고 실제 목록을 확인한다.
인지 복잡도는 모든 코드 복잡도를 대표하지 않으며 도구 버전과 매크로 처리에 영향을 받는다.

## 예외 컨벤션

### 함수 (cognitive)

`#[allow(clippy::cognitive_complexity)]`에는 `complexity-exempt:` 주석으로
왜 분해가 부적절한지 구체적으로 적는다. 빈 사유나 나중에 고치겠다는 말만으로 허용하지 않는다.
클로저의 lint는 감싸는 함수의 lint 범위도 확인한다.
리팩터링으로 임계 이하가 되면 allow를 제거한다.

프리셋 이름 변경은 원본 파일 삭제와 진단을 공용 함수에서 수행한다. 러너 재시작 정리는
자원 회수와 작업 실패 전이를 나누며, 결과 저장 실패 뒤에도 상태 전이를 시도한다.
반복 오류 분기를 추출할 때는 후속 정리와 메모리 락 밖의 알림 순서를 유지한다.

### 파일 (SLOC)

큰 파일은 먼저 분할을 검토한다. 예외가 필요하면 저장소 상대 경로와 이유를 남긴다.
검사 미실행 기간에 생긴 기존 부채 목록은 새 위반을 추가하는 장소가 아니다.
예외가 필요 없어지면 파일별 예외 항목을 지운다.

테스트 코드와 생성 코드는 이유가 다르다.
테스트는 제품 빌드에 들어가지 않으며, 생성 코드는 제품에 들어가도 사람이 직접 유지하지 않는다.
패키지 루트의 Cargo `tests/`와 `src/` 안에서 이름만 tests인 모듈도 구분한다.
생성 파일은 `DO NOT EDIT` 등 실제 표지를 확인한다. 이름을 바꾸는 것만으로 면제받지 않는다.

`sloc_gate_skip_proxy`는 스크립트의 이름 패턴을 선언 기반 분류와 대조한다.
테스트 전용 파일은 전체를 빈 줄로 측정하므로 부채 목록에 등록할 이유가 없다.
별도 가드가 raw 줄 수를 tokei SLOC 대신 사용하지 않는다. 문자열을 지운 줄 수 역시
제품 SLOC의 안전한 상한이 아니다.

### 역할별 모듈 경계

큰 파일의 보조 로직은 다음 모듈에서 관리한다. 기존 호출 경로는 부모 모듈의
재수출로 유지하며, 헤드리스 전용 구현은 모듈 선언에서 GUI 빌드와 분리한다.

| 부모 | 분리한 모듈 | 책임 |
|---|---|---|
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/run_result.rs` | 실행 결과의 직렬화·저장·조회(출력 캡처는 `tasty-run-supervisor`의 `capture`) |
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/elements.rs` | 실행 전 풀 요소 배정 |
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/acquire.rs` | 종결 뒤 풀 요소·예산 예약·handle 반환 |
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/dispatch.rs` | 실행 인자 준비와 command 종류별 dispatch |
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/poll.rs` | dispatch 한 handle 의 완료 확인 |
| `crates/tasty-task-runtime/src/runner_host.rs` | `runner_host/supervised.rs` | `run` 감독의 시작·승인. 결과 회수는 `supervised/recover.rs`, 표지 줄은 `supervised/markers.rs` |
| `crates/tasty-task-runtime/src/runner_thread.rs` | `runner_thread/run_dirs.rs` | 쓰지 않는 실행 폴더 정리 |
| `crates/tasty-remote/src/ssh/mod.rs` | `tunnel.rs` | `tasty-net-ssh` 터널에 tasty spawn 훅을 넣는 자리 |
| `crates/tasty-plugin-sdk/src/egui_surface.rs` | `egui_surface/input.rs` | wire 입력을 egui 이벤트로 변환 |
| `crates/tasty-cli/src/local/attach.rs` | `attach/stdin.rs` | 표준 입력 라우팅과 EOF 전달 |
| `src/adapters/ui/preset.rs` | `preset/preview.rs` | 프리셋 미리보기·설정 상세 표시 |
| `src/adapters/ui/popup/kinds/file_picker.rs` | `file_picker/paths.rs` | 필터·로컬 및 원격 경로·breadcrumb 계산 |
| `src/app/dispatch_domain.rs` | `dispatch_domain/terminal.rs` | 터미널 이벤트의 상태·알림 반영 |
| `src/app/journal/commands.rs` | `commands/headless.rs` | 헤드리스 요청 소유권 확인·응답 완료 |
| `src/boot.rs` | `boot/drop_trace.rs` | GUI 종료 끝의 App Drop 시간 기록 |

## 로컬 재현

```bash
cargo build -p tasty-doc-guards --bin strip-cfg-test
cargo clippy --workspace --all-targets
bash scripts/check-file-size.sh
```

파일 검사는 tokei, Python, 준비된 `strip-cfg-test`가 필요하다.
필요하면 `TASTY_STRIP_CFG_TEST_BIN`으로 바이너리 경로를 지정한다.
0은 측정 성공·위반 없음, 1은 측정한 규칙 위반, 2는 도구·입력·파싱 등의 측정 실패다.
빈 Rust 보고를 성공으로 처리하지 않는다.

## baseline 갱신

함수나 파일이 임계 이하가 되면 해당 예외를 제거한다.
새 예외에는 구체적인 이유를 남기고 임계값 자체를 회피 목적으로 올리지 않는다.
임계값 변경은 근거와 영향 범위를 검토한 별도 선택이어야 한다.

## CI 배선

실행 이벤트와 빌드 조합은 [CI 가이드](ci-gates.md)를 따른다.

## 임계값을 바꿀 때

파일 SLOC 1000은 코드 품질에서 수학적으로 도출한 값이 아니다.
과거 이력에서 인접 임계값별 분해 요구 건수를 비교했을 때, 상향해도 요구 건수가 줄지 않는
구간의 가장 낮은 값이어서 유지했다. 분포의 상위 몇 퍼센트라는 설명만으로 정당화하지 않는다.
과거와 현재를 비교할 때는 양쪽 소스를 같은 검사기로 측정해야 한다.

예외 파일에는 경로만 있으므로 예외로 등록된 파일의 성장은 파일 크기 검사로 막지 않는다.
테스트를 제외하는 등 측정 방법이 바뀐 결과를 제품 코드 감소로 보고하지 않는다.

다음 상황은 자동 검사와 별도로 검토한다.

- 예외 파일 중 임계값의 두 배를 넘는 파일이 5개 이상이면 개별 상한 도입을 검토한다.
- 12개월 동안 리팩터링으로 제거한 예외가 없으면 예외 정리 방식을 다시 정한다.
- 새 측정 기간에 1000과 1250의 분해 요구 건수 차이가 3 이상이면 임계값 유지 근거를 다시 본다.

이 항목들은 자동 알림이 있다는 뜻이 아니다. 목록 변경 이력과 CI 실패 로그로 확인한다.

## 계측용 사본과 측정값 보정

`strip-cfg-test`는 인라인 테스트와 테스트 전용 파일을 빈 줄로 바꾼다.
줄 번호는 유지한다. 파일 전체가 테스트 전용인지는 파일명이 아닌 선언 경로로 판단한다.
여러 선언 중 하나라도 제품 코드에서 도달할 수 있으면 제품 파일로 남긴다.
tasty-official-plugins 레포도 이 bin을 `cargo install --git`으로 설치해 플러그인 버전 검사에 쓴다.
이름·호출 형태·종료 코드의 계약은 bin 머리 주석에 있고 `strip_cfg_test_bin` 시험이 고정한다.

SLOC 측정에만 `--neutralize-char-literal-quotes`를 사용한다.
tokei가 문자 리터럴의 따옴표를 문자열 시작으로 오독하지 않도록 측정 사본을 바꾸는 옵션이다.
플러그인 내용 비교에는 사용하지 않는다. 다른 문자를 같은 것으로 바꾸면 실제 변경을 놓친다.
보조 바이너리는 호출 전에 빌드하며 검사 스크립트가 cargo를 중첩 호출하지 않는다.
