# 주체 (Actors)

Tasty는 한 인스턴스를 여러 주체가 동시에 사용하도록 설계한다. 주체마다 조작 방법과 권한이 다르다([사용자 통제와 데이터 원칙](../principles/control-and-data.md#사용자에이전트원격-사용자)).

## 로컬 사용자 (Local user)

로컬 사용자는 이 머신에서 키보드·마우스·OS 입력으로 Tasty GUI를 직접 쓰는 사람이다. 포커스를 정하고 점유되지 않은 surface·workspace를 자유롭게 조작한다. 한 인스턴스에 보통 한 명이며, GUI에서 다른 주체의 점유를 강제로 해제할 수 있다.

## AI Agent (에이전트)

요청 주체는 입력 경로로 판정한다. 사람이 실행한 CLI와 사용자 조작을 확인할 수 없는 플러그인 요청도 에이전트 요청이다. 에이전트는 IPC·CLI로 대상을 ID로 지정해 자기 작업을 수행한다. 여러 에이전트가 동시에 동작하더라도 사용자의 포커스·닫은 항목 히스토리·선택을 바꾸지 않는다. `surface.send`·`surface.read`처럼 점유 없이 요청할 수 있으며 필요하면 soft 또는 hard 점유를 사용한다. `terminal` 명령이 만든 child-terminal의 soft 점유가 한 예다([Attach 메커니즘](../dev-guide/attach-behavior.md)).

## 원격 접속 사용자 (Remote user)

원격 사용자는 SSH를 통해 접속하는 사람이며 에이전트와 같은 동작 권한을 가진다. SSH 셸이나 터널로 서버의 CLI·IPC를 쓸 수 있고 로컬 포커스는 바꿀 수 없다. attach 스트림으로 화면을 조작할 때는 surface나 workspace를 hard 점유하고 점유한 대상만 조작한다.

tasty 는 다른 호스트와의 암호화와 접속 허용을 SSH 에 위임하고, 그 위의 attach 연결마다 연결 토큰과 기기 서명을 확인한다 — attach 동작은 [`../features/remote-attach/`](../features/remote-attach/index.md), 메커니즘은 [`../dev-guide/attach-behavior.md`](../dev-guide/attach-behavior.md).

## 점유 (Occupation) 모델

점유는 원격 사용자나 에이전트가 surface·workspace를 사용 중임을 계속 표시하는 관계다. 일회성 `surface.send`·`surface.read` 요청과 구분한다. soft는 green, hard는 peach 테두리로 표시한다. 선택 이유와 표시 규칙은 [Attach 메커니즘](../dev-guide/attach-behavior.md)에 있다.

### 약한 점유 (soft)

- soft 점유는 사용 중임을 알리는 표시다. 대상이 닫히거나 상태가 바뀔 수 있음을 알리지만 입력을 제한하지 않는다. 로컬 사용자는 평소처럼 조작할 수 있다.
- 현 소비자: `terminal` 명령이 spawn 한 **child-terminal**(주체 = 그 child 를 spawn 한 parent surface) → [`../features/child-terminal/`](../features/child-terminal/index.md). workspace 단위 soft 점유는 `attach.occupy_workspace`(`tasty remote occupy`)로 건다.

### 강한 점유 (hard)

- **배타 + readonly.** 점유한 주체만 조작하고, 그동안 **로컬 사용자·다른 주체는 그 대상에 대해 readonly** — 무슨 일이 일어나는지 *볼 수만* 있다.
- **원격 attach 가 이 계층의 사례** 다(attach 스트림으로 화면을 조작하는 원격 사용자는 hard 점유 안에서만 조작한다. SSH 셸·터널로 CLI·IPC 를 쓸 때는 에이전트와 같은 조건이다) → [`../features/remote-attach/`](../features/remote-attach/index.md), 메커니즘 [`../dev-guide/attach-behavior.md`](../dev-guide/attach-behavior.md).

### 공통 규칙

- **해제 권한**: 어느 계층이든 점유는 **점유 주체 본인(self-release) 또는 강제 끊기(force-detach)** 로 끊는다. 강제 끊기는 로컬 사용자의 GUI 조작과, 같은 엔진 경로를 쓰는 IPC·CLI(`attach.force_detach*`, `tasty remote detach`)가 한다. 연결이 끊기면 그 연결의 점유도 풀린다. 끊으면 그 계층의 점유가 없어진다. IPC·CLI 강제 끊기는 attach hard 점유만 푼다. 대상 surface 가 workspace 점유의 멤버면 GUI 테두리 버튼과 같이 그 workspace 점유 전체를 푼다([Attach 메커니즘](../dev-guide/attach-behavior.md#force-detach)).
- **한 대상의 점유자(현재 코드 동작)**: soft와 hard는 `OccupancyRegistry`(`src/core/attach.rs` 및 `crates/tasty-attach-host/src/attach.rs`)의 서로 다른 표에 기록된다.
  - 같은 계층 안에서는 한 대상의 점유자가 하나다. soft는 다른 parent의 soft가 있으면 `acquire_soft`가 거절하고, surface hard는 살아 있는 다른 holder가 있으면 `acquire`가 거절한다. workspace hard는 `acquire_workspace`가 같은 방식으로 거절한다.
  - 계층이 달라도 함께 걸리지 않는다. 획득 함수가 다른 계층의 표도 확인한다. soft는 살아 있는 holder의 hard 점유가 있으면 거절하고, hard는 surface soft나 workspace soft가 걸린 대상을 거절한다. 원격 attach는 이때 `already_attached`로 거절된다. workspace 점유는 멤버 하나라도 충돌하는 점유가 있으면 전체를 거절한다. 같은 점유자가 이미 가진 점유를 다시 요청하면 성공한다.
  - 입력 제한은 hard만 본다(`is_hard_occupied`). 사용자 포커스 정리 `reconcile_soft_occupancy_on_focus`는 parent surface가 사라진 soft만 지운다. 로컬 사용자 강제 해제 `release_occupancy`는 hard를 먼저 풀고, hard가 없으면 soft를 지운다(`src/core/state/soft_occupancy.rs`).
  - 점유 상태는 soft/hard 외 상태를 담는 별도 상태 모델로 다시 설계할 예정이다.
- **다중성**: 원격 사용자는 여럿이 동시에 접속할 수 있고, 한 주체가 여러 대상을 동시에 점유할 수 있다.

## 정리

| | 로컬 사용자 | AI Agent | 원격 접속 사용자 |
|---|---|---|---|
| 부류 | 사람 | AI | 사람 |
| 동작 경로 | 직접 GUI 입력 | IPC / CLI | SSH 셸·터널의 CLI·IPC, attach 연결 |
| 분류 성격 | 사용자 행동 | 에이전트 행동 | **에이전트와 같은 권한** |
| 점유 | 불필요 | **선택** (soft/hard) | CLI·IPC 는 에이전트와 같음(선택). attach 스트림 조작은 **필수** (강한 점유 안에서만) |
| 포커스 | 주인 | 안 건드림 | 로컬 포커스 비주인 |
| 타 점유 강제해제(force-detach) | **있음** (GUI 강제 끊기) | **있음** — attach hard 점유를 IPC·CLI 로 (`tasty remote detach`) | 에이전트와 같음 (SSH 셸·터널의 CLI·IPC) |
| 동시 수 | 보통 1 | 0..N | 0..N |

API를 설계할 때는 로컬 직접 입력과 에이전트·원격 요청을 구분한다. [사용자와 에이전트 행동의 분리](../principles/control-and-data.md#사용자에이전트원격-사용자)를 따른다.