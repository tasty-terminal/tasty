# 개념 (Concepts)

프로젝트에서 사용하는 용어와 개념을 정의한다. 코드 작업 전에 [통합 용어집](ubiquitous-language.md)을 읽는다.

| 문서 | 내용 |
|------|------|
| [ubiquitous-language](ubiquitous-language.md) | 주요 용어와 상세 문서, tmux/iTerm2 및 코드 심볼과의 대응 |
| [actors](actors.md) | 주체(로컬 사용자 / AI Agent / 원격 사용자) + 점유 모델 |
| [hierarchy](hierarchy.md) | App·EngineSession·View와 구조 projection, Workspace/Pane/Tab/Surface 및 두 레벨 레이아웃 |
| [state-model](state-model/index.md) | 계층별 상태 축의 값·소유자·전이·가능한 조합과 계층 사이의 집계·제한·선택 범위 |
| [plugins](plugins.md) | 플러그인 — 배포/통합 축, surface_kind 렌더 분기, 매니페스트 선언 |
| [typed-length](typed-length.md) | `PhysicalPx`/`LogicalPx` newtype (DPI 혼동 컴파일 차단) |
| [path-resolution](path-resolution.md) | 로컬 경로 입력 보정, 실행 폴더 고정, 파일 경로·실행 명령 해석 규칙과 같은 값 계약, Windows 바로가기 대상 읽기 (`tasty_utils::path_input`·`tasty_utils::path_resolve`·`tasty_utils::shortcut_target`) |
