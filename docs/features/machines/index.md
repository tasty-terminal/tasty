# 머신 목록

- **Status**: Implemented
- **주체**: 로컬 사용자, AI Agent
- **설계**: 없음
- **코드**: `crates/tasty-machines`, `crates/tasty-cli/src/local/machine.rs`
- **화면**: 없음 — headless 전용

## 목적

이 Tasty가 요청을 보낼 수 있는 다른 머신을 이름으로 등록해 두고, 그 머신의 Tasty에 요청을 보내거나 그 머신이 지금 얼마나 쓰이고 있는지 읽는다. 머신에서 무엇을 실행하는지는 이 기능이 정하지 않는다. 등록·접속·상태 조회만 하고, 그 위에서 무엇을 할지는 이 목록을 쓰는 다른 기능이 정한다.

## 내부 동작 (headless-valid)

- **머신**: 이름, 접속에 쓰는 `tasty-attach` [원격 접속 프로필](../remote-profiles/index.md) 이름, 라벨 목록으로 이뤄진다. 이름은 `[a-z0-9_-]` 1~64자, 라벨은 `[a-z0-9_.-]` 1~64자다. 라벨의 뜻은 쓰는 쪽이 정한다. 라벨은 정렬해 저장하고 겹친 것은 하나로 둔다.
- **저장**: 데이터 홈의 `machines.json`(`{"machines": {"<이름>": {"profile": "...", "labels": [...]}}}`). 쓸 때는 옆에 임시 파일을 쓰고 이름을 바꾼다. 파일이 없으면 빈 목록이고, 형식이 맞지 않으면 빈 목록으로 읽지 않고 오류를 낸다.
- **이 머신 자신**: 목록에 이 머신 자신을 올릴 수 있다(`this_machine: true`, 프로필 없음). 올려 두었을 때만 이 머신이 목록의 머신 가운데 하나로 취급된다. 실행 중인 Tasty 가 자기 자신에게 요청을 보낼 때는 접속하지 않고 그 프로세스의 IPC 큐로 바로 보낸다. CLI 의 `status` 는 이 컴퓨터의 포트 파일로 닿는다.
- **등록**: 요청을 보내는 쪽에서만 한다. 등록할 때 프로필이 있는지 확인하고, 같은 이름이 이미 있으면 거절한다. 프로필 자체는 복사하지 않고 이름으로 참조하므로 접속할 때마다 지금 저장된 프로필을 읽는다. 머신을 목록에서 빼도 프로필은 남는다.
- **접속**: 프로필이 정한 길(SSH 터널 또는 loopback 포트)로 그 머신의 Tasty 포트에 닿아 JSON-RPC 요청을 보낸다. 그 머신의 Tasty는 이 요청을 로컬 JSON-RPC와 같은 권한으로 처리한다. 신뢰 경계는 프로필의 SSH 접속이고, 받는 머신에 따로 켜야 하는 설정은 없다. 통로는 열어 둔 동안 터널을 유지하고 닫으면 터널도 닫는다.
- **상태**: 그 머신의 `agent.budget_list` 응답에서 예산 한도(`budget`)와 지금 쓰는 양(`used`, `direct`)을 읽는다. 요청 하나를 더 받은 뒤 남는 비율은 CPU와 메모리 가운데 더 빠듯한 쪽이고, 한도가 없는 축은 전부 남은 것으로 친다. 요청이 한도를 넘는 축이 있으면 받을 수 없는 머신이다.

## 이 목록을 쓰는 기능

- workflow 의 task 배치: `"placement": "network"` 를 적은 task 는 이 목록의 머신 가운데 하나에서 돈다. 고르는 규칙과 넘어가는 것은 [agent-runner](../../dev-guide/agent-runner.md)의 "배치" 항목에 있다. 맡긴 task 가 끝나기 전에 그 머신을 목록에서 빼면 다음과 같다.
  - 결과: 이미 열어 둔 연결이 살아 있으면 그 연결로 계속 기다려 결과를 받는다. 연결이 없거나 끊겨 다시 접속해야 하면 목록에서 머신을 찾지 못해 task 가 `unreachable` 로 기다린다.
  - 취소: 매번 목록을 읽어 새로 접속하므로 그 머신의 실행을 멈추지 못한다. 실행이 남았을 수 있어 task 의 점유도 돌려주지 않는다.
  - 같은 이름으로 다시 등록하면 둘 다 이어진다.

## 인터페이스

- **AI Agent (IPC/CLI)**: 모두 이 컴퓨터의 파일과 그 머신으로의 접속만 쓰고 이 Tasty의 IPC는 거치지 않는다.
  - `tasty tool machine add <이름> --profile <프로필> [--label <라벨>]...` — 다른 머신 등록.
  - `tasty tool machine add <이름> --this [--label <라벨>]...` — 이 머신 자신을 등록. `--profile` 과 함께 쓸 수 없고 둘 중 하나는 있어야 한다.
  - `tasty tool machine list` — 등록된 머신을 JSON 배열(`name`, `labels`, 그리고 `profile` 또는 `this_machine`)로 출력.
  - `tasty tool machine remove <이름>` — 목록에서 뺀다.
  - `tasty tool machine status [<이름>]` — 각 머신에 접속해 `reachable`과 `capacity`(`budget`·`used`·`direct`)를 붙여 출력. 닿지 못한 머신은 `reachable: false`와 `error`를 싣고 명령은 성공으로 끝난다.

## 비-목표 (Out of scope)

- 받는 머신이 보내는 머신을 따로 승인하는 절차. SSH 접속을 허용한 것이 곧 승인이다.
- 머신이 스스로 목록에 올라오는 등록.
- 접속을 계속 열어 두는 상시 연결과 머신 상태의 주기적 수집.

## Acceptance Criteria

- Given 저장된 `tasty-attach` 프로필, When 그 프로필로 머신을 등록하면, Then `machines.json`에 이름·프로필·정렬된 라벨이 남고 `list`가 그 머신을 보인다.
- Given 없는 프로필 이름이나 이미 있는 머신 이름, 형식에 맞지 않는 이름·라벨, When 등록하면, Then 거절하고 목록은 그대로다.
- Given 실행 중인 Tasty, When 통로를 열어 상태를 읽으면, Then 그 Tasty의 예산 한도와 지금 쓰는 양이 나온다(`tests/attach_common/machines.rs`).
- Given 닿지 않는 머신, When `status`를 실행하면, Then 그 머신의 행에 `reachable: false`와 이유가 실린다.
