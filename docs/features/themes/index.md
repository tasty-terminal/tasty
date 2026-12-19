# 테마 추가/관리 (Themes)

- **Status**: Implemented
- **주체**: 로컬 사용자
- **설계**: 없음
- **코드**: `tasty-themes`(scan/load/apply), `tasty-hub`(Tasty Hub에서 받기), `src/view/hub_themes.rs`, `~/.tasty/themes/`
- **화면**: [설정 창](../settings/screens/settings.md) Appearance 탭, [첫 실행 설정](../settings/index.md#첫-실행-설정)의 외관 단계

## 목적

색상 테마를 **TOML 파일로 추가·관리**하는 사용자 기능. 파일 하나가 한 테마, **파일명 stem = 테마 id**. 테마가 *무엇이고 어떻게 resolve 되는지*(2계층 base/overrides, 도출 overlay, sizing)는 [design/systems/theme](../../design/systems/theme.md) — 여기는 *사용자가 테마를 추가/적용하는 동작* 만.

## 내부 동작

### 위치 & 빌트인

`~/.tasty/themes/<id>.toml`(폴더 고정, 다른 경로 무시). 빌트인은 **앱 소유** — 부팅 시 임베드 정본과 동기화된다([design/systems/theme](../../design/systems/theme.md) "빌트인 테마 정책"):
- `mocha`: 항상 정본 보장(누락/파싱 실패/내용 불일치 시 임베드로 덮어씀).
- `latte`: first-run(빈 폴더)에만 자동 시드, 이후 파일 있으면 동기화·지우면 존중. 파일이 없는 상태에서 마법사의 Light를 고르면 파일을 다시 쓰지 않고 내장 Latte 색을 사용한다.
- 사용자 테마: 자동 동기화/복구 없음, 로드 실패 시 mocha fallback.

### TOML 포맷

`[palette]`/`[accent]`/`[terminal]`/`[ansi]`/`[surfaces.<id>]` + 선택 `label`·`is_light`. markdown 문서 바탕은 포커스가 있으면 `[surfaces.markdown].focused_bg`, 없으면 `unfocused_bg`다. 두 값을 같게 두어도 그대로 적용한다. **모든 색 필드 optional** — 일부만 정의하면 누락분은 이전 테마 값 유지(partial 누적). HexColor 는 `#RGB`/`#RRGGBB`/`#RRGGBBAA`(8자리 = alpha). 팔레트·강조색에 준 알파는 그 색으로 만드는 틴트·혼합 색에서 디자인 color-mix 규칙대로 섞인다(transparent 믹스는 색 자신의 알파에 비율을 곱한다). 자동 도출 색(`hover_overlay`/`active_overlay`/`separator`)과 UI sizing 은 TOML 에 없다(공통 SIZING). 상세 키 목록은 [design/systems/theme](../../design/systems/theme.md) "ThemeFile TOML".

> 빌트인(`mocha`/`latte`) 파일을 직접 편집하지 말 것 — 부팅 시 정본으로 되돌아간다. 커스텀은 별 id(`my-theme.toml`)로, 기존 테마 위 색 조정은 settings 의 picker(= `theme_overrides`)로.

### 적용 흐름

테마 변경 시: `theme_base` 에 새 partial 누적 → `theme_overrides`(picker 편집) **클리어**(설계) → 전역 Theme 갱신 → config 저장. 즉 테마를 바꾸면 직전 picker 편집은 사라진다(현재 테마 위 덧칠이라 의미를 잃음). 로드 실패/요청 id 부재 시 mocha fallback + InfoModal 알림.

### Tasty Hub에서 받기

설정 창의 Appearance › Theme과 첫 실행 마법사의 외관 단계에서 Tasty Hub의 공개 테마를 찾아 받는다. 로그인은 없다. 화면을 여는 것만으로는 접속하지 않고, 사용자가 찾기를 누른 뒤에만 접속한다. 접속하지 못해도 이미 있는 테마는 그대로 고를 수 있다.

- 주소: 공식 hub `https://hub.tasty.zilhak.org`로 정해져 있고 설정으로 바꿀 수 없다. 디버그 빌드에서만 환경 변수 `TASTY_HUB_ADDRESS`로 다른 hub를 쓸 수 있고, 그 값은 https이거나 이 컴퓨터(`localhost`, 루프백 주소)의 http여야 한다.
- 목록: 인기 순서로 한 쪽에 10개씩 보인다. 검색어는 hub가 이름·요약·설명·제작자에서 찾는다.
- 설치: 항목의 최신 버전을 받아 SHA-256을 hub가 준 항목 정보와 응답의 `Repr-Digest` 헤더에 각각 대조하고, 이 앱이 읽을 수 있는 테마인지 확인한 뒤 `themes/`에 둔다. 하나라도 맞지 않으면 파일을 쓰지 않는다. 파일 이름은 hub의 파일 이름이고, 그 이름이 이미 있으면 `-2`처럼 번호를 붙인다. 사용자가 둔 파일은 바꾸지 않는다.
- 기록: 받은 테마마다 hub 주소·항목·버전·SHA-256을 `themes/hub-installed.json`에 적는다. 목록의 버전과 기록한 버전이 다르면 업데이트를 보이고, 업데이트는 같은 테마 id를 쓴다.
- 고친 파일: 받은 파일을 사용자가 고치면 사용자 테마로 본다. 목록에는 받지 않은 것으로 보이고, 다시 받으면 새 파일로 둔다. 고친 파일은 업데이트나 제거가 건드리지 않는다.
- 설치·업데이트·제거는 누르면 바로 일어나고 설정 창이나 마법사를 취소해도 남는다. 설정 창에서는 설치한 테마가 목록에 나타나고 고르는 것은 사용자가 한다. 마법사에서는 설치한 테마를 바로 고른다. 쓰고 있는 테마는 제거할 수 없다. 제거하는 동안 그 테마를 고르면 제거가 끝날 때 시작할 때의 선택으로 돌아간다. 설정 창에서는 그때 고쳐 둔 색도 돌아온다. 쓰고 있는 테마를 업데이트하면 색 덧칠은 남기고 새 색을 초안에 넣는다.

## 인터페이스

- **사용자**: `~/.tasty/themes/<id>.toml` 추가 + Settings Appearance 에서 선택, picker 로 색 조정(→ overrides).

## 관련

- [design/systems/theme](../../design/systems/theme.md) — Theme 모델/resolve/도출/sizing(시스템) · [settings](../settings/index.md)
- [design/systems/theme › 색 생성 정책](../../design/systems/theme.md#색-생성-정책) — 색 생성 정책
