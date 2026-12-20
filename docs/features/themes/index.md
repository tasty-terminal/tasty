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

테마 변경 시: `theme_base` 에 새 partial 누적 → `theme_overrides`(picker 편집) **클리어**(설계) → 전역 Theme 갱신 → config 저장. 즉 테마를 바꾸면 직전 picker 편집은 사라진다(현재 테마 위 덧칠이라 의미를 잃음). 테마를 바꾸지 않으면 앱을 다시 켜거나 새 창을 열어도 남는다. 로드 실패/요청 id 부재 시 mocha fallback + InfoModal 알림.

### Tasty Hub에서 받기

설정 창의 Appearance › Theme과 첫 실행 마법사의 외관 단계에서 Tasty Hub의 공개 테마를 찾아 받는다. 로그인은 없다. 화면을 여는 것만으로는 접속하지 않고, 사용자가 찾기를 누른 뒤에만 접속한다. 접속하지 못해도 이미 있는 테마는 그대로 고를 수 있다.

- 주소: 공식 hub `https://hub.tasty.zilhak.org`로 정해져 있고 설정으로 바꿀 수 없다. 디버그 빌드에서만 환경 변수 `TASTY_HUB_ADDRESS`로 다른 hub를 쓸 수 있고, 그 값은 https이거나 이 컴퓨터(`localhost`, 루프백 주소)의 http여야 한다.
- 목록: 인기 순서로 한 쪽에 10개씩 보인다. 검색어는 hub가 이름·요약·설명·제작자에서 찾는다.
- 설치: 항목의 최신 버전을 받아 SHA-256을 hub가 준 항목 정보와 응답의 `Repr-Digest` 헤더에 각각 대조하고, 이 앱이 읽을 수 있는 테마인지 확인한 뒤 `themes/`에 둔다. 하나라도 맞지 않으면 파일을 쓰지 않는다. 파일 이름은 hub의 파일 이름이고, 그 이름이 이미 있으면 `-2`처럼 번호를 붙인다. 사용자가 둔 파일은 바꾸지 않는다.
- 기록: 받은 테마마다 hub 주소·항목·버전·SHA-256을 `themes/hub-installed.json`에 적는다. 목록의 버전과 기록한 버전이 다르면 업데이트를 보이고, 업데이트는 같은 테마 id를 쓴다.
- 고친 파일: 받은 파일을 사용자가 고치면 사용자 테마로 본다. 목록에는 받지 않은 것으로 보이고, 다시 받으면 새 파일로 둔다. 고친 파일은 업데이트나 제거가 건드리지 않는다.
- 설치·업데이트·제거는 누르면 바로 일어나고 설정 창이나 마법사를 취소해도 남는다. 설정 창에서는 설치한 테마가 목록에 나타나고 고르는 것은 사용자가 한다. 마법사에서는 설치한 테마를 바로 고른다. 설치·업데이트·제거는 한 번에 하나만 진행한다. 그동안은 진행 중인 항목이 보이지 않는 쪽이나 검색 결과에서도 모든 행의 설치·업데이트·제거 버튼이 꺼지고, 끝나면 다시 켜진다. 쓰고 있는 테마는 제거할 수 없다. 설정 창에서 연 마법사에서는 저장된 테마와 설정 초안의 테마도 쓰고 있는 테마다. 제거하는 동안 그 테마를 고르면 제거가 끝날 때 시작할 때의 선택으로 돌아간다. 그 테마의 파일도 없어졌으면 Mocha로 바뀐다. 설정 창에서는 그때 고쳐 둔 색도 돌아온다. 제거 중인 테마를 고른 초안에서 마법사를 열었으면 마법사를 취소하든 완료하든 같다. 그 마법사에서 다른 테마를 골라 두었으면 그 선택은 남고, 시작할 때의 테마를 고르면 고쳐 둔 색도 돌아온다. 설정 창과 그 안에서 연 마법사는 설치·업데이트·제거를 함께 보므로, 한쪽에서 시작한 제거가 다른 쪽을 보는 동안 끝나도 같다. 제거 중인 테마를 고른 채 설정 창에서 저장하거나 마법사를 완료하면 제거가 끝난 뒤 남은 선택으로 저장하고 닫는다. 기다리는 동안 설정 창에서 마우스 버튼이나 키를 누르거나 글자를 넣거나 파일을 놓으면 기다림을 거둔다. 마우스 버튼은 앱이 받는 누름만 센다. Windows와 macOS처럼 OS가 제목 줄을 맡으면 제목 줄을 누르는 것은 기다림을 거두지 않는다. 창은 열린 채 남고, 저장하려면 저장을 다시 누른다. 포인터를 움직이거나 스크롤하는 것, 수식키(Alt·Ctrl·Shift·Super·Cmd)만 누르는 것, 창 포커스가 바뀌는 것은 기다림을 거두지 않는다. 다른 창에 갔다가 설정 창을 눌러 돌아오면 그 누름은 센다. 마법사에서 뒤로 가면 완료를 거두고, 마법사 안에서 마우스 버튼을 누르고 있는 동안에는 완료하지 않는다. 제목 줄을 끌어 창을 옮기는 누름은 완료를 막지 않는다. 누른 채 창이 포커스를 잃거나 포인터가 창을 벗어나면 그 누름도 새로 누르기 전까지 완료를 막지 않는다. 기다리던 창을 취소하거나 닫으면 저장하지 않는다. 제거가 끝나기 전에 창을 닫아도 다음에 연 설정 창이나 마법사가 이어서 기다리며, 이때는 새로 연 쪽의 선택으로 돌아간다. 창이 모두 닫힌 동안 끝난 작업은 다음에 연 창의 선택을 바꾸지 않고 실패도 보이지 않는다. 쓰고 있는 테마의 업데이트가 끝났으면 다음에 연 창의 초안이 새 색을 받는다. 쓰고 있는 테마를 업데이트하면 설정 창과 마법사 중 어디에서 시작했든 색 덧칠은 남기고 새 색을 초안에 넣는다.

## 인터페이스

- **사용자**: `~/.tasty/themes/<id>.toml` 추가 + Settings Appearance 에서 선택, picker 로 색 조정(→ overrides).

## 관련

- [design/systems/theme](../../design/systems/theme.md) — Theme 모델/resolve/도출/sizing(시스템) · [settings](../settings/index.md)
- [design/systems/theme › 색 생성 정책](../../design/systems/theme.md#색-생성-정책) — 색 생성 정책
