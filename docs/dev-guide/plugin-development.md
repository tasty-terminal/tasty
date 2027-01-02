# 플러그인 제작 가이드

외부 Tasty 플러그인을 작성·빌드·설치하는 법. 개념(배포/통합 축·매니페스트 선언)은 [concepts/plugins](../concepts/plugins.md) 먼저. 호스트 호출 계약 상세는 [plugin-permissions](plugin-permissions.md), 민감 데이터는 [아래 "민감 데이터"](#민감-데이터--regular--secret--keyring-선택).

**번들 플러그인이 곧 reference 예제다** — 각 기여 타입을 만들 때 아래 표의 해당 플러그인 코드를 시작점으로 복사·수정하는 게 가장 빠르다.

## 기여 타입 → 예제 플러그인

공식 플러그인의 소스는 tasty-official-plugins 레포에 있다. 아래 git-viewer·clipboard-viewer·claude·codex 링크는 그 레포의 정본 문서로 간다. image·html·markdown은 surface kind라 이 레포의 `surfaces/` 문서가 정본이다. 이 레포에는 플러그인 소스가 없다.

| 만들고 싶은 것 | 보면 되는 번들 플러그인 | 난이도 |
|---------------|------------------------|--------|
| **egui-mesh surface** (자가 렌더 mesh 합성) | [image](../surfaces/image/index.md) · [egui-mesh 채널](egui-mesh-channel.md)(계약) | ★★ |
| **webview surface** | [html](../surfaces/html/index.md) · [markdown](../surfaces/markdown/index.md)(+파일 핸들러·settings, docs/design/systems/webview.md) | ★★ |
| **도구 메뉴 항목 + popup** | [git-viewer](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/git-viewer/index.md)(view/logic 분리) · [clipboard-viewer](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md)(master-detail) | ★★ |
| **CLI + IPC namespace** | [codex](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md) · [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md) | ★★★ |
| **이벤트 구독 / 훅 / 외부 설치** | [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md)(`surface.focused`·Claude 훅·install) | ★★★ |
| **agent task provider (턴 결과를 작업 결과로)** | [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md) · [codex](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md) (namespace 소유) | ★★★ |
| **CLI 호출자(다른 프로그램의 대화) 알아보기** | [codex](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md)(`caller_context`) · [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md)(`requires_caller_context`) (매니페스트만) | ★ |
| **Tasty bash·zsh 셸에 넣는 셸 함수** | [codex](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md)(`install`이 쓰는 `codex` 함수) | ★ |
| **Tasty 자식에서 지울 상속 환경변수** | [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md#tasty-자식에서-지우는-세션-변수) · [codex](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md#tasty-자식에서-지우는-세션-변수) (매니페스트만) | ★ |
| **계정 페이지** (`contributes.account_pages`) | 이 레포 `crates/tasty-plugin-sdk/examples/account_page.rs` — [계정 페이지](#계정-페이지) | ★ |
| **외부 명령 설치 안내** | [선언 예제](#외부-명령-설치-안내-contributesexternal_command) (매니페스트만) | ★ |
| **wasm 플러그인** (frozen POC) | `crates/tasty-plugin-sdk-wasm`(workspace-exclude harness) — [호스트 호출 계약](plugin-permissions.md) | ★★ |

wasm, 계정 페이지, 외부 명령 설치 안내를 뺀 나머지는 공식 플러그인 저장소의 `crates/tasty-plugin-<name>/` 에 있다.

## 설치 후 연동 옵션

패키지 설치와 OS 승인은 호스트가 처리한다. 설치가 끝난 뒤 별도 설정이 필요한 플러그인은 도구 메뉴에서 사용자가 여는 창 범위 팝업을 선언할 수 있다. 시작하거나 자동 갱신할 때 이 창을 열지 않는다. 옵션을 제공하지 않는 플러그인은 기존 설치 과정을 그대로 쓴다.

공식 플러그인 저장소의 `crates/tasty-setup-panel`과 `examples/preview`가 예제다. `[[contributes.tool]]`에서 `label_i18n_key`와 `action = { kind = "open_popup", popup_id = "org.example.preview/setup" }`을 지정하고 시작할 때 팝업을 선언한다. 열 때마다 해당 플러그인의 현재 값을 읽어 필드 키, 이름, 설명, 형식과 초기값을 넘긴다. 설명에 필요한 기능과 선택을 해제했을 때의 효과를 적는다.

텍스트는 입력값 그대로, 체크박스는 `on` 또는 `off`로 전달한다. 팝업과 CLI는 같은 검증·저장 함수를 사용한다. 닫을 때 초안을 버리고 적용 중에는 중복 제출을 막는다. 일부 작업만 성공했다면 저장된 범위와 실패 사유를 나눠 표시하고 재시도에서 이미 마친 작업을 반복하지 않는다. 플러그인 데이터 폴더에 저장할 값과 외부 프로필에 기록할 값을 구분한다.

## 개요

플러그인은 **별도 OS 프로세스**로 실행되어 호스트와 TCP+NDJSON 으로 통신한다. 호스트는 `~/.tasty/plugins/<id>/`의 매니페스트로 소유권을 등록한다. GUI 부팅과 headless 요청별 시작 정책은 아래 수명주기 절을 따른다. 작성자는 SDK(`tasty-plugin-sdk`)의 `Plugin` trait 을 구현하고 `run()` 을 호출하면 SDK가 핸드셰이크(토큰 인증, AuthAck 5초 대기)·NDJSON 직렬화·dispatch loop·ping/shutdown을 처리한다.

플러그인이 추가할 수 있는 기능은 [플러그인 통합 방식](../concepts/plugins.md#통합-축--host-에-무엇을-기여하나)을 참고한다. 다른 surface가 닫히는 이벤트만 구독하는 플러그인처럼, 매니페스트의 contribute 항목이 0개여도 된다.

## 1. 크레이트 골격 + 매니페스트

```
my-plugin/
  Cargo.toml          # [[bin]] + tasty-plugin-sdk 의존
  tasty-plugin.toml   # 매니페스트
  src/main.rs
```

매니페스트는 플러그인이 호스트와 맺는 계약이다. 선언으로 충돌·중복·계약 위반을 설치·로드 때 미리 잡아 런타임 오류를 막는 것이 목적이며 보안 수단이 아니다. 호스트는 선언을 보고 기여를 연결하고 이벤트 구독·발행을 판정한다([매니페스트의 목적](../principles/plugins.md#매니페스트의-목적)).

매니페스트 필수 필드: `manifest_version` · `id`(reverse-DNS, 전역 유일) · `name` · `version`(semver) · `api_version` · `[entry]`. 실제 contribute 하는 항목만 추가 선언한다.

플러그인이 특정 Tasty 판 이후의 계약에 기대면 선택 키 `min_tasty_version`(예 `"0.15.0"`)으로 받아들일 가장 낮은 Tasty 버전을 적는다. 그보다 낮은 Tasty가 어떻게 거절하는지는 [플러그인 관리](../features/plugin-system/index.md#최소-tasty-버전)에 있다.

`com.tasty.`로 시작하는 id는 Tasty 공식 플러그인 전용이다. 공식 id 목록에 없는 `com.tasty.*` 플러그인은 debug·release 모두 설치·등록되지 않는다([플러그인 관리](../features/plugin-system/index.md#예약-id-comtasty)). 새 공식 플러그인은 [공식 id 목록](plugin-packaging.md#공식-id-목록)에 id를 먼저 넣는다.

```toml
manifest_version = 1
id = "com.example.myplugin"
name = "My Plugin"
version = "0.1.0"
api_version = "1"
lang_dir = "lang"

[entry]
type = "process"
command = "my-plugin"

[[surface_kinds]]
kind = "myplugin_main"               # 소문자 + '_' + 숫자
display_name_i18n_key = "surface.kind.myplugin"
```

## 2. Plugin trait

```rust
use tasty_plugin_sdk::{Plugin, SurfaceCreateCtx, SurfaceResult};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn id(&self) -> &str { "com.example.myplugin" }
    fn version(&self) -> &str { "0.1.0" }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult { display_name: Some("My Plugin".into()), ..Default::default() }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    tasty_plugin_sdk::run(MyPlugin)
}
```

contribute 한 항목에 대응하는 콜백만 채우면 된다 — surface 가 없으면 `create_surface` 는 호출되지 않는다.

## 3. 기여 타입별 작성

각 타입은 매니페스트 선언 + (필요 시) trait 콜백. 자세한 매니페스트 스니펫은 해당 예제 플러그인의 `tasty-plugin.toml` 을 본다.

### Surface kind — `rendering` 3 종

- **`rendering = "egui-mesh"`** (번들 예: image, 그리고 markdown 의 확인 팝업 2 개): 플러그인이 **자기 프로세스에서 egui 를 tessellate** 한 mesh 를 host 가 전용 `egui_wgpu::Renderer` 로 합성. SDK 를 `features=["egui-mesh"]` 로 받아 `paint_surface` 에서 `EguiMeshSurface::paint(...)` 호출. 커스텀 plugin 도 번들 plugin 과 같은 조건(api_version 호환, host 내장·다른 plugin 의 kind 이름과 충돌 없음)으로 등록한다. 조건과 이름 충돌 규칙은 [egui-mesh-channel "개방 정책"](egui-mesh-channel.md#개방-정책).
- `[[surface_kinds]]`의 `lazy_webview = true`는 `rendering = "webview"`일 때만 허용한다. 기본값은 false다. 숨긴 탭의 뷰도 해제하려면 소유 플러그인의 설정에서 `release_hidden_webview`를 true로 저장한다. 다시 생성될 때의 상태 복원에는 [이벤트](../reference/event-catalog.md) `surface.webview_created`를 구독한다.
- **`rendering = "webview"`** (html, markdown — [WebView 호스트 계약](../design/systems/webview.md)): host 의 네이티브 WebView 오버레이로 그림. html 은 surface 의 URL 을 host 가 동기화하고, markdown 은 plugin 이 직접 sanitize 된 HTML 문서를 생성해 로드시킨다. WebView 의 zoom·JS·원격 콘텐츠·색 구성표는 kind 를 등록한 plugin 의 `plugin_settings` 에서 읽으므로 커스텀 plugin 도 설정 페이지에 같은 `storage_key`(`zoom`·`sandbox_scripts`·`allow_remote_content`·`color_scheme`)를 선언해 사용자 설정을 받을 수 있다. 설정 창에 두지 않을 기본값은 kind 선언의 `[surface_kinds.webview_defaults]`(같은 키, webview kind 전용)로 정한다. 우선순위와 `script_gate` 를 선언한 kind 의 문서별 스크립트 게이트의 차이는 [WebView 호스트 계약 "설정 출처"](../design/systems/webview.md#설정-출처--kind-를-등록한-plugin).
- **`rendering = "remote"` (기본)**: webview 와 같은 `RemoteSurface` stand-in 등록만 하는 marker — host 는 이 kind 의 콘텐츠를 그리지 않는다. `snapshot_surface`/`restore_surface` 로 세션 복원.

remote·webview surface 를 연 채 플러그인 프로세스가 바뀌면(disable 뒤 enable, 무응답 재시작, `upgrade-builtins --restart-running` 교체) 호스트는 새 프로세스가 뜰 때 남은 surface 를 다시 게시한다. 마지막 snapshot 이 있으면 그 값으로 `restore_surface` 를 부르고, 없으면 처음 받은 `create_surface` 요청을 그대로 다시 보낸다. 그래서 `restore_surface` 는 세션 복원뿐 아니라 실행 중에도 불릴 수 있고, 이미 열린 host 쪽 surface(webview 포함)를 그대로 이어 써야 한다. egui-mesh surface 는 렌더할 때 새 프로세스에 `create_surface` 를 다시 보내는 bootstrap 경로로 이어진다. 호스트가 이미 접수한 닫기의 대상 surface 는 다시 보내지 않는다. 닫기가 그 surface 를 남긴 채 끝나면 그때 보낸다([닫기 시퀀스](../architecture/close-sequence.md)).

이 재게시가 되살리는 것은 snapshot 에 담긴 상태까지다. 스크롤 위치, 저장하지 않은 편집·그림처럼 옛 프로세스 메모리에만 있던 상태는 잃는다. 다시 보내지 못한 surface(요청 큐 포화 등)는 경고 로그만 남기고 다음 기동 때 다시 보낸다. 그 사이 surface 에 "재연결 필요" 같은 표시는 하지 않는다.

surface kind 선언에는 host 가 kind-agnostic 하게 소비하는 메타가 함께 실린다 — host 본체에 `if kind == "..."` 를 박지 않기 위한 것들이다:

- **`icon`** — 탭/프리셋 leading 아이콘의 **이름**. host 가 자기 아이콘 세트에서 `icons::from_name` 으로 glyph 에 매핑한다(현재 이름: `markdown`/`folder`/`image`/`html`/`terminal`/`git_tree`/`list`/`port`/`file`; 미지의 이름은 `file` 로 fallback). 예: markdown 의 `icon = "markdown"`.
- **`preset_fields`** — 프리셋 편집기가 이 kind 를 편집할 때 노출할 입력 필드 스키마. `required = true` 인 `param_key` 는 surface 생성 IPC(`pane.split`/`workspace.new`)의 **필수 파라미터**로도 쓰인다(공통 선언). 예: markdown 은 `file` 필드 하나(required).
- **`param_aliases`** — 옛 caller 가 넘기는 alias 키 → canonical 키 매핑. host 가 convert 경로에서 정규화한다. 예: markdown 의 `{ file_path = "file" }`.
- **`default_params`** — params 에 없는 키에 host 가 넣는 기본값(키 → 리터럴 또는 정책 토큰). 새 탭(`tab.create`와 단축키·메뉴 등 화면에서 연 탭), 플러그인 창의 첫 surface, 프리셋으로 만든 surface 에 넣는다. 다른 surface 를 바꿀 때는 explorer 로 바꿀 때만 넣는다. split, workspace 생성에는 넣지 않는다. 정책 토큰: `@settings.explorer_view_mode`(Settings 의 마지막 explorer view mode), `@home`(홈 디렉토리 — `cwd` 를 주지 않은 `tab.create` 와 플러그인 창의 첫 surface 에서만 해석하고 화면에서 연 탭과 프리셋에서는 건너뛴다). 예: explorer(builtin)의 `{ view_mode = "@settings.explorer_view_mode", path = "@home" }`.
- **capability flags**(모두 기본 false) — host 의 입력/줌/복사/붙여넣기 게이트를 kind 하드코딩 없이 판정한다:
  - **`consumes_egui_input`** — 포커스된 본문에서 호스트 egui가 winit 키와 IME를 받을 수 있게 한다. 플러그인이 자체 UI에서 입력을 받으려면 기본값 `false`를 유지한다. 이 값으로 렌더러나 네이티브 포커스가 바뀌지는 않는다.
    - **egui-mesh** — Linux X11에서 SDK 버튼에 Space를 눌렀다 떼어 측정했다. 기본값에서는 `Key` 누름과 뗌, 클릭 한 번을 받았다. `true`에서는 호스트 egui 경로가 키를 가져가 버튼에 도달하지 않았다. IME는 코드로 확인했다. 호스트가 받은 조합은 mesh로 중복 전송하지 않으며, 호스트가 받지 않은 조합은 포커스와 조합 시작 대상을 확인한 뒤 mesh에 보낸다.
    - **webview** — `true` 선언으로 시험 탭을 열어 Space를 보냈다. 네이티브 문서 안의 입력은 실측하지 않았다. 코드상 호스트 창으로 온 키·IME에는 같은 egui 판정을 쓴다. 문서가 직접 받은 입력은 플랫폼 WebView가 처리하며, 호스트에 넘긴 단축키는 별도 포워딩 경로로 간다.
    - **remote** — `true` 선언으로 시험 탭을 열어 Space를 보냈다. 코드상 호스트 창의 키·IME에는 같은 egui 판정을 쓴다. 일반 remote는 mesh 입력 수신자가 아니며 이 선언으로 키·IME 전송 채널이 생기지 않는다. attach의 mesh 미러는 별도 대상이다.
    - 판정 경로는 `focused_surface_takes_egui`, `window_feeds_key`, `ime::route`, `surface_input_destination`이다. 팝업이나 단축키가 먼저 가져간 입력은 본문으로 보내지 않는다. 탐색기의 편집칸 판정도 이 플래그 하나로 활성화되지 않는다.
  - **`zoomable`** — 줌 in/out/reset 단축키·명령 팔레트를 이 kind 의 surface 에 `surface.zoom_requested` 요청으로 보낸다(예: markdown). host 는 plugin kind 의 설정 값을 바꾸지 않고, 배율은 plugin 이 정한다(아래 "zoom 요청 받기").
  - **`egui_copy`** — 폐기 예정. 편집 결과 회신(`edit_outcome`)을 약속한 plugin 에는 효과가 없다(편집 키 판정이 요청으로 보낸다). 약속하지 않은 plugin 이면 copy 단축키를 이 kind 의 egui-mesh surface 에 `Copy` wire 이벤트로 forward한다. plugin 자신의 egui `Context` 가 텍스트 선택(selectable label/`TextEdit`)을 복사하면, SDK 의 `paint`·`repaint_last` 가 그 텍스트를 `CopyText` 알림으로 host 에 보낸다. 화면이 바뀌지 않아 프레임 송신을 생략해도 알림은 나간다. host 는 알림을 보낸 plugin 의 id 와 함께 일회성 큐에 담는다(`PluginManager::take_copied_texts`). plugin 이 OS 클립보드에 직접 쓰지 않는 이유는 네이티브 Wayland 에서 selection 을 Tasty 프로세스가 소유하고 plugin 의 `arboard` 는 X11 만 쓰기 때문이다. App 은 pump 직후 이 큐를 꺼낸다. egui-mesh popup·surface 의 결과는 호스트 공통 복사 함수가 클립보드에 쓰고 토스트를 띄운다([클립보드](../features/clipboard/index.md#egui-mesh-surface-입력칸의-붙여넣기복사잘라내기)). markdown 이 webview 로 전환된 뒤([WebView 호스트 계약](../design/systems/webview.md)) 현재 이를 선언하는 번들 plugin 은 없다.
  - **`copy_path`** — select-all / copy-path 단축키(선택 항목 경로 복사) 소비(예: explorer).
  - **`egui_paste`** — 편집 결과 회신을 약속하지 않은 plugin 이면 paste 단축키를 이 kind 가 소비한다. host 는 terminal paste 로 흘리지 않고 포커스된 egui-mesh surface 에 `Paste` wire 이벤트(클립보드 내용 없음)를 보낸다. SDK 는 내용 없는 `egui::Event::Paste` 로 바꾸고, plugin 이 클립보드에서 필요한 형식을 직접 읽는다(예: image 는 이미지를 떠 있는 선택으로 붙인다). 텍스트를 싣는 `PasteText { text }` 와 잘라내기 `Cut` wire 이벤트도 있고 SDK 가 각각 `egui::Event::Paste(text)`·`egui::Event::Cut` 으로 바꾼다. host 는 키를 받는 egui-mesh popup 에 이 둘과 `Copy` 를 편집 키 판정 뒤 보낸다(capability 선언 없이, [클립보드](../features/clipboard/index.md#플러그인-팝업-입력칸의-붙여넣기복사잘라내기)). surface 에는 편집 결과 회신을 약속한 plugin 에만 `EditRequest` 로 보낸다([클립보드](../features/clipboard/index.md#egui-mesh-surface-입력칸의-붙여넣기복사잘라내기)). 회신을 약속한 plugin 의 이 kind surface 는 클립보드에 글자가 있으면 `paste_text` 요청을, 없으면 내용 없는 `paste` 요청을 받는다.
- **`name_from_param`** — 자동 탭 명명 시 basename 을 파생할 params 키. 선언하면 그 키 값의 basename 을 탭 표시명으로 쓴다(예: markdown/image 는 `"file"`, explorer(builtin)는 `"path"` → `README.md`). 미선언이거나 params 에 그 키가 없으면 kind 표시명(`display_name_i18n_key`)으로 fallback. host 의 `kind == "markdown"` basename 명명 하드코딩을 대체. host 내장 kind 는 그 사이에 `SurfaceKindDef::tab_name_from_params`(create 에 넘길 cwd 와 params 를 받는 함수)를 둘 수 있다. explorer 는 이것으로 capture 한 preset 의 이름을 짓는다([explorer](../surfaces/explorer/index.md#저장복원)). 매니페스트 필드가 아니라 플러그인 kind 는 쓰지 않는다.
- **`records_recent`**(기본 false) — 이 kind 의 surface 를 파일로 열 때 host 가 "최근 연 파일" 목록에 kind 별로 기록할지. host 는 특정 kind 이름을 모르고 이 플래그로 기록 대상을 판정한다(generic per-kind). plugin 은 host 의 generic `recent.query {kind}` IPC 로 자기 최근 목록을 조회한다(예: markdown 주소창 드롭다운). 예: markdown 은 `true`.
- **`convert_requires_input`**(기본 false) + **`convert_input_popup`** — 이 kind 로 convert 하려면 host 가 먼저 "파일 입력 팝업"을 띄워야 하는지, 그리고 그때 열 이 plugin 의 팝업 **local id**. host 는 kind 이름·event key 하드코딩 없이 이 데이터만 따라 `<plugin_id>/<popup_id>` 팝업을 `open_popup_instance` 로 연다(payload 의 `surface_id` 로 제자리 변환 / 새 탭 분기). 예: markdown 은 `convert_requires_input = true`, `convert_input_popup = "file-open"`([파일 핸들러 (File handler)](../features/file-handler/index.md)). 미선언이면 빈 params 즉시 변환.
- **host 기능 능력**(`[[surface_kinds]]` 의 bool 키) — host 가 특정 문서 kind 를 위해 제공하는 기능을 켠다. host 는 kind 이름이나 plugin ID 로 판정하지 않는다. 등록 때 값을 한 번 정해(`KindCapabilities::resolve`, `src/runtime/surfaces/surface_registry/capabilities.rs`) kind 정의와 그 정의로 만든 surface 에 싣는다:
  - **`address_band`** — host 가 그리는 주소 띠(주소 입력·뒤로·앞으로·새로고침, attach 로 받는 문서의 수신 표시)와 주소창 포커스 단축키, 그리고 같은 일을 하는 에이전트 IPC(`surface.html_nav`·`surface.html_back`·`surface.html_forward`·`surface.html_reload`).
  - **`inset_notices`** — 페이지 위에 쌓는 안내 카드 중 스크립트 게이트가 맡지 않는 것(attach 로 받는 문서의 크기 안내). 주소 띠와 독립이다. 해석된 `inset_notices` 가 false 이면 크기 안내를 그리지 않는다.
  - **`script_gate`** — 문서마다 스크립트와 원격 콘텐츠를 판정하는 게이트(`attach_script_gate`), 그 차단 안내 카드(스크립트·원격 콘텐츠, 허용 버튼 포함)와 허용·조회 IPC(`surface.script_gate`·`surface.script_gate_allow`·`surface.html_remote_allow`). 안내 카드는 `inset_notices` 선언과 관계없이 그린다. 게이트를 붙이고 허용 수단을 주지 않는 조합을 만들지 않기 위해서다.
  - **`opens_url`** — mirror workspace 의 새 HTML 피커가 고른 원격 파일을 이 kind 로 연다. `mirror_viewer` 도 함께 선언해야 한다.
  - **`remote_http_serve`** — attach 서버가 이 kind 문서의 하위 파일과 HTTP 응답을 client 에 제공한다([HTML 전송](html-transfer.md)). 원격 파일 열기는 viewer 를 협상한 연결에서만 이 kind 를 고른다.
  - **`mirror_viewer`** — attach mirror 에서 서버 문서를 이 kind 의 원격 entry viewer(`remote.html_entry`)로 연다. 서버는 같은 kind 가 `remote_http_serve`(문서·하위 파일·HTTP 제공)와 `address_band`(문서 출처 기록)도 선언했을 때만 그 surface 를 viewer 로 알린다. client 쪽 kind 는 `mirror_viewer` 만 있으면 된다.
  - **`remote_control`, `remote_display`** 두 값은 선택적 불리언이다. 어느 한쪽이 false면 워크스페이스 연결에서 이 kind의 원문·문서 viewer·mesh를 제공하지 않는다. 생략하면 기존 경로를 유지한다. true만으로 새로운 입력·파일 권한을 얻지 않는다.
  - **`mirror_mesh`** false면 등록된 egui-mesh도 원격 전송에서 제외한다. 생략하면 현재 소유자가 등록한 활성 mesh만 허용한다. 원문과 mesh를 모두 제공할 수 있으면 워크스페이스 연결은 원문을 우선한다. 선택할 수 없을 때는 원본을 유지하고 상대 쪽 자리를 placeholder로 보낸다. 기존 host는 새 키를 무시하므로 구버전 host에서 이 키를 접근 제어 수단으로 사용하지 않는다.
  - **`mirror_content`** — attach mirror 에서 서버가 준 원문을 이 kind 가 다시 그린다(`remote.file`). 원격 파일 열기의 대상이 된다([attach 동작](attach-behavior.md#markdown-content-채널)).
  - **`bed_focus`** — 바탕 포커스 상태를 받는다([포커스 정책](../design/policies/focus.md#surface-포커스-표현)). 페이지가 바탕을 host 테마 값으로 칠한다는 약속이다. 선언하지 않은 kind 는 host 가 leaf 위쪽에 포커스 띠를 그리고 페이지·프레임을 그 아래에 둔다. 선언한 kind 에는 띠가 없어, 페이지가 약속을 지키지 않으면 포커스가 보이지 않는다.
  - 모든 기능의 기본값은 false 다. 공식 플러그인과 같은 이름이나 ID를 써도 선언한 기능만 켜진다.
  - attach mirror 의 client 는 서버 descriptor 가 알린 `kind` 를 자기 쪽에서 찾는다. 서버와 client 에 같은 이름의 kind 가 같은 능력을 선언해야 mirror 가 문서를 보인다.

변환 입력 popup 요청은 pending popup queue로 전달해 렌더 중 직접 상태를 변경하지 않는다.

파일 surface가 열고 있는 파일 경로를 플러그인이 바꿨다면(다른 이름으로 저장 등) 호스트에도 알린다. 호스트는 그 surface의 탭 제목(`name_from_param`), 레이아웃 저장·복원 경로, `surface.file.list` 같은 조회 결과를 자기 기록에서 읽는다. 전용 setter는 없다. 그 kind의 제자리 변환 메서드(image는 `surface.file.open`에 `kind: "image"`를 지정, markdown은 `markdown.navigate`)를 같은 `surface_id`와 새 경로로 호출한다. 호스트는 surface ID를 유지한 채 플러그인 surface를 닫았다가(`destroy_surface`) 새 경로로 다시 만든다(`create_surface`). 그래서 감시 대상도 새로 등록되지만 undo·확대 같은 문서 상태는 이어지지 않는다.

이 호출은 플러그인 처리 스레드(`paint`·`handle_ipc_method`)에서 직접 하지 않는다. 자기 surface를 다시 만드는 변환을 처리 스레드에서 기다리면 호출이 `host.call` 시한(60초)까지 끝나지 않고, 그동안 다른 플러그인도 응답 없음으로 재시작된다(image surface에 `surface.file.open`을 다시 호출해 확인했다). image 플러그인은 `HostHandle`을 복제한 별도 스레드에서 호출하고 결과는 경고 로그로만 남긴다.
등록 때 local popup ID에 plugin ID를 붙이며 payload의 surface_id가 제자리 변환과 새 탭 열기를 구별한다.

> Markdown은 플러그인에서 파일 크기를 읽고 실행 중 등록한 확인 팝업을 `popup.show`로 연다.

### WebView 스크립트 재사용

같은 surface에서 생성하는 HTML마다 같은 스크립트가 필요하면 생성·복원 때 한 번만 등록한다. 호스트 API 버전은 그대로다. Windows GUI의 지원 여부는 실제 등록 결과로 판별한다.

```rust
let script = match host.set_webview_script(sid, "viewer.js", Some(SOURCE)) {
    Ok(Some(entry)) => format!(
        r#"<script src="{}" onerror="document.title='load failed'"></script>"#,
        entry.url
    ),
    _ => INLINE_SCRIPT.to_owned(),
};
```

- `script`를 surface별로 보관하고 문서를 갱신할 때마다 `webview.set_url`로 보내는 HTML에 넣는다. 성공한 경우 이후 요청에는 주소만 들어간다. `surface.webview_created` 때 다시 등록할 필요가 없다. 플러그인 재시작 뒤에는 다시 등록한다. 해제는 `host.set_webview_script(sid, "viewer.js", None)`이다.
- 어떤 등록 오류든 그 surface에서는 재시도하지 않고 기존의 안전한 인라인 코드(`INLINE_SCRIPT`)를 사용한다. Linux·macOS·헤드리스의 미지원 응답은 `-32000`과 `webview.set_script: not supported on this host`다. 이 메서드가 없는 호스트에서 현재와 같은 권한 게이트는 미등록 메서드를 `-32001`로 거절한다. 구 버전의 특정 오류 코드에 의존하지 않는다.
- 등록 성공 뒤에도 리소스 요청이 실패할 수 있다. 페이지의 `onerror` 등으로 실패를 표시한다. 기존 스크립트 설정과 페이지 보안 정책이 실행을 허용해야 한다. 하위 프레임 탐색이 시작되면 추가 스크립트 요청도 거절된다. [대상·이름·한도·문서 수명](../design/systems/webview.md#플러그인-스크립트-등록)을 참고한다.

#### Windows 예제 확인

별도의 debug 인스턴스와 같은 고유한 `TASTY_HOME`을 쓰는 PowerShell에서 다음과 같이 설치한다. `$stage`는 홈 아래의 새 폴더다. 실행 파일과 매니페스트는 [예제](../../crates/tasty-plugin-sdk/examples/webview_script.rs)에 있다.

```powershell
cargo build --locked -p tasty-plugin-sdk --example webview_script
$stage = Join-Path $HOME ([guid]::NewGuid().ToString())
Copy-Item crates/tasty-plugin-sdk/examples/webview_script $stage -Recurse
Copy-Item target/debug/examples/webview_script.exe $stage
$tasty = (Resolve-Path target/debug/tasty.exe).Path
& $tasty plugin install $stage --allow-unverified
& $tasty new workspace --type webview_script
& $tasty plugin logs org.example.webview-script
```

1. 첫 문서에서 `page 1 runs 1`을 보고 공통 새로고침(기본 F5)을 한 번 눌러 `page 2 runs 1`을 확인한다. 예제는 제목과 본문에 같은 값을 쓴다. Windows에서는 본문이나 WebView2 개발자 도구의 제목을 읽는다. `debug.webview.snapshot`은 macOS 전용이다. 로그에는 해당 surface의 `registration #1 OK`가 한 줄만 있어야 한다. 미지원 호스트에서는 `using inline` 한 줄과 같은 본문 표식을 확인한다.
2. 등록 주소는 개발자 도구에서 `script` 요소의 `src`로 확인한다. 별도로 연 예제 surface의 문서와 원래 surface에서 `load_url`로 연 격리된 HTTP 시험 페이지에서 이 주소를 일반 스크립트로 요청한다. Network 탭에서 404와 표식 미실행을 확인한다. 외부 페이지 시험은 이후 절차와 분리해 새 surface로 반복한다.
3. 소유 플러그인의 `release_hidden_webview`를 켜고 탭을 숨겼다 다시 표시한다. view 재생성 뒤에도 표식과 등록 한 줄이 유지돼야 한다. 다음 F5는 UTF-16 2 MiB를 넘는 세 번째 문서를, 그다음 F5는 같은 본문의 명시적 재로드를 요청한다. 둘 다 `page 3 runs 1`이어야 한다.
4. 다음 F5는 등록을 해제하고 옛 주소를 다시 쓴다. Windows에서 `unregistered` 로그와 404, 본문의 `blocked`를 확인한다. 별도 활성 등록을 둔 상태에서 플러그인을 비활성화한 뒤 다시 활성화해 옛 주소가 거절되는지도 확인한다. 기존 플러그인의 인라인 문서와 [원격 파일 응답](html-transfer.md)은 각각 따로 확인한다.

### 파일 핸들러 (detector + handler)

확장자 → surface 매핑. `[[contributes.detector]]`(확장자 규칙) + `[[contributes.handler]]`(`action = open_surface{surface_kind}`). handler `id` 는 short name — install 단계가 `<plugin_id>/<id>` 로 자동 prefix. priority 동순위면 owner tiebreak `user > plugin > host`. 예: [image](../surfaces/image/index.md)·[markdown](../surfaces/markdown/index.md).

### 훅 핸들러 (webhook/hook 트리거)

`[[contributes.hook_handler]]` — 인바운드 웹훅 또는 내부 hook 이벤트가 발사됐을 때 실행할 **IpcSequence**(고정 IPC 호출들 + 페이로드 값 치환)를 선언한다. plugin 은 `action.kind = "ipc_sequence"` 만 쓸 수 있고 셸(`shell_command`)은 타입 레벨에서 배제된다(host/user 전용). `source` 로 트리거 출처를 게이트한다 — `webhook`(외부 HTTP) / `hook`(내부 이벤트) / `any`. handler `id` 는 short name(`[a-z0-9-]{1,32}`) → install 단계가 `<plugin_id>/<id>` 로 자동 prefix. priority 동순위면 owner tiebreak `user > plugin > host`.

plugin 이 자기 훅 핸들러를 웹훅에 붙이려면 `webhook.register` 를 호출한다 — plugin 은 **인라인 sequence 를 못 쓰고 자기 소유(`<plugin_id>/…`) 핸들러 id 만** 바인딩할 수 있다(임의 시퀀스는 owner=Local 전용 채널).

### 완료 판정 전략 (agent task `Custom` dispatch 완료 판정)

`[[contributes.completion_strategy]]` — `agent.task_create` 의 `TaskCommand::Custom.poll` 이 이름으로 참조할 수 있는 완료 판정 전략을 선언한다(자세한 모델·결정 사항은 [agent-runner](agent-runner.md)의 "완료 판정 전략 레지스트리" 참고). `spec.kind = "poll"`(`poll_method`/`state_field`/`terminal_states` 등, `PollSpec` 과 1:1) 또는 `"push"`(`notify_via`: 자기 자신 또는 host 소유 훅 핸들러 id + 필수 `timeout_ms`). `poll_method` 와 `default_for_methods`(이 전략을 기본으로 사용할 IPC 메서드 목록)는 plugin 소유면 자기 namespace(`<plugin_id>.*`) 만 가리킬 수 있다. id 는 short name → install 단계가 `<plugin_id>/<id>` 로 자동 prefix.

### 상속 환경변수 제거 (`contributes.strip_inherited_env`)

Tasty를 다른 도구의 세션 안에서 띄우면 그 도구가 자기 자식에 넣은 세션 표지·비밀 변수가 Tasty 프로세스에 남는다. 플러그인은 이 변수를 Tasty가 띄우는 자식에게 넘기지 않도록 선언한다. 권한 토큰은 필요 없다.

```toml
[contributes.strip_inherited_env]
names = ["VENDOR_SESSION_ID"]                                   # 이름이 같으면 지운다
prefixes = ["VENDOR_PLUGIN_OPTION_"]                            # 이름이 접두사로 시작하면 지운다
values = [{ name = "AI_AGENT", prefixes = ["vendor_", "vendor/"] }]  # 이름이 같고 값이 접두사로 시작할 때만 지운다
```

- 적용 대상: 터미널 셸, surface 훅, 전역 훅, hook_handler 직접 실행, 작업 자식(Run·후처리·reduce custom 셸). 다섯 경로가 `tasty_utils::process::is_stripped_inherited_env` 하나로 판정한다.
- 적용 조건: 플러그인이 설치돼 있고 사용자가 비활성화하지 않았으면 적용한다. 프로세스 기동·hello 완료나 기동 실패로 인한 자동 비활성화와는 관계없다. 호스트는 부팅 때 엔진이 첫 셸(복원 셸 포함)을 만들기 전에 설치 목록을 읽어 규칙을 반영하므로 첫 자식부터 적용된다. 번들 갱신도 그보다 먼저 끝나 갱신된 매니페스트의 선언이 쓰인다.
- 변경 시점: 비활성화·제거하면 그 플러그인의 규칙이 빠지고, 다시 활성화하면 규칙이 돌아온다. 이미 실행 중인 자식의 환경은 바뀌지 않으며 이후 만드는 자식부터 적용된다.
- 사용자가 직접 넣는 설정과 이름공간을 공유하면 `prefixes` 대신 `names`나 `values`로 좁힌다.
- `TASTY_`로 시작하는 이름·접두사는 매니페스트 검증에서 거부한다. 바깥 Tasty 인스턴스 신원(`OUTER_IDENTITY_ENV`) 제거와 셸의 자기 신원 재주입은 본체가 정한다. `CMUX_*`도 본체가 지운다.
- 이름은 영문자·숫자·밑줄이며 숫자로 시작하지 않는다(1..=128자). `values`의 값 접두사는 비어 있을 수 없다.
- 예: [Claude 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md#tasty-자식에서-지우는-세션-변수), [Codex 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md#tasty-자식에서-지우는-세션-변수).

### agent task provider

플러그인이 IPC namespace `<p>` 를 소유하고 활성이면 agent task 의 `"provider": "<p>"` 를 받을 수 있다. 별도 매니페스트 선언은 없다. 플러그인은 `<p>.spawn`·`<p>.tell`·`<p>.state` 를 구현하고 훅에서 `agent.task_turn_report` 로 턴 시작·끝을 보고한다. 판정은 설치 목록과 설정만 보므로 프로세스가 준비되기 전에도 같다. 계약과 오류 문구는 [작업 러너 §agent task](agent-runner.md#agent-task)에 있다. 예: [Claude 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md), [Codex 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md).

### CLI 호출자 문맥 (`contributes.caller_context`)

다른 프로그램(에이전트 CLI 등)의 도구 호출 안에서 실행한 `tasty`가 그 프로그램의 어느 대화에서 왔는지 플러그인 명령에 알린다. 본체 CLI는 이 선언을 해석해 dynamic plugin 요청의 `_tasty_context`에 싣는다. 해석 규칙과 필드 표는 [CLI 구조](cli-structure.md#호출자-환경-caller_contextrs)에 있다. 권한 토큰은 필요 없다.

```toml
[[contributes.caller_context]]
provider = "vendor"                 # _tasty_context.provider 값
id_env = "VENDOR_THREAD_ID"         # 있으면 이 provider의 호출자
id_format = "uuid"                  # "text"(기본, 비어 있지 않은 UTF-8) | "uuid"
id_field = "thread_id"              # ID를 실을 키
path_env = [{ env = "VENDOR_HOME", field = "vendor_home" }]  # 절대 경로로 실을 변수
executable = "vendor"               # PATH에서 찾아 execution으로 싣는다(선택)
suppress_env_surface = true         # 기본값. 호출자가 있으면 TASTY_SURFACE_ID로 surface를 채우지 않는다

[contributes]
requires_caller_context = ["vendor"]  # 다른 플러그인이 선언한 provider의 형식 오류를 이 플러그인 명령도 거절한다
```

- 적용 범위: 유효한 호출자의 문맥은 모든 플러그인의 dynamic 명령에 실린다. 형식 오류 거절은 선언한 플러그인 명령과 `requires_caller_context`에 그 provider를 적은 플러그인 명령만 한다. 무관한 플러그인 명령은 값이 없을 때처럼 동작한다.
- 적용 시점: CLI가 설치된 매니페스트를 직접 읽으므로 플러그인 프로세스가 준비되지 않아도 첫 호출부터 적용된다. 비활성화한 플러그인의 선언도 읽는다. 문맥을 받은 쪽이 provider가 꺼져 있음을 알리고 다른 surface로 대신하지 않게 하기 위해서다.
- 검증: `provider`는 소문자로 시작하는 소문자·숫자·`_`·`-`(64자 이하)이며 한 매니페스트 안에서 겹치지 않는다. 환경 변수 이름은 영문자·숫자·밑줄이고 `TASTY_`로 시작할 수 없다. 필드 이름은 소문자·숫자·`_`이며 `provider`·`implicit`·`execution`은 쓸 수 없고 서로 겹치지 않는다. `executable`은 경로가 아닌 프로그램 이름이다.
- 받는 쪽은 값을 다시 검증한다. 환경 변수일 뿐 인증된 신원이 아니다.
- 예: [Codex 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md#codex-부모에게-결과-반환), [Claude 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md).

### 셸 통합 확장 스크립트

Tasty가 주입하는 bash·zsh 프롬프트 함수는 OSC 133 D·A를 보낸 뒤 `$TASTY_PARENT_HOME/shell-integrations/`의 `*.sh`를 읽는다. 플러그인은 이 디렉터리에 스크립트를 써서 Tasty 터미널에만 셸 함수 같은 통합을 넣는다. 매니페스트 선언은 없다.

- 위치: 플러그인 프로세스의 `tasty_utils::path::tasty_home()` 아래 `shell-integrations/`. 셸은 자기를 띄운 인스턴스의 데이터 홈(`TASTY_PARENT_HOME`)을 읽으므로 debug·release 인스턴스의 스크립트가 섞이지 않는다.
- 파일 이름: `<플러그인 ID>.sh`(예: `com.tasty.codex.sh`). 다른 플러그인과 겹치지 않게 하며, 여러 개가 필요하면 `<플러그인 ID>.<이름>.sh`를 쓴다.
- 읽는 순서와 시점: 일반 파일만 C 로캘 바이트 순서로, 매 프롬프트마다 읽는다. 이미 열린 셸도 다음 프롬프트부터 새 파일을 읽으므로 스크립트는 여러 번 읽혀도 같은 결과가 나와야 한다(예: `if ! typeset -f name`).
- 오류: 한 스크립트가 0이 아닌 값으로 끝나거나 문법 오류가 나도 다음 스크립트와 프롬프트는 계속된다. 사용자가 errexit(bash `set -e`, zsh `setopt err_exit`)를 켰어도 같다. 각 스크립트는 errexit가 적용되지 않는 문맥(`source … || :`)에서 읽힌다. 따라서 스크립트 안의 실패한 명령도 셸을 끝내지 않는다. D는 스크립트를 읽기 전에 직전 명령의 종료 코드를 보낸다. 셸을 끝내는 `exit`은 막지 않는다.
- 셸 옵션: 목록을 모을 때만 glob 관련 옵션(bash nullglob·failglob·noglob, zsh는 `emulate -L zsh`)과 로캘을 바꾼다. 스크립트를 읽기 전에 원래대로 돌려놓는다. 사용자가 `set -f`(noglob)를 켰어도 스크립트는 모두 읽힌다. 스크립트는 사용자의 원래 옵션으로 실행된다.
- 사용자 설정을 덮어쓰지 않는다. 같은 이름의 사용자 함수·별칭이 있으면 정의하지 않는다.
- 설치·제거는 플러그인 명령이 맡는다. 호스트는 비활성화된 플러그인의 스크립트를 걸러내지 않으므로 스크립트가 실행하는 도구가 없을 때 원래 명령으로 넘어가게 작성한다.
- 매니페스트 선언 대신 파일 규칙을 쓰는 이유: 스크립트 내용이 설치 시점의 실행 파일 경로에 따라 달라지고, 셸 프롬프트가 호스트에 묻지 않고 바로 읽을 수 있어야 하기 때문이다.
- 예: [Codex 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md)의 `tasty codex install`.

### 도구 메뉴 항목 + popup

- `[[contributes.tool]]` — [도구 메뉴](../features/tools-menu/index.md)에 항목. `action.kind`: `event`(Event Bus 발화) / `open_surface`(탭 추가) / `open_popup`(`popup_id = <plugin_id>/<id>`) / `open_window`(`window_id`, 플러그인이 선언한 창). `order_hint` 오름차순(빌트인 0..99).
플러그인은 시작 시 `HostHandle::declare_popup`으로 팝업의 ID, 범위와 크기를 등록한다. 매니페스트 명령이나 도구 메뉴는 `action.kind = "open_popup"`과 `popup_id`로 창·surface 팝업을 연다. 플러그인이 직접 열 때는 `show_popup`에 대상을 전달한다. 콘텐츠는 `paint_popup`에서 그린다. [팝업 선언과 범위](../design/systems/popup.md)

### 계정 페이지

`[[contributes.account_pages]]`는 [계정 창](../features/plugin-system/index.md#계정-창)에 페이지를 등록한다. 호스트 API 1.2부터 읽으므로 `api_version = "1.2"`를 선언한다. 그보다 낮은 호스트는 이 플러그인을 거절한다.

```toml
api_version = "1.2"

[[contributes.account_pages]]
id = "main"                          # 플러그인 안에서 고유
title_key = "accounts_one.page_title"  # 목록에 보일 제목의 번역 키
popup_id = "accounts"                # 페이지를 그리는 팝업의 local id
```

- `title_key`는 호스트가 조회하므로 다른 플러그인과 겹치지 않게 [키 이름 규칙](i18n.md#키-이름과-겹칠-때)대로 짓는다.
- 플러그인은 `on_start`에서 `popup_id`와 같은 id를 `HostHandle::declare_popup`으로 선언한다. 페이지를 고르면 `open_popup`, 그릴 때마다 `paint_popup`, 다른 페이지로 옮기거나 창을 닫으면 `on_popup_closed`가 온다. 그리는 방법은 팝업과 같다([egui-mesh 채널](egui-mesh-channel.md#계정-창의-페이지)).
- 선언의 크기·배치·닫기 규칙은 쓰지 않는다. `paint_popup`이 받는 크기는 창의 페이지 영역이고 창 크기를 따라 바뀐다. 내용이 길면 플러그인이 스크롤한다.
- Tab이 페이지의 마지막 정지점을 지나면 창의 닫기 버튼으로, Shift+Tab이 첫 정지점을 지나면 목록으로 나간다. `EguiMeshPopup`이 알리므로 코드는 필요 없다. 입력칸이 Tab을 스스로 쓰게 하면(egui `EventFilter::tab`) 그 칸에서는 나가지 않는다.
- 페이지가 열려 있을 때 플러그인이 스스로 닫거나 프로세스가 끝나면 창은 멈춤 화면을 보인다. 사용자가 `Try again`을 누를 때만 다시 연다.
- 같은 팝업이 메인 창에 떠 있으면 호스트가 그 팝업을 닫고 계정 창에 연다. 도구 메뉴의 `open_popup`과 같은 `popup_id`를 쓰지 않는다.

예제 `crates/tasty-plugin-sdk/examples/account_page.rs`는 실행 파일 하나를 매니페스트 세 개로 설치한다. `account_page/one`과 `two`는 페이지를 하나씩 등록하고, `tool-only`는 도구만 선언해 계정 창에 나오지 않는다. 매니페스트 폴더에 실행 파일을 복사한 뒤 설치한다(Windows 는 `account_page.exe`).

```bash
cargo build -p tasty-plugin-sdk --example account_page --locked
for name in one two tool-only; do
  cp -r crates/tasty-plugin-sdk/examples/account_page/$name <staging>/$name
  cp target/debug/examples/account_page <staging>/$name/
  tasty plugin install <staging>/$name --allow-unverified
done
```

### CLI + IPC namespace

`[[contributes.ipc_namespace]]`의 prefix로 IPC를 받고 `[[contributes.cli]]`로 CLI 명령을 기여한다.
플러그인의 `handle_ipc_method`가 `<prefix>.*`를 처리한다.

- prefix는 소문자·숫자·`_`를 사용하고 `RESERVED_IPC_PREFIXES`의 호스트 예약어를 피한다.
  이 검사는 모든 매니페스트 load에 적용한다. `image`·`markdown`은 기존 번들이 공유하는 예외다.
- 공유 prefix 안의 호스트 메서드는 해당 번들의 inbound handler가 `host.call`로 되돌려 준다.
  다른 곳에서 같은 이름을 호출한다는 사실만으로 이 위임이 구현됐다고 판단하지 않는다.
- GUI 호스트가 직접 변환하는 이름(`host_converts`, 지금은 `surface.file.open`)은 외부 호출이든 다른 플러그인 호출이든 번들을 거치지 않는다.
  번들의 trampoline은 이 변환이 없는 헤드리스용으로 남는다.
- 처리 스레드(`paint`·`handle_ipc_method`)에서 자기 surface를 다시 만드는 호스트 호출을 기다리지 않는다.
  호스트는 옛 surface의 회수 확인을 그 처리 스레드에서 받아야 하므로 서로 기다리다 `host.call` 시한(60초)까지 멈춘다.
  위 "Surface kind" 절의 경로 알림처럼 별도 스레드에서 부르거나, 그런 메서드를 trampoline하지 않고 호스트가 직접 받게 한다.
- 오래 걸리는 메서드는 `ctx.defer()`로 답을 미룬다. 처리 스레드는 ping에도 답하므로 처리기 하나가 60초를 넘기면 plugin이 응답 없음으로 재시작된다.
  `defer()`가 돌려준 `DeferredReply`를 다른 스레드로 넘기고 처리기에서 바로 돌아오면 worker는 이 호출에 답하지 않고 다음 요청을 받는다.
  이때 처리기의 반환값은 버려진다. 답은 넘겨받은 스레드가 `DeferredReply::send(Ok(..))` 또는 `send(Err(IpcMethodError))`로 보낸다.
  - 호스트가 보낸 호출에만 쓸 수 있다. 자기 호출(`HostHandle::self_invoke`)에서는 `None`이다.
  - 한 호출에 한 번만 가져간다. 같은 호출에서 다시 부르면 `None`이다.
  - 처리기 안에서 부른다. 처리기가 돌아온 뒤 보관해 둔 ctx 복사본으로 부르면 그 호출은 이미 답했으므로 `None`이고, 그때 처리 중인 다른 호출의 답을 가져가지 않는다.
  - `send`는 값을 소비하므로 한 번만 보낸다. 연결이 끊겨 보내지 못하면 `false`를 돌려준다.
  - 보내지 않고 `DeferredReply`를 버리면 SDK가 `-32000` 오류로 답한다. 호출자가 기한까지 기다리지 않게 하기 위해서다.
  - namespace 요청 기한(150초) 안에 답한다. 넘기면 호출자는 `-32004` 만료 오류를 받고, 연달아 만료되면 plugin이 재시작된다([무응답과 늦은 응답](#무응답과-늦은-응답)).
- CLI top-level 이름과 alias 충돌은 실제 clap 명령 집합으로 등록 때 검사한다.
  충돌한 CLI 이름만 건너뛰고 warning을 남긴다. 플러그인 전체를 거절하지 않는다.
  하위 명령 이름 `help`는 호스트가 예약하므로 등록하지 않고 같은 warning을 남긴다.
- `[[contributes.cli]]`의 선택 필드 `help_group`은 루트 도움말에서 이 명령을 표시할 그룹이다.
  `basic`·`agents`·`background`·`automation`·`files`·`settings` 중 하나이며, 생략하거나 모르는 값이면
  "플러그인 명령" 그룹에 표시한다. 하위 명령의 선택 필드 `internal = true`는 훅·도우미가 호출하는
  내부 연동 명령을 그 plugin 도움말의 마지막 그룹으로 분리한다. 두 필드 모두 도움말 표시에만 쓰이며
  실행·권한·IPC에는 영향이 없다. 옛 매니페스트는 그대로 읽힌다([CLI 구조](cli-structure.md#도움말-표시-계약)).
- CLI의 `ipc_method`는 자기 prefix에 속해야 한다. `commands`는 팔레트·단축키 기여 목록이며 전체 IPC 허용 목록은 아니다.

선언된 인자 타입은 문서용 힌트가 아니다. flag와 stdin에서 받은 잘못된 타입은 요청 전체를 거절한다.
실패한 변환을 None으로 바꾸어 현재 대상이나 기본값으로 실행하지 않는다.
CLI에 직접 준 key는 stdin 값보다 우선하고 오류는 인자명과 잘못된 값을 설명한다.
`i64` 인자는 음수를 값으로 받는다. `--flag -1`과 `--flag=-1`이 같다. `u32` 인자에는 이 처리가 없어 `--flag -1`의 `-1`을 값으로 읽지 않고 거절한다.

값을 받는 인자(`string`·`u32`·`i64`)는 선택 필드 `allow_hyphen_values = true`로 `-`로 시작하는 값을 공백 뒤에 받는다. 프롬프트처럼 사용자가 쓴 문장을 값으로 받는 인자에 켠다.

```toml
flags = [
  { name = "prompt", type = "string", flag = "--prompt", allow_hyphen_values = true },
]
```

- 켜면 `--prompt -x`와 `--prompt '--task x'`가 값을 그대로 보낸다. 켜지 않은 인자에 `-`로 시작하는 값을 주려면 전처럼 flag는 등호 형태(`--prompt=-x`)로, positional은 `--` 뒤에 쓴다.
- 켠 flag에서 값을 빠뜨리면 다음 토큰을 값으로 받는다. `--prompt --help`는 도움말이 아니라 `--help`를 프롬프트로 보내고, `--prompt --force`의 `--force`도 값이 된다. 명령 끝에서 값을 빠뜨리면 전처럼 값이 없다는 오류다.
- 켠 positional은 `-x`를 값으로 받지만 그 명령이 아는 flag(`--help` 등)는 flag로 읽는다.
- positional을 켜면 그 하위 명령이 쓰는 같은 arg group의 값을 받는 flag(bool이 아닌 flag)도 모두 켜야 한다. 켠 positional이 값을 기다리는 동안에는 clap이 끈 flag의 값 자리에도 `-`로 시작하는 토큰을 넣기 때문이다.
- positional을 켜면 같은 arg group의 positional은 어느 것도(켠 그 인자 포함) `reject_repeat`를 켤 수 없다. 반복을 받는 positional은 값을 받은 뒤에도 다음 토큰을 자기 설정으로 판단해, 켠 positional이 받을 `-` 값을 모르는 인자로 남기거나 뒤따르는 flag까지 값으로 받는다.
- `bool` 인자에는 쓸 수 없다. 위 세 조건 중 어느 하나라도 어기면 매니페스트 검증 오류다. flag에서는 `reject_repeat`와 함께 켤 수 있다.
- `u32`·`i64` 인자에 켜면 `-`로 시작하는 값도 그 인자의 값으로 읽고 숫자 변환에서 판정한다. `i64`는 켜지 않아도 음수를 받는다.
- `path_kind`를 함께 켠 인자는 아래 경로 변환을 거친다. 값을 원문 그대로 보내는 것은 일반 문자열 인자뿐이다.
- 이 필드를 모르는 이전 Tasty는 필드를 무시한다. 그 Tasty에서는 flag는 등호 형태로, positional은 `--` 뒤에 써야 한다.

string 인자의 `path_kind`는 CLI가 호출한 디렉터리 기준으로 경로를 바꾼 뒤 보낸다. 플러그인 프로세스와 호스트는 사용자가 명령을 친 디렉터리를 모르기 때문이다.

- `directory` — 절대 경로로 바꾸고 디렉터리인지 검사한다.
- `file` — 절대 경로로 바꾸고 정규 파일인지 검사한다.
- `url_or_file` — `scheme://`로 시작하는 값(`https://…`, `file://…`)은 그대로 보내고, 그 밖의 값은 `file`처럼 다룬다. URL과 로컬 파일을 같은 인자로 받는 `tasty html open`이 쓴다.
- 검사에 실패하면 요청을 보내지 않고 인자명과 함께 오류를 낸다. 파일 내용은 검사하지 않는다.
- 예외: 아래 `remote_attach.methods` 에 선언한 메서드가 숫자 `--workspace` 나 `--pane` 으로 attach mirror 를 가리키면 경로 인자를 바꾸지 않고 그대로 보낸다. 경로는 실행할 서버 기준이라 서버 plugin 이 절대 경로인지·있는지 확인한다. CLI 는 보내기 전에 `attach.agent_target` 으로 mirror 인지 묻고, 묻지 못하면 로컬로 다룬다.

### 원격 attach 실행 (`contributes.remote_attach`)

attach holder 가 서버에서 이 plugin 의 메서드를 실행하게 하려면 선언한다. host 는 provider 목록을 갖지 않고 이 선언으로만 허용한다. 계약은 [Attach 메커니즘](attach-behavior.md#원격-자식-에이전트-ipcstreamagent-children)에 있다.

```toml
[contributes.remote_attach]
methods = ["spawn", "tell", "kill"]   # 서버에서 holder 대신 실행할 자기 namespace 메서드(접두사 없이)
receive = "remote_receive"            # client 에서 원격 결과와 late_spawn 을 받을 메서드
relay_meta = ["my-meta-key"]          # 원격 자식에서 client 의 같은 surface 로 옮길 메타 키
```

- `ipc_namespace` 가 정확히 하나인 plugin 만 선언할 수 있다. 메서드 이름은 그 namespace 안의 이름이다.
- 서버 host 는 원격 호출에 `parent_external = attach:o<n>`·`attach_context`·`attach_target_surface` 를 넣는다. 일반 namespace 요청이 이 값을 실으면 host 가 거절하므로, plugin 은 `attach:` 부모와 `attach_context` 가 함께 있을 때만 원격 출처로 본다. 같은 plugin 의 공개 메서드가 `attach:` 부모의 자식을 바꾸지 못하게 막는 것은 plugin 몫이다.
- 원격 자식에서 다시 발화할 훅 이벤트는 `[[contributes.hook_events]]` 선언으로 정한다. `process-exit` 는 선언 없이 옮긴다.
- plugin 고유 결과는 서버 plugin 이 `attach.child_notice{surface_id, key, payload}` 로 맡기고, client 의 `receive` 메서드가 `kind: notice` 로 받는다. `rejected` 는 다시 보내도 받을 수 없다는 뜻이므로 재시도를 멈춘다.

namespace 소유권은 설치 manifest에서 만든 NamespaceTable로 조회한다.
관리자와 IPC가 같은 Arc 핸들을 공유하며 부팅 때 한 번 설치한다. 조회 callback이나 별도 prefix 복사본은 두지 않는다.
표 갱신은 잠금 밖에서 계산한 뒤 한 번 교체하고 조회는 소유 여부를 값으로 돌려준다.
비활성화·재시작은 소유를 유지하며 패키지 제거가 소유를 없앤다.
허용된 호출은 소유자와 실제 매칭되는 활성 pre/post IPC extension만 준비한다.
self-loop·backoff로 건너뛸 hook은 시작하지 않고 소유자 기동 실패 때도 extension을 시작하지 않는다.

### 단축키 (commands)

`[[contributes.commands]]` — `id` · `default_keybinding` · `binding_mode`(`independent` 또는 `inherit:<host_action>`) · `scope`(`global`(기본) 또는 `surface`) · `action`(선택, `[[contributes.tool]].action` 과 동일한 `ToolAction`).

**scope 별 발화 조건**:

- `scope = "global"`(기본값) — **어디서나 동작한다.** 포커스된 surface 가 무엇이든(다른 plugin surface, 터미널 tab, 아무 surface 도 없는 상태 포함) 등록된 키를 누르면 발화. 단일 키는 다른 곳(터미널 입력 등)과 충돌하기 쉬우므로 **조합키만 권장** — `default_keybinding` 이 modifier 없는 단일 키면 매니페스트 validate 단계에서 거부된다(`scope = "surface"` 로 바꾸거나 조합키를 쓸 것).
- `scope = "surface"` — 이 플러그인이 만든 surface(`RemoteSurface`)에 포커스가 있을 때만 발화. 단일 키(F5 등)도 허용.
- 포커스된 plugin surface 가 있으면(어떤 plugin 이든) 그 plugin 의 커맨드가 scope 무관하게 최우선 후보가 된다 — "그 plugin surface 가 포커스되어 있다"는 조건 자체가 `surface` scope 의 조건을 이미 만족하기 때문. 포커스된 plugin surface 가 없을 때는 등록된 모든 plugin 의 `global` 커맨드만 후보가 된다. 호스트 `KeybindingSettings` 와 같은 키가 겹치면 **plugin 이 항상 우선**(자세한 우선순위 규칙은 [`key-mapping.md`](../design/policies/key-mapping.md#plugin-커맨드-단축키-우선순위)).

**동작 방식(`action` vs `handle_command`)**: `action` 을 선언하면 호스트가 `[[contributes.tool]]` 과 동일하게 그 액션(`event`/`open_surface`/`open_popup`/`open_window`)을 직접 실행하고, 옛 `command.invoke` IPC(SDK `handle_command`)는 이 커맨드에 대해 발사되지 않는다 — popup 을 여는 것뿐인 커맨드라면 `handle_command` 를 구현할 필요가 없다. `action` 을 선언하지 않으면 기존처럼 `command.invoke` → SDK `handle_command` 왕복 경로를 쓴다. Event Bus `command.invoked` owner-unicast 통지는 명령을 실행할 때 `action` 유무와 무관하게 발사된다(관찰용, 구독 안 해도 무방). attach 생성 대기 초안이 대상이면 걸어 두는 명령(popup 열기, 새 pane 초안의 `open_surface`)은 생성된 surface 에서 실행할 때 통지하고, 생성이 실패해 버리면 통지하지 않는다. 새 탭·surface 분할 초안의 `open_surface` 는 초안이 기댄 기존 pane 에 바로 열고 그때 통지한다. 실행할 수 없는 명령은 알리지 않는다: `action` 이 `scope = "surface"` popup 을 여는데 대상 surface 도 초안도 없거나(단축키·팔레트), 팔레트 요청을 처리할 때 그 창이 사라졌거나, 고른 surface·생성된 surface 가 실행 전에 사라졌거나, 팔레트에서 초안을 대상으로 고른 명령이 입력 뒤 걸어 둘 명령으로 바뀌었거나, 팔레트의 `open_surface` 를 처리할 때 대상 초안이 이미 끝났거나, `open_surface` 를 열 pane(입력 때 정한 pane)이 그 사이 사라졌으면 실행도 통지도 하지 않는다. pane 이 사라졌을 때 다른 pane 으로 바꾸어 열지 않는다.

### 설정 페이지

`[[contributes.settings_pages]]` — [설정 창](../features/settings/index.md)에 sub-tab 동적 등록. `category`(appearance/general/keybindings/plugin/…). 플러그인 비활성 시 sub-tab 자동 소멸. 예: [markdown](../surfaces/markdown/index.md).

`[[contributes.settings_pages.items]]` 의 `kind` (공통 필드: `id` · `label_key` · `storage_key`):

- `font_override` — surface 폰트 override. host 가 `plugin_font_overrides.<storage_key>` 슬롯에 read/write (아래 generic 컨트롤과 **별개 전역 네임스페이스**).
- `toggle` — on/off. `default`(bool). host 는 Switch 로 렌더, bool 저장.
- `select` — 드롭다운. `options = [{ value, label_key }]` + `default`(반드시 options.value 중 하나). Select 로 렌더, 선택 value(문자열) 저장.
- `number` — 수치. `default`(f64) · `min`/`max`(선택; 주어지면 min≤default≤max) · `suffix_key`(선택, 단위 i18n 키). 설정 창의 [숫자 한 모양](../features/settings/screens/settings.md#숫자-입력-한-모양)으로 렌더(mono Input + 필드 밖 정적 suffix, **확정 때만** min/max 로 끌어온다), f64 저장(`integer = true` 항목은 정수 저장, 아래).
  - `integer`(선택 bool, 생략 시 `false`) — `true` 면 정수만 받는 항목으로 선언한다. 이때 `default`·`min`·`max`(선언한 것)는 TOML 정수 꼴(`default = 3`)로 적어야 하고 크기 상한은 없다. 실수 꼴은 값이 정수여도 받지 않는다. 맞지 않는 선언(예: `integer = true` 에 `default = 12.0`, `default = 6.5`, `min = -0.5`, `max = inf`)은 매니페스트 검증 오류 `contributes.settings_pages '<page>' item '<id>': integer number <필드> (<값>) must be a TOML integer (no decimal point or exponent)` 로 거절된다. 사용자 플러그인은 Plugins › Add 검토에서 이 원인과 함께 막히고(검토 뒤 설치 요청에서 걸리면 `invalid plugin manifest`), 이미 놓인 패키지는 발견 때 건너뛰어 그 플러그인과 설정 페이지가 실리지 않는다. 공식 번들은 첫 부팅이면 복사된 뒤 발견 때 건너뛰고, 설치본이 있으면 강제가 아닌 갱신을 건너뛴다. 이 키를 모르는 이전 Tasty 는 키를 무시하고 소수도 받으므로, plugin 은 읽을 때 정수가 아닌 값을 스스로 처리한다. 정수 선언 항목은 설정 창이 확정한 값을 정수(`Integer`)로 저장하고 설정 파일에는 TOML 정수(`count = 12`)로 적는다. 친 값은 십진 꼴(`12.7`)이든 지수 꼴(`1.5e3`)이든 f64 를 거치지 않고 글자가 나타내는 수를 0 쪽으로 잘라 선언 경계로 맞추므로(i64 밖은 끝값) 2^53 을 넘는 정수도 그대로 남는다(시험 `an_integer_declared_number_commits_a_typed_fraction_as_an_integer`·`a_big_integer_bound_commits_and_reads_exactly`·`a_typed_exponent_previews_and_commits_the_same_integer`, 규칙은 `crates/tasty-plugin-manifest/src/settings_rule.rs` 의 `IntegerRule`). 정수 선언의 `min`≤`default`≤`max` 검증은 적은 정수 그대로 비교하므로 f64 로는 같아지는 2^53 밖의 역전도 거절한다. 판정 조건의 정본은 `crates/tasty-plugin-manifest/src/tests.rs` 의 `settings_pages_number_integer_rejects_float_literals`·`settings_pages_number_integer_accepts_integer_literals`·`settings_pages_integer_declaration_compares_exact_integers` 다.

`[[contributes.settings_pages.rules]]` — 같은 페이지 항목 사이의 관계 규칙(선택). 규칙 하나는 `id`(페이지 안에서 고유, 항목 `id` 와 같은 형식) · `message_key`(어긋났을 때 보일 문장의 번역 키, plugin 이 번역을 준다) · `when`(조건 하나) · `require`(조건 배열, 하나 이상)다. 조건은 `{ item = "<항목 id>", equals = <값> }` 또는 `{ item = "<항목 id>", one_of = [<값>, …] }` 이다. `when` 이 참이면 `require` 가 모두 참이어야 하고, 거짓인 `require` 의 항목이 어긋난 항목이다. 예(codex: 자동 우회를 켜면 두 정책이 `inherit`):

```toml
[[contributes.settings_pages.rules]]
id = "bypass-needs-inherit"
message_key = "codex.settings.rule.bypass_needs_inherit"
when = { item = "auto_bypass", equals = true }
require = [
    { item = "default_approval_policy", equals = "inherit" },
    { item = "default_sandbox_mode", equals = "inherit" },
]
```

- 조건의 `item` 은 같은 페이지 항목의 `id` 다(`storage_key` 가 아니다). `toggle`·`select` 항목만 가리킬 수 있고 값은 그 kind 의 값(`toggle` 은 bool, `select` 는 `options` 의 `value` 문자열)이다. `number`·`font_override` 항목은 가리킬 수 없다.
- 매니페스트 검증은 규칙 `id` 형식·중복, 빈 `message_key`·`require`, `equals`·`one_of` 를 둘 다 적거나 하나도 적지 않은 조건, 비었거나 배열이 아닌 `one_of`, 페이지에 없거나 가리킬 수 없는 항목, kind 와 형이 다르거나 선택지 밖인 값, 한 규칙의 `when` 과 `require` 가 같은 항목을 가리키는 것, 선언의 `default` 조합이 어떤 규칙에 어긋나는 것을 거절한다. 오류는 `contributes.settings_pages '<page>' rule '<id>': …` 꼴이고, 거절된 매니페스트가 막히거나 건너뛰어지는 길은 위 `integer` 와 같다. 필수 필드가 없거나 조건이 표가 아니면 매니페스트를 읽을 때 실패한다. 순환 검사는 없다(판정만 하고 값을 계산하지 않는다). 판정 조건의 정본은 `crates/tasty-plugin-manifest/src/tests/settings_relation_tests.rs` 의 `settings_pages_rules_malformed_shapes_fail_to_read`·`settings_pages_rules_invalid_declarations_fail_validation`·`settings_pages_rules_valid_declarations_pass` 다.
- 저장값으로 관계를 판정하는 함수는 `tasty_plugin_manifest::judge_relations` 다. 항목마다 저장값이 없거나 kind 와 형이 다르면 선언의 `default` 로, 그 밖에는 저장값 그대로(`select` 의 선택지 밖 문자열 포함) 판정한다. 정본 시험은 같은 파일의 `effective_values_fall_back_to_defaults_only_for_missing_or_mistyped_values`·`values_are_looked_up_by_storage_key_and_resolved_per_item`·`results_follow_declaration_order_and_copy_the_rule_values` 다.
- 설정 창은 이 규칙으로 판정한다. 거짓인 `require` 의 항목은 행 아래에 그 규칙의 `message_key` 문장을 한 줄씩(선언 순서) 보이고, 조건 항목에는 표시가 없다. 창이 값을 쥐는 순간(편집 직후, 그렇게 저장된 값으로 연 직후)부터 보인다. 어긋남이 있는 동안 그 L1 탭과 L2 항목에 표지가 있고, Save 는 아무것도 저장하지 않고 창과 편집을 그대로 둔 채 푸터에 개수와 Show 를 보인다([설정 창 Save / Cancel](../features/settings/screens/settings.md)). 판정은 창의 플러그인 페이지 전부를 Save 가 합칠 후보 값으로 한다. 정본 시험은 `src/view/settings/ui/tests/plugin_rules_tests.rs` 의 `save_judges_the_merged_candidate`·`values_broken_before_the_window_opened_still_block` 과 `plugin_rules_save_tests.rs` 의 `a_blocked_save_keeps_the_window_and_show_goes_to_the_item` 이다. plugin 을 실행하는 시점에도 host 가 맞춘 뒤의 값으로 이 규칙을 판정한다(아래 "실행 시점 맞춤").
- 이 키를 모르는 이전 Tasty 는 버전 조건을 통과해 실린 패키지의 `rules` 를 무시하고 관계를 판정하지 않는다. plugin 은 실행 때 쓰는 자기 관계 판정을 남겨 둔다.

`toggle`/`select`/`number` 값은 `plugin_settings.<plugin_id>.<storage_key>` 슬롯(`PluginSettingValue` = Bool/Integer/Number/Text)에 저장·영속된다 — `font_override` 의 전역 슬롯과 충돌하지 않는 plugin-scoped 네임스페이스. 설정 파일의 TOML 정수는 `integer` 선언 여부나 선언 유무와 관계없이 Integer 로 읽혀 `settings.get_plugin_setting` 응답과 `plugin.settings_changed` 에 JSON 정수(`12`)로, TOML 실수는 JSON 실수(`12.0`)로 나간다. JSON 수를 f64 로 읽는 plugin 은 두 꼴을 같은 수로 읽는다. 예: [html](../surfaces/html/index.md) 이 HTML viewer 설정(zoom/color scheme/allow remote content/sandbox scripts)을 이 방식으로 노출. webview kind 를 등록한 plugin 이면 이 저장 키들을 host 가 WebView 설정으로 적용한다([WebView 호스트 계약 "설정 출처"](../design/systems/webview.md#설정-출처--kind-를-등록한-plugin)). 실행 중인 Tasty 에서 이 값을 바꾸는 길은 설정 창 저장과, host 가 plugin 을 실행하는 시점에 선언으로 맞춰 고쳐 쓰는 것(아래 "실행 시점 맞춤")이다. debug 빌드에는 설정 전체를 바꾸는 `debug.settings.apply`([debug IPC](debug-ipc.md))가 더 있다. plugin 이 실행 중에 자기 설정 값을 쓰는 API 는 없고, 실행 중에만 쓸 값(예: zoom 단축키로 바꾼 배율)은 plugin 이 직접 들고 있는다.

`toggle`/`select`/`number` 값의 저장 전 판정은 host 가 이 항목 선언만으로 한다. 저장할 때 plugin 프로세스를 띄우거나 plugin 에 묻지 않는다. 제한(`number` 의 `min`·`max`, `select` 의 `options`)을 선언한 항목만 그 제한으로 판정하고, 선언하지 않은 제한을 host 가 만들어 넣지 않는다. 선언하지 않은 항목의 값은 host 가 판정하지 않으며, 쓸 수 없는 값의 대체값과 실행 중 알림은 plugin 몫이다. 예외는 `font_override` 항목으로, 글꼴 크기 6~72 와 줄 높이 0.8~2.0 은 host 에 내장된 범위다. `number` 의 `integer` 선언 항목은 설정 창이 확정할 때 정수로 맞춰 저장한다(위 `integer` 항목). 판정은 설정 창에서 값을 고쳐 저장할 때와 plugin 을 실행하는 시점(아래)에 한다. 설정 파일을 읽어 들일 때와 debug 빌드의 `debug.settings.apply` 는 선언과 대조하지 않는다. 그렇게 들어온 선언 밖의 값은 그 plugin 이 다음에 실행될 때 맞춘다. 설정 창 판정의 정본은 `src/view/settings/ui/tabs/appearance.rs` 의 시험 모듈 `plugin_number_toggle_tests`·`plugin_select_tests` 와, 숫자 칸에 포커스를 둔 채 저장하는 경우를 보는 `src/view/settings/ui/tests/plugin_number_save_tests.rs` 다.

#### 실행 시점 맞춤

host 는 plugin 프로세스를 띄울 때마다(시작 때, enable·설치, 재시작, 파일 교체, 개발용 자동 reload) 그 기동이 띄운 패키지의 선언으로 그 plugin 의 저장값을 맞춘다. plugin 프로세스에 묻지 않고, 그 plugin 의 hello 와 IPC 호출을 처리하기 전에 맞추므로 plugin 이 `settings.get_plugin_setting` 으로 처음 읽는 값이 맞춘 값이다. 바꾼 값은 엔진 메모리에 합치고 설정 파일에도 바로 고쳐 쓴다. 대기 중인 사용자 설정 작업이 같은 키를 바꿨으면 사용자 값을 두고, 그 값이 선언 밖이면 그 plugin 이 다음에 실행될 때 맞춘다. 고쳐 쓰기가 밖에서 바뀐 설정 파일 때문에 거절되면 이번 실행은 맞춘 값으로 돌고 파일은 그대로이며, 다음 시작에서 그 파일 값이 여전히 어긋날 때만 다시 맞춘다.

- 맞추는 것은 선언한 `toggle`·`select`·`number` 항목의 저장값뿐이다. 저장값이 없는 키, 선언하지 않은 키, `font_override` 는 그대로 둔다. 같은 플러그인 안에서는 페이지가 달라도 항목마다 다른 `storage_key`를 써야 한다. 중복 키는 선언 검증에서 거절한다. `number` 는 위 판정 규칙(`integer` 선언 항목은 0 쪽 버림 뒤 범위)으로 범위 안에 넣고, 쓸 수 없는 값(`nan`·`inf`·형 불일치)과 `select` 의 선택지 밖 값, 형이 다른 `toggle` 값은 선언의 `default` 가 된다. 이미 맞는 값은 다시 쓰지 않는다(2^53 밖 정수도 그 정수로 비교한다). 선언의 `default`·`min`·`max`에는 유한한 수만 허용한다. 정본 시험은 `crates/tasty-plugin-manifest/src/tests/settings_conform_tests.rs` 와 `src/boot/headless_plugins/tests/settings_conform_tests.rs` 다.
- 설정 문서를 가져올 때는 plugin 을 실행하기 전에 같은 규칙으로 값을 맞추고, 관계 규칙도 맞춘다. 거짓인 `require` 항목을 선언의 `default` 로 돌리고, 그래도 어긋나면 `when` 항목도 돌린다([설정 문서 가져오기](../design/systems/storage-contract.md#설정-문서-가져오기)). `require` 항목의 `default` 가 그 조건을 만족하게 선언하면 사용자가 켠 `when` 값이 남는다.
- 값을 바꾼 기동마다 Tasty 알림에 경고 한 건(`plugin_notice.settings_changed_title`, 바꾼 값마다 항목 이름·전 값·새 값 한 줄)을 남긴다. 맞춘 뒤의 값으로 위 관계 규칙을 판정해 어긋나면 값은 그대로 두고(plugin 은 그 값으로 실행된다) 경고 한 건(`plugin_notice.settings_mismatch_title`, 어긋난 규칙의 `message_key` 문장을 한 줄씩)을 남긴다. 같은 어긋남은 그 규칙에 든 값이 바뀌거나 Tasty 가 다시 시작될 때까지 한 번 알리고, 규칙이 성립했다가 다시 어긋나면 다시 알린다. 경고 규칙의 정본 시험은 `src/app/plugins/tests/plugin_settings_notice_tests.rs`·`src/app/plugins/tests/plugin_settings_relation_notice_tests.rs` 다. 알림 목록의 자리는 [알림](../features/notifications/index.md#플러그인-알림)에 있다.

#### 자기 설정 변경 이벤트

설정 파일 쓰기에 성공한 저장으로 `plugin_settings.<plugin_id>` 가 바뀌면 host 는 그 plugin 에만 `plugin.settings_changed { changed, removed }` 를 owner unicast 로 보낸다(구독 선언 불필요, [이벤트 목록](../reference/event-catalog.md)). 쓰기에 성공한 변경마다 최대 한 번이고 저장 순서를 따른다. 쓰기에 실패한 저장, 값이 같은 저장, 다른 plugin 의 변경으로는 오지 않는다. 실행 중이 아니거나 송신 큐가 차면 다시 보내지 않고, 종료가 시작된 뒤 확정된 변경도 보내지 않는다. 실행 시점 맞춤의 고쳐 쓰기도 쓰기에 성공한 저장이라 같은 규칙으로 보낸다. 막 띄운 plugin 이 이미 읽은 값과 같은 변경을 받을 수 있다. 그래서 plugin 은 시작할 때 `settings.get_plugin_setting` 으로 현재 값을 읽는다.

### 외부 명령 설치 안내 (`contributes.external_command`)

플러그인 사용에 별도 프로그램이 필요하면 명령 이름과 공식 설치 문서 주소를 한 쌍으로 선언할 수 있다. 설정 페이지가 여러 개여도 플러그인당 표 하나만 쓴다.

```toml
[contributes.external_command]
command = "claude"
install_url = "https://code.claude.com/docs/ko/setup"
```

- `command`는 경로와 인자를 뺀 실행 파일 이름이다. 1~64자로, 첫 글자는 ASCII 영문자나 숫자여야 한다. 이후에는 ASCII 영문자·숫자와 `.`, `_`, `-`, `+`만 쓸 수 있다. Windows에서도 확장자를 생략하기를 권한다.
- `install_url`은 소문자 `https://`로 시작하는 2048자 이하의 문자열이다. ASCII 공백·제어문자와 역슬래시(`\`)는 허용하지 않는다. `https://` 뒤부터 첫 `/`, `?`, `#` 전까지의 부분은 비어 있거나 사용자 정보 구분자 `@`를 포함할 수 없다. `url::Url::parse`로 읽은 결과도 호스트가 있는 HTTPS URL이어야 한다.

두 필드는 모두 문자열이며 원문 그대로 보관한다. `entry.command`는 플러그인을 시작하는 명령이고 `homepage`는 HTTP도 허용하는 플러그인 자체의 홈페이지다. 안내 문구는 호스트가 번역한다. 설치 주소는 매니페스트 값만 사용하며 번역값이나 사용자 설정으로 바꾸지 않는다.

호스트는 선언을 읽을 때 PATH를 검색하거나 명령을 실행하거나 주소에 접속하지 않는다. 프로그램이 설치되지 않아도 선언은 유효하다. 한 필드만 쓰거나 값이 잘못되면 `Manifest::load`가 매니페스트 전체를 거절한다. 오류에는 `contributes.external_command: command …` 또는 `invalid contributes.external_command install_url: …`처럼 고칠 필드가 나온다.

표를 생략하면 기존 동작을 유지한다. 이 키를 모르는 이전 Tasty는 표를 무시하므로 이 선언을 위해 `api_version`이나 `min_tasty_version`을 올릴 필요가 없다.

정본 시험은 `crates/tasty-plugin-manifest/src/tests/external_command_tests.rs`에 있다. `loads_command_and_install_url_verbatim`과 `omitted_declaration_preserves_plugin_fields`는 원문과 기존 필드를, `rejects_incomplete_declarations`, `rejects_invalid_command_names`, `rejects_invalid_install_urls`, `enforces_character_limits`는 필수 필드와 형식·길이 제한을 확인한다.

### 이벤트 구독 / 윈도우 / 확장

- **event_subscribe** — `event_subscribe = ["surface.closed"]` + `on_start` 에서 `bus.subscribe(...)`. `on_event` 로 envelope 수신(`reason`: user/ipc/crash). 예: [claude](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md)(`surface.focused`) · [image](../surfaces/image/index.md).
  - **선언하지 않은 구독·발행은 거절된다.** `event_subscribe` 가 덮지 않는 `bus.subscribe`, `event_publish` 가 덮지 않는 `bus.publish` 는 호스트가 거절한다. plugin 은 에러를 받지 않으므로 이벤트가 오지 않거나 발행이 퍼지지 않으면 호스트 로그를 본다. 거절 줄에는 plugin id, 패턴·키, 매니페스트에 선언된 목록, 추가할 패턴이 적힌다. 호스트 전용 namespace(`surface.*` 등)에 발행한 경우는 선언으로 고칠 수 없다고 적힌다([구독·발행 선언 패턴](../reference/event-catalog.md#구독발행-선언-패턴)).
  - **공통 새로고침 받기**: 사용자의 새로고침 키를 자기 surface 의 갱신에 쓰려면 `event_subscribe` 에 `surface.refresh_requested` 를 넣고 `on_start` 에서 구독한다. 신호는 구독자 모두에게 가므로 `on_event` 에서 payload 의 `surface_id` 가 자기가 연 surface 인지(필요하면 `kind` 도) 확인한 뒤에만 갱신한다. 신호는 사용자 요청이므로 사용자 출처로 처리한다. 예는 markdown plugin 의 `on_refresh_requested` 이고, 계약은 [공통 새로고침](../features/keybindings/index.md#공통-새로고침--refresh)에 있다. 단축키를 따로 `[[contributes.commands]]` 로 등록할 필요는 없다. 같은 키를 plugin 명령으로 등록하면 plugin 명령이 먼저 가져가 신호가 나지 않는다.
  - **zoom 요청 받기**: `zoomable = true` 로 선언한 kind 의 surface 에서 사용자가 확대·축소·되돌리기를 실행하면 host 는 설정 값을 바꾸지 않고 `surface.zoom_requested` 를 보낸다. 받으려면 `event_subscribe` 에 그 키를 넣고 `on_start` 에서 구독한다. 새로고침과 같이 구독자 모두에게 가므로 `surface_id` 로 거른다. 배율·단계·유지 기간은 plugin 이 정한다: surface 마다 임시값을 들고, 값이 아직 없으면 payload 의 `zoom` 에서 시작해 도착한 순서대로 각 `change` 를 누적한다. 이벤트는 유실될 수 있다. WebView kind 는 그 값을 `webview.set_zoom` 으로 host 에 넘기고(`null` 이면 설정 값으로 돌아간다), 직접 그리는 kind 는 자기 화면에 적용한다. payload·전달 규칙은 [이벤트 목록](../reference/event-catalog.md), 메서드는 [API](../reference/api.md).
  - **모르는 키는 무시한다.** `surface.*` 같은 와일드카드 구독은 뒤에 호스트가 더한 키(예: `surface.unfocused`)도 받는다. SDK 는 키와 무관하게 envelope 를 `on_event` 에 넘기고 응답하므로(`crates/tasty-plugin-sdk/src/tests/runtime_tests.rs` `an_event_key_the_plugin_does_not_know_is_handed_over_and_answered`), `on_event` 는 아는 키만 처리하고 나머지는 버린다. 포커스를 따로 보이는 plugin surface 는 `surface.focused`·`surface.unfocused` 를 함께 구독한다([이벤트 목록](../reference/event-catalog.md)).
  - **`event.dispatch` 에 응답하라.** 호스트는 그 응답을 기다리지 않지만, 응답이 오기 전까지 그 dispatch 의 hop 을 기억해 그 사이 이 plugin 이 publish 하는 사건의 hop 하한으로 쓴다. 응답하지 않으면 그 기억이 재시작 전까지 남아, hop 이 높은 사건을 한 번 받은 뒤의 publish 가 무엇이든 `MAX_HOP` 으로 거절될 수 있다. SDK 는 `on_event` 를 마친 뒤 자동으로 응답한다 — SDK 없이 프로토콜을 직접 구현할 때의 계약이다. 근거는 [Event Bus 1.0 카탈로그](../reference/event-catalog.md).
- **window** — 실행 중 [플러그인 창](#플러그인-창)을 선언하고 연다.
- **extension** — 다른 플러그인의 IPC/event 흐름을 가로채기. `[extends]` + `handle_extension_hook`. mode: `transform`/`filter`/`observe`. target 당 활성 1개(나머지 `Conflict`). fail-open(timeout/에러 시 원래 값 사용).

### 열린 파일의 외부 변경 감지 (SDK `file_watch`)

파일을 여는 surface 를 가진 plugin 은 그 파일이 **밖에서 바뀌었을 때** 스스로 갱신해야
한다. host 는 무조건 tick 을 주지 않는다 — webview kind 는 `paint`/`set_context` 를 아예
안 받고, egui-mesh kind 도 입력·geom·theme·focus·invalidated 중 하나가 있어야 forward
된다. 즉 **idle 상태에서는 감시 스레드가 유일한 자동 갱신 경로다.**

공용 감시 루프는 SDK의 `file_watch` 모듈에 있다. plugin 이 정하는 것은 둘뿐이다.

1. **변경 검사**(`EntryProbe`) — 파일의 어떤 값을 비교할 것인가.
2. **reload 메서드 이름** — 변경을 알릴 자기 네임스페이스 메서드.

```rust
use tasty_plugin_sdk::file_watch::{self, ContentDigest, WatchCmd};

// on_start 에서
let (tx, rx) = std::sync::mpsc::channel();
self.watch_tx = Some(tx);
std::thread::Builder::new()
    .name("myplugin-watch".to_string())
    .spawn(move || file_watch::run::<ContentDigest>(host, rx, "myplugin.reload"))?;

// create_surface / destroy_surface 에서
tx.send(WatchCmd::Register { surface_id, path })?;
tx.send(WatchCmd::Unregister { surface_id })?;
```

폴링 주기(`RELOAD_CHECK_INTERVAL_SECS`)는 **공용이다** — "밖에서 고친 것이 얼마 만에
보이나" 는 사용자에게 하나인 물음이라 plugin 마다 다른 답을 두지 않는다.

**감시 스레드는 파일을 읽어 상태를 고치지 않는다.** 변경을 감지하면 `self_invoke` 로
자기 reload 메서드를 부르고, 실제 read 와 재생성은 그 메서드 하나로 수렴한다 — 그래야
빠른 연속 편집에서 "stale read 가 최신 것을 덮어쓰는" 레이스가 생기지 않는다(쓰기 경로가
하나뿐). `host.call` 로는 안 된다 — 호스트는 caller 가 네임스페이스 owner 자신이면
forward 하지 않아 항상 `-32601` 이 떨어진다.

#### 판정자 고르기 — 기준은 "읽기 비용에 상한이 있는가"

- **`ContentDigest`(SDK 제공)** — 매 폴 전량을 읽어 내용 지문을 견준다. mtime 해상도 때문에 같은 시각의 변경을 놓치는 문제를 피한다. 64비트 해시이므로
  충돌 가능성까지 없애지는 않는다. **입력 크기에 상한이 있을 때만** 이 교환이 성립한다(markdown 문서가 그렇다).
- **시계(mtime)만** — 싸지만 두 쓰기가 같은 mtime 눈금에 떨어지면 뒤엣것을 **영구히**
  놓친다. 그 창은 파일시스템이 정한다(그 타입 문서에 실측값이 있다).
- **2 단 판정(`stat` 게이트 → 지문)** — 파일 크기에 상한이 없을 때. 싼 `stat` 으로 먼저 거르고
  움직였을 때만 읽는다. `EntryProbe` 가 값 반환이 아니라 trait 인 이유가 이것이다 —
  "안 읽고 통과" 를 반환값으로는 말할 수 없다.

## 4. Plugin UI 렌더 (egui-mesh 채널)

`rendering = "egui-mesh"` surface 와 popup/banner 는 egui-mesh 채널 하나로 통한다 —
plugin 이 자기 프로세스에서 egui 를 구동해 tessellate 한 `(ClippedPrimitive,
TexturesDelta, ppp)` 를 SharedBuffer 로 host 에 보내고 host 가 합성한다. 위젯 어휘
제한이 없고(egui 전부 사용 가능) 색·간격은 host 가 forward 한 `Theme` 토큰에서
가져온다. 상세·SDK 헬퍼(`EguiMeshSurface`/`EguiMeshPopup`/`EguiMeshBanner`)는
[egui-mesh-channel](egui-mesh-channel.md). 배너 콘텐츠는 SDK가 프레임 전체에 배너 문맥을 열어 주므로
공용 Secondary 버튼이 따로 감싸지 않아도 배너 박스로 그려진다. 같은 plugin의 surface·popup에는
적용되지 않는다. 배너는 시작할 때 [실행 중 선언](egui-mesh-channel.md#개방-정책--scope-소유권-d1)으로 등록하고 작업 공간·패널·탭·화면 ID를 지정해 연다. 화면·팝업·배너에서 키를 누르거나 클릭한 결과로, 또는 사용자가 명령을 실행한 콜백 안에서 `HostHandle::show_banner`를 호출한다. SDK는 현재 요청 ID를 함께 보낸다. 시작 시점이나 타이머, 별도 스레드, 일반 이벤트 구독에서 호출하면 호스트가 `banner.open`을 거절한다. 배너 본문 글은 `tasty_ui_widgets::plugin_banner_body`로 그린다. 세 줄과 콘텐츠 높이에 맞는 줄 수 중
작은 값 뒤에서 말줄임하고, 잘렸을 때만 호스트가 배너 카드 아래 툴팁에 전체 문구를 보이는 디자인 규칙([배너 본문 줄 수](../design/systems/banner.md#본문-줄-수))을 따른다. 툴팁은 plugin이 그리지 않는다. (`rendering = "webview"` surface(html/markdown)
의 본문은 이 채널을 타지 않는다 — host native WebView 가 직접 렌더한다. 단 markdown
의 대용량/파일열기 확인 팝업 2 개는 여전히 egui-mesh 채널을 쓴다.)

**chrome 아이콘**(툴바·주소창 등)은 raw 유니코드 글리프로 그리지 말고 `tasty-icons`
canonical 아이콘을 쓴다. plugin `build.rs` 가 `[build-dependencies] tasty-icons`(egui off)
+ usvg 로 `Icon.svg` 를 평탄화해 점배열을 `OUT_DIR` 에 베이크하고, 런타임엔
`tasty_plugin_sdk::baked_icon::draw(painter, icon, center, size, color)` 로 텍스처 없이
DPI 독립·theme tint 벡터 stroke 로 그린다. 새 아이콘 = `tasty-icons` 에 const 추가 +
plugin `build.rs` 의 `ICONS` 목록에 한 줄. 근거·대안은 [테마 시스템 (운영 상세)](../design/systems/theme.md).

### 편집 결과 회신

호스트는 복사·잘라내기·붙여넣기 바인딩 키를 편집이 실제로 일어났을 때만 소비하고, 일어나지 않았으면 원래 키를 다음
처리자에 넘긴다([편집 키 판정](../design/policies/key-mapping.md#편집-키-판정)). plugin 입력칸의 편집은 다른 프로세스에서
일어나므로 plugin 이 결과를 회신한다. wire 타입은 `crates/tasty-plugin-protocol/src/edit.rs`에 있다.

- 기능 협상: plugin 이 `Hello.capabilities`에 `edit_outcome`을 넣었을 때만 호스트가 편집 요청을 보낸다. 넣지 않은
  plugin 에는 요청을 보내지 않고, 그 대상의 편집 키는 넘긴다(`Pass`).
- 요청: 입력 이벤트 `EditRequest { edit_id, edit }`. `edit`은 `copy`·`cut`·`paste_text { text }`·`paste`(내용 없는
  형식 붙여넣기)다. `paste`는 `egui_paste` kind 의 surface 에서 클립보드에 글자가 없는 붙여넣기에만 보낸다. id 는 이벤트마다 붙는다. 입력을 이어 붙이는 경로가 이벤트 목록만 합치기 때문이다.
- 회신: 요청마다 `EditOutcome { target, edit_id, result, copied }`를 정확히 한 번 보낸다. `result`는 `acted`(편집이
  일어남, 호스트가 키를 소비), `not_acted`(일어나지 않음, 호스트가 원래 키를 넘김), `unknown`(알 수 없음, 실행됐을 수
  있으므로 호스트가 키를 소비하고 재생하지 않음)이다. 모르는 동작의 요청은 실행하지 않고 `not_acted`로 회신한다.
- Cut 요청의 `acted` 회신에 복사한 글자가 있으면 호스트가 클립보드에 쓴 뒤 `toast.cut`을 표시한다.
- Copy·Cut 이 복사한 글자는 같은 회신의 `copied`에 싣고 `CopyText`로 따로 보내지 않는다. 둘을 따로 보내면 하나만
  잃었을 때 "선택은 지워졌는데 클립보드는 그대로"가 생긴다. 요청과 무관한 복사(버튼의 복사 등)는 지금처럼 `CopyText`다.

SDK(`tasty_plugin_sdk::egui_surface::edit`)가 회신을 만든다.

- 약속: `Plugin::reports_edit_outcomes`가 true 를 돌려주면 hello 가 `edit_outcome`을 알린다. 기본값은 false 다. 편집
  입력칸을 모두 아래 어댑터로 그리고, 패스 밖에서 처리하는 붙여넣기는 결과를 알리는 plugin 만 true 로 한다. `egui_paste` kind 를
  선언하고 true 로 하면 `paste` 요청의 결과를 알린다(패스 안이면 `report_edit`, 패스 밖이면 `report_edit_outcome`). 붙일
  형식이 없으면 `not_acted`로 알려 원래 키를 넘긴다. 알리지 않으면 `unknown`이라 호스트가 키를 소비한다.
- 패스 나누기: 요청이 든 입력은 요청 앞, 요청 하나, 요청 뒤로 나눠 각각 egui 패스로 돌린다. 앞뒤의 글자 입력·클릭이 바꾼
  내용을 편집 결과로 세지 않기 위해서다. 그림·IME 위치·다음 렌더 요청은 마지막 패스의 것이고 텍스처 변경은 모든 패스의
  것을 순서대로 합친다. 요청이 없는 입력은 예전처럼 패스 하나다.
- 입력칸 어댑터 `EditField`: `egui::TextEdit` 대신 `EditField::singleline(&mut text).id_salt(..).read_only(..)
  .password(..).show(ui, |t| t.hint_text(..))`로 그린다. 포커스를 가진 어댑터가 요청을 받으면 적용 전후를 비교한다.
  - 잘라내기: 편집 가능한 칸의 버퍼가 바뀌었으면(선택 삭제) `acted`. 읽기 전용 칸은 지우지 못하므로 요청을 위젯에 주기
    전에 걷어내고 `not_acted`, 복사 글자 없음이다. egui 는 읽기 전용 칸에서도 잘라내기로 선택을 접기 때문이다. 걷어내면
    선택이 남아, 호스트가 넘긴 원래 키가 다음 처리자에서 복사로 동작할 수 있다. 비밀번호 칸은 egui 가 복사하지 않고 지우기만
    하므로 `acted`, 복사 글자 없음이다.
  - 붙여넣기: 버퍼가 바뀌었거나, 글자 붙여넣기(`paste_text`) 뒤 커서·선택 범위가 요청 전과 달라졌으면 `acted`다. 같은
    글자로 덮어써 버퍼가 같아도 선택이 붙여넣은 글자 뒤의 커서로 접힌다. 내용 없는 붙여넣기(`paste`, 빈 `paste_text`)는
    egui 가 무시해 버퍼도 커서도 그대로이므로 `not_acted`다. 선택 방향(커서가 선택의 어느 끝에 있는지)은 판정에 쓰지 않는다.
    읽기 전용 칸은 `not_acted`다.
- 다른 입력칸 위젯: `egui::TextEdit`을 감싸 그 id 로 상태를 저장하는 위젯(`tasty_ui_widgets::Input` 등)은
  `EditProbe::begin(ctx, id, &text, read_only)`를 그리기 전에, `probe.finish(ctx, &text)`를 그린 뒤에 같은 id 로 불러
  어댑터와 같은 판정을 붙인다. 읽기 전용 칸의 잘라내기를 걷어내는 일은 `begin`이 하므로 `begin`은 위젯보다 먼저 부른다.
- 복사는 어댑터와 관계없이 요청 패스에 복사 출력이 났으면 `acted`, 아니면 `not_acted`다. 비밀번호 칸은 egui 가 복사하지
  않으므로 `not_acted`다.
- 보고 API: 패스 안에서 편집을 직접 처리하는 코드는 `edit_request(ctx)`로 요청을 읽고 `report_edit(ctx, acted)`로
  알린다. 패스 밖에서 처리하는 코드(클립보드 이미지를 직접 읽는 붙여넣기 등)는 `edit_requests(&raw_input)`로 요청을
  읽고 `EguiMeshSurface::report_edit_outcome`·`EguiMeshPopup::report_edit_outcome`으로 알린다. 알린 값이 어댑터의
  판정보다 앞선다.
- 그 밖(어댑터를 쓰지 않은 입력칸의 잘라내기·붙여넣기)은 SDK 가 일어났는지 알 수 없으므로 `unknown`이다.
  `not_acted`가 아닌 결과의 복사 글자만 회신에 싣는다. 일어나지 않은 편집의 복사(plugin 이 `not_acted`로 알린 편집이
  낸 egui 복사 등)는 버린다. 호스트가 원래 키를 넘기면 그 다음 처리자가 복사한다.
- 회신은 `paint`·`repaint_last`가 프레임 송신 생략 판정 전에 보낸다. `run_frame`만 쓰면 `take_edit_outcomes`로 꺼낸다.

잘라내기의 `acted`는 "그 입력칸에서 선택이 지워짐"이다. 그래서 회신에 "지운 글자 있음" 같은 별도 필드가 없다. 읽기 전용
칸의 잘라내기는 `acted`가 아니므로 호스트는 그 결과를 잘라내기로 보이지 않는다.

## 5. 호스트 IPC 호출

`HostHandle::call("surface.list", json!({}))` — plugin 에 연 메서드(`plugin_callable`)는 권한 선언 없이 부른다. `?` 한 번으로 `PluginError → IpcMethodError` 변환. 주요 에러 variant: `HostCall{message}`(Local 전용 메서드 거절 등) · `HostCallTimeout` · `HandshakeRejected/Timeout` · `HostClosed`. 호출자별 판정은 [plugin-permissions](plugin-permissions.md#호출자별-판정).

### CLI 사용자에게 묻기

터미널에서 실행한 `tasty <plugin> <command>`의 처리 도중 그 사용자에게 물을 수 있다. 예/아니오, 선택지, 자유 입력 세 종류다. 플러그인은 한 번만 불리고, 답을 받은 뒤 같은 처리기 안에서 이어서 일한다.

```rust
use tasty_plugin_sdk::cli_prompt::{Answer, CliPrompt};

let Some(prompt) = CliPrompt::from_request(&ctx.host, &ctx.params) else {
    return default_action(); // 물어볼 사용자가 없다
};
match prompt.confirm("Write the setting?", Some(false))? {
    Answer::Value(true) => write_setting(),
    Answer::Value(false) | Answer::Cancelled | Answer::TimedOut => keep_setting(),
}
```

- **채널**: CLI는 표준 입력과 표준 오류가 모두 터미널일 때만 요청 params에 `_tasty_cli_prompt`(32자리 소문자 16진수)를 싣는다. 스크립트·파이프·에이전트·다른 플러그인의 호출과 원격 attach로 넘어온 호출에는 없다. 없으면 묻지 않고 기본 동작을 한다. 다른 플러그인에 일을 넘길 때 이 값을 함께 넘기면 그 플러그인도 같은 사용자에게 물을 수 있다.
- **종류**: `confirm`은 불리언, `choose`는 준 선택지(2~20개, 각 200자 이하, 중복 없음) 중 하나, `text`는 입력한 한 줄(4000자 이하)을 돌려준다. `default`는 빈 줄로 답했을 때의 값이다. 자유 입력은 화면에 보이며 가려진 입력은 없다. 비밀값을 받는 데 쓰지 않는다.
- **기한**: 기본 30초이고 `with_timeout`으로 바꾼다. 호스트가 1초~120초로 맞춘다. 기한이 지나면 `Answer::TimedOut`, 사용자가 입력을 닫으면 `Answer::Cancelled`이며 둘 다 오류가 아니다. 호스트는 기한을 메인 루프가 도는 회차에 확인하므로 응답이 그만큼 늦을 수 있고, SDK는 기한보다 15초 더 기다린다.
- **처리기를 막는 시간**: 처리기 안에서 바로 부르면 그동안 그 플러그인의 worker가 다음 요청을 받지 못한다. ping 무응답 기준(60초)을 넘길 수 있으면 `IpcMethodCtx::defer`로 답을 미루고 다른 스레드에서 묻는다. namespace 호출 하나의 상한은 150초다(아래 "생명주기").
- **표시**: CLI는 `[<plugin id>] <문구>`로 보인다. 플러그인 ID는 호스트가 호출자에서 얻으므로 문구로 바꿀 수 없다. 문구는 2000자 이하이며 플러그인이 번역한다.
- **상한**: 채널 하나에 열린 질문은 하나, 호스트 전체에 64개다. 넘으면 `-32026`이다.
- **구 호스트·구 CLI**: 이 기능이 없는 CLI는 채널을 싣지 않고, 없는 호스트는 `cli_prompt.ask`를 거절한다(`PluginError::HostCall`). 둘 다 묻지 않은 것으로 처리한다. SDK를 올리지 않은 플러그인은 `HostHandle::call("cli_prompt.ask", …)`로 같은 일을 한다. 인자와 응답은 [API 레퍼런스](../reference/api.md)에 있다.

구현은 호스트 `src/adapters/ipc/handler/cli_prompt.rs`, CLI `crates/tasty-cli/src/cli_prompt.rs`, SDK `crates/tasty-plugin-sdk/src/cli_prompt.rs`다.

## 6. 데이터 저장 위치

| 데이터 | 위치 | 비고 |
|--------|------|------|
| 정적 자산(아이콘/lang/README) | `TASTY_PLUGIN_DIR` | **읽기 전용** — 업그레이드 시 통째 교체 |
| 사용자 번역 | host의 `lang/` 아래 plugin 오버라이드([i18n](i18n.md#사용자-plugin-번역)) | 설치본 lang는 수정하지 않음, SDK는 `TASTY_PARENT_HOME` 사용 |
| 사용자 편집 설정 | `TASTY_PLUGIN_CONFIG_PATH` | 업그레이드 보존 |
| DB·캐시·로그 | `TASTY_PLUGIN_DATA_DIR` | **쓰기 OK**, 업그레이드 보존 |
| 작업 메타/진행 상태(≤1 MiB) | `memory.*` / `memory.secret.*` | host SQLite. cap 초과는 `ValueTooLarge` |
| **진짜 민감 데이터**(토큰/키/자격증명) | **OS keyring** | secret 영역 금지 — [아래 "민감 데이터"](#민감-데이터--regular--secret--keyring-선택) |

`memory.secret` 의 유일한 보장은 **플러그인 간 IPC 격리**다 — 디스크엔 평문. regular vs secret vs keyring 선택은 [아래 "민감 데이터"](#민감-데이터--regular--secret--keyring-선택).

**`TASTY_PLUGIN_DATA_DIR` 수명 계약** — 실경로는 `~/.tasty/plugin-data/<plugin-id>` 로 **설치 디렉터리(`TASTY_PLUGIN_DIR`)와 분리**돼 있고(`crates/tasty-host-plugin/src/process.rs`), 번들 plugin 재동기화(`upgrade-builtins`)는 설치 디렉터리 내용만 mirror 하므로(`crates/tasty-host-plugin/src/builtin.rs`) data dir 을 건드리지 않는다. 즉 §9.1 의 `disable` → `upgrade-builtins` → `enable` 절차나 plugin 업그레이드·재설치를 건너 **data dir 내용은 보존된다** — plugin 을 지우기 전까지 살아 있어야 하는 상태(claude plugin 의 checklist 라운드, 프로필 부착 기록 등)를 여기 두어도 안전하다. 반대로 설치 디렉터리에 쓴 것은 다음 업그레이드에 사라진다.

### 민감 데이터 — regular · secret · keyring 선택

플러그인 안에서 비밀번호 / OAuth refresh token / API 결제 key 같은 민감 데이터를 어떻게 저장해야 하는지. 저장 위치 전반은 위 [§6 표](#6-데이터-저장-위치).

#### 핵심: secret 영역은 "안전 보관소"가 아니다

`memory.secret.*` 는 이름이 오해를 준다. 실제 보호 수준:

| 상황 | 결과 |
|------|------|
| 플러그인 A 가 IPC 로 B 의 secret 요청 | **차단**(owner 분리, 존재조차 모름) |
| 사용자/host(CLI·GUI)의 secret 조회 | 허용(의도된 동작) |
| 플러그인이 `~/.tasty/memory.db` 직접 열기 | **평문 그대로 보임** |
| `~/.tasty/` 백업/cloud sync | **평문 그대로 들어감** |
| 디바이스 분실 + 디스크 암호화 없음 | **평문 노출** |

즉 secret 의 보장은 **"플러그인 간 IPC 격리" 한 가지**뿐.

#### 권고

##### ✅ secret 에 둬도 되는 것
다른 플러그인이 못 보게만 하면 충분한 것 — UI 옵션, API 응답 캐시, 작업 중 임시 컨텍스트. *디스크에 평문으로 있어도 사용자에게 큰 손해 없는* 데이터.

##### ❌ secret 에 두면 안 되는 것
**디스크에 평문으로 저장해도 되는가**로 판단 — master password, OAuth refresh/access token, 결제 정보·API 결제 key, 개인정보(의료/금융/식별), 타 서비스 자격증명.

이 종류는 플러그인이 **직접 OS keyring** 을 호출한다. Rust `keyring` 크레이트:

```rust
let entry = keyring::Entry::new("com.example.myplugin", "refresh_token")?;
entry.set_password(&token)?;
let token = entry.get_password()?;
```

- service 이름은 plugin id prefix, user 이름은 데이터 의미(`refresh_token`).
- 키체인 없는 환경(Linux headless 등)에서 실패 시 사용자에게 명시 알림 + 기능 disable. **평문 파일 폴백 금지.**

##### 큰 민감 데이터 — 외부 파일 + memory 링크
값이 큰 것(예: SSH 개인키): ① 파일은 적절한 외부 위치, ② memory 엔 *경로만*, ③ 파일 권한 OS-level 강하게(0600). memory 시스템 원칙("한계 넘는 데이터는 외부 파일 + 링크")과 동일.

#### sandbox 가 들어오면

OS 샌드박스는 아직 도입되지 않았다. 도입할 때는 파일·keyring 접근 제한과
[호스트 호출 계약](plugin-permissions.md#호출자별-판정)을 함께 검토해야 한다. 그 전까지 민감한 값은 위 keyring·파일 권한 규칙을 따른다.

## 7. 호스트 런타임 계약 (env · 생명주기 · 핸드셰이크)

플러그인 *작성* 과 별개로, 호스트가 플러그인 프로세스를 어떻게 띄우고 살려두는지 — SDK 가 의존하는 런타임 계약(`crates/tasty-host-plugin/`).

CLI 기여의 명령·하위 명령 `description_i18n_key`와 인자의 선택적 `help_i18n_key`는
plugin 카탈로그에서 해석한다. 키가 없으면 기존 `description`/`help`를 표시한다.
CLI도 설치 영어 → 선택 언어 → host 홈의 사용자 plugin 파일 순서로 읽으며, 매니페스트의
`lang_dir`을 따른다. [국제화](i18n.md#cli-도움말-clap-about--help) 참조.

### spawn 시 주입 환경변수

호스트가 자식 프로세스에 넘기는 env (`process.rs`). SDK 가 이걸로 자기 위치·로그·호스트 접속을 안다.

| 환경변수 | 값 |
|----------|-----|
| `TASTY_PARENT_HOME` | host 데이터 루트. 상대 홈은 host CWD 기준 절대경로로 확정한다. 같은 루트에서 파생하는 DATA_DIR·CONFIG_PATH도 절대경로이며, 확정 실패는 spawn 오류다 |
| `TASTY_PLUGIN_ID` | plugin id |
| `TASTY_PLUGIN_DIR` | host CWD 기준 절대 설치 디렉터리(읽기 전용). 자식의 초기 CWD도 같은 경로 |
| `TASTY_PLUGIN_DATA_DIR` / `TASTY_PLUGIN_CONFIG_PATH` / `TASTY_PLUGIN_LOG_PATH` | 데이터·설정·로그 경로 |
| `TASTY_HOST_IPC_PORT` | 호스트 listener 포트 |
| `TASTY_PLUGIN_TOKEN` | 핸드셰이크 토큰(1 회용) |
| `TASTY_HOST_API_VERSION` | 호스트의 플러그인 API 버전(현재 1.2) |
| `TASTY_PLUGIN_HANDLE_ENDPOINT` | handle 채널 엔드포인트(있을 때) |
| `TASTY_LOCALE` | 활성 로케일(`general.language`) — host 본 바이너리가 부팅 시 자기 프로세스 env 에 set 하고(`src/boot/locale.rs`) spawn 시 그대로 propagate 한다(host-plugin 은 `tasty-i18n` 비의존). SDK `Translator` 가 소비. spawn 시점 고정 — 언어 변경은 재시작 후 반영([국제화 (i18n)](i18n.md)) |
| `TASTY_LOCALE_FONT` | 언어팩이 제공하는 폰트 파일의 절대경로 — **언어팩 폰트가 resolve 됐을 때만** 주입(내장 폰트 · 미제공이면 미설정, 셸에서 상속된 값도 자식에서 제거). 출처와 고정 시점은 `TASTY_LOCALE` 과 같다 |
| `TASTY_LOCALE_FONT_FACE` | `TASTY_LOCALE_FONT` 파일 안에서 읽을 글꼴 번호. `TASTY_LOCALE_FONT` 와 함께만 주입한다 |
| `TASTY_HOST_PID` | 호스트 프로세스 PID (**macOS 만** — SDK watchdog 가 부모 사망 감지에 사용) |

설치 디렉터리는 실행 명령을 만들 때 host CWD 기준으로 확정한다. 설치본 entry 탐색,
자식 CWD, `TASTY_PLUGIN_DIR`가 같은 루트를 사용하므로 상대 `TASTY_HOME`에서도
실행파일과 설치본 `lang/`가 자식 CWD에서 다시 상대 해석되지 않는다. canonicalize를
쓰지 않아 존재 여부나 symlink 해소를 새 전제조건으로 삼지 않는다. 기존 entry 문법은
유지한다: 절대 command는 그대로, 설치 디렉터리에서 찾은 bare/상대 command는 그
설치본을 실행하며, 찾지 못하면 원 command의 OS 탐색/실패 의미를 유지한다.
SDK가 자기 CWD에서 절대화하여 이 경계를 대신하지 않는다.

### 생명주기 (healthcheck / 자동 재시작·비활성화)

GUI에서 플러그인을 끄거나 제거하거나 연결이 끊기면 해당 프로세스의 팝업과 배너를 닫는다. 모든 창과 창이 없는 엔진에서 해당 화면을 사유가 표시된 빈 자리로 바꾼다. 화면 ID, 종류, 마지막 스냅샷과 작업 폴더를 보관한다. 같은 플러그인이 같은 종류를 다시 등록하면 원래 자리에서 복원한다. 사용자가 다른 종류로 바꾼 자리는 복원하지 않는다.


번들 설치·패키지 등록·부팅 정리는 GUI와 headless의 명시적 부팅 경로에서 수행한다.
플러그인을 쓰지 않아도 필요한 작업을 첫 namespace 호출에만 의존시키지 않는다.
프로세스 시작은 다음 정책을 따른다.

| 상황 | 시작·대기 정책 |
|------|----------------|
| GUI 전체 기동 | 부팅 워커가 활성 plugin들을 시작하고 연결 결과를 받은 뒤 hello를 기다린다 |
| 허용된 namespace 호출 | 소유자와 실제 매칭되는 활성 IPC extension만 시작한다 |
| headless kind 생성 | `tab.create`·`pane.split`·`workspace.create`의 type 소유자가 활성일 때 그 하나만 시작한다 |
| headless attach 전체 기동 | 기존 전체 기동을 유지하며 메인 스레드에서 연결 결과까지 기다린다 |

headless도 hello의 webview·remote·egui-mesh kind를 등록한다. 새로 시작한 kind 소유자는 연결 한도까지,
연결 성공 후에는 `KIND_REGISTRATION_WAIT`(5 초)까지 hello 등록을 기다린다.
이미 실행 중인데 kind가 없으면 추가 대기를 하지 않는다. 이 경로는 설치를 수행하지 않는다.
Local 이외 호출자도 기존 생성 권한을 만족하면 같은 시작 정책을 적용받는다.

#### 기동과 연결

토큰을 listener에 등록한 뒤 자식을 spawn한다. 연결을 먼저 시도한 자식이 unknown token으로 거절되는 경합을 피한다.
그 전에 로그 폴더와 로그 파일(`plugins-logs/<id>.log`)을 만든다. 어느 하나라도 만들지 못하면 토큰을 등록하거나
자식을 띄우지 않고 실패한다(`PluginProcess::spawn`). 경로와 OS 원인이 든 문구가 `last_failure`(`spawn_failed`)와
`plugin.error`에 실리고, 아래의 실패 알림 본문에도 들어간다.
연결 대기는 `plugin-connect-<id>`가 최대 `HANDSHAKE_TIMEOUT`(10 초) 동안 수행한다.
연결 전에도 running:true이며 송신 큐에 쌓은 요청은 연결 후 순서대로 보낸다.
요청 기한은 연결 완료부터 계산한다. 전체 기동의 여러 연결 대기는 겹쳐 진행된다.

`settle_connections`가 결과를 한 번 처리한다. 성공하면 실패 기록을 지우고 실패하면 자식을 kill·회수하며
`plugin.error`의 spawn_failed를 알린다. namespace 대기는 오류로 끝낸다.
연결되지 않은 extension에 보낸 hook은 실행되지 않은 것으로 건너뛰고 원래 흐름을 이어가며 hook 실패 횟수는 올리지 않는다.
pre-hook 우회 뒤에도 caller plugin ID를 target에 전달한다. 연결 스레드 생성 실패는 동기 대기로 돌아간다.
enable·swap 응답은 자식을 만들었다는 뜻이며 연결 완료를 보장하지 않는다. 대신 기동마다 세대(`start.generation`)를 붙여 결과를 그 세대에 귀속한다(`manager/start_status.rs`).

- `plugin.enable` 응답은 `start: {generation, state, failure}`를 싣는다. `state`는 `starting`·`connected`·`failed`·`cancelled`이고, 호출자는 같은 세대가 `starting`을 벗어날 때까지 `plugin.show`의 `start`를 읽는다. CLI `tasty plugin enable`은 이 대기를 15 초까지 하고, 연결하지 못하면 원인과 함께 0 이 아닌 상태로 끝난다. 3 초가 지나도 `starting`이면 기동 세대와 `tasty plugin show <id>` 확인 방법을 담은 진행 줄을 표준 오류에 한 번 쓴다. 표준 출력에는 최종 응답 JSON 하나만 쓴다. 후속 `plugin.show` 조회는 응답 한 줄을 읽는 전체를 남은 대기 시간의 절대 시각까지로 제한하고(`IpcConnection::send_reading_within`, 읽기마다 남은 시간을 다시 건다. 요청 쓰기는 이 상한 밖이다), 진행 안내 시점이나 상한에 걸린 연결은 버린다. 새 연결의 수립도 남은 시간으로 제한하므로 호스트가 답하지 않거나 응답을 조금씩 보내도 안내와 15 초 상한이 지켜진다. 대기하는 `enable`은 루프 명령이라 `--response-timeout-ms`를 거절한다(종료 코드 2). `--no-wait`는 `plugin.enable`을 한 번만 보내 접수 응답(`start`가 `starting`일 수 있다)을 출력하며 이때는 응답 시한을 그 요청에 싣는다. IPC 를 직접 쓰는 에이전트는 응답을 바로 받고 `plugin.show`로 진행을 본다. 이미 연결을 기다리는 프로세스가 있으면 새로 띄우지 않고 그 세대를 돌려준다. 회수를 기다리느라 아직 띄우지 않은 기동은 나중에 같은 세대로 띄운다.
- 연결 결과는 그 프로세스를 띄운 세대에만 기록한다. 앞 기동의 늦은 실패는 뒤 기동의 결과를 바꾸지 않는다.
- 결과가 나기 전에 disable·remove(disable 을 거친다)·swap 이 겹치면 그 세대는 `cancelled`로 끝난다. 대기 상태로 남지 않는다.
- `plugin.list`·`plugin.show`는 `auto_disabled`(자동 비활성화 여부), `last_failure: {kind, message, generation}`(마지막 기동 실패, 이후 연결해도 남는다), `start`(가장 최근 기동)를 함께 싣는다. `kind`는 `spawn_failed`(프로세스를 띄우지 못함)·`connect_failed`(핸드셰이크 전에 끝났거나 시간 안에 연결하지 않음)다. 기존 `enabled`·`running`의 뜻은 그대로다.
- 매니저는 실패를 호스트 알림 보고로 쌓고 GUI·헤드리스 pump 가 꺼내 `NotificationStore`에 남긴다(`app/plugin_failure_notice.rs`, gui feature 없는 헤드리스 빌드에도 들어간다, `source: "plugin"`). 서로 다른 사건이라 `NotificationStore::add_separate_with_ipc_body`로 넣어 병합 창 안에 이어 나와도 합치지 않는다. `notification.create`·OSC 알림의 병합(`add_with_level`)은 그대로다. 한 번의 실패는 경고, 자동 비활성화는 오류다. 같은 plugin 의 실패는 실패 창(10 초) 안에서 첫 실패 한 건만 경고로 남기고, 자동 비활성화는 따로 한 건 남긴다. 연결에 성공하거나 사용자가 다시 켜면 묶음이 끝난다. 알림 저장소가 준비되면 작업 공간이 없어도 옮긴다. GUI는 창의 engine이 생긴 뒤 꺼내므로 그 전의 부팅 중 실패는 그때 남는다. 사용자가 끈 plugin 은 기동하지 않아 보고가 없다. 알림은 plugin 을 ID 로 가리키고 매니페스트 문구를 싣지 않는다. Event Bus 의 `plugin.error`와 Plugins 창의 실행 오류 항목은 그대로다.

#### 초기화 단계 (`on_start`)

SDK 런타임은 hello 의 `capabilities`에 `start_finished`(`CAPABILITY_START_FINISHED`)를 늘 넣고, `on_start`가 돌아오면 첫 요청을 처리하기 전에 같은 연결로 끝 이벤트 `PluginEvent::StartFinished`를 한 번 보낸다(`runtime.rs`의 `worker_loop`). 끝 이벤트를 보내지 못하면 요청을 처리하지 않고 연결을 닫아 종료한다.

- 호스트는 프로세스마다 단계를 든다. 같은 연결에서 끝 이벤트보다 먼저 받은 호출이 초기화 중 호출이다. 단계는 그 프로세스의 첫 hello 에서만 열고, 끝 이벤트로 닫힌 뒤에는 다시 열리지 않는다. 새로 띄운 프로세스는 처음부터 다시 잡는다.
- 경계는 `on_start`가 실제로 돌아온 시각이 아니라 호스트가 끝 이벤트를 받은 위치다. `on_start` 안에서 응답을 기다려 부른 호출은 늘 끝 이벤트 앞이다. `on_start`가 띄운 다른 스레드가 반환 뒤, 끝 이벤트가 쓰이기 전에 보낸 호출은 초기화 중 호출로 받아들여질 수 있다.
- capability 와 끝 이벤트는 플러그인이 보내는 메시지다. 호스트는 인증된 연결인지만 확인하고 그 프로세스가 정말 `on_start`에서 돌아왔는지는 따로 검증하지 않는다. SDK 없이 프로토콜을 직접 구현한 플러그인에도 같은 경계가 적용된다.
- `settings.initialize_input_rule`은 초기화 중 호출만 받는다. `on_start` 안에서 응답을 기다려 부른다. 끝 이벤트 뒤의 호출과 끝 이벤트를 알리지 않는 플러그인(capability 가 없는 이전 SDK 포함)의 호출은 `-32024`로 거절된다. 성공 회신은 접수이고 적용·저장 결과는 다시 오지 않는다([API 레퍼런스](../reference/api.md)).

#### 무응답과 늦은 응답

- ping 간격은 15 초, healthcheck 무응답 기준은 답하지 않은 가장 오래된 ping 을 보낸 뒤 60 초다. 응답이 멈춘 뒤 재시작까지 최대 75 초이며 실제 연결 종료는 별도로 감지한다.
- 호스트 메인 루프가 멈춰 ping 을 보내지 못한 시간은 무응답으로 세지 않는다. 정지 직전 ping 에 답했다면(수신 스레드는 정지 중에도 돌아 정지 중의 응답도 기록된다) 정지가 풀린 뒤 첫 ping 의 격자 시각부터 다시 60 초를 센다. 복구가 격자 사이면 실제 송신 뒤로는 45~60 초이며, 75 초 검출 상한을 지키려고 격자 시각을 쓴다. 정지 전에 보낸 ping 에 아직 답하지 않았어도 정지 시간은 세지 않는다. pump 간격이 30 초(ping 두 주기) 이상 벌어지면 메인 루프 정지로 보고 미응답 기한을 그 시각부터 다시 세며, 그 pump 의 판정에서는 어떤 plugin 도 재시작하지 않는다. 첫 ping 전의 새 프로세스는 판정하지 않는다. 정본은 [타이머 허브](timer-hub.md#plugin-주기-작업과-healthcheck-검출-상한)다.
- 10 초 안에 spawn 실패 3 회면 자동 비활성화한다. 10 초짜리 연결 실패만 반복해서는 이 창 안에 3 회가 쌓이지 않는다.
- 무응답·namespace 연속 만료로 재시작한 plugin 과 앱 부팅 때 띄운 plugin(GUI·headless 부팅의 `discover_and_start`)은 그 기동이 실패(spawn 실패·연결 실패, 호스트 listener 를 열지 못해 띄우지 못한 경우 포함)해도 그대로 두지 않는다. 부팅 때 이미 떠 있는 plugin(사용자 enable·요청별 기동이 먼저 띄운 세대)은 부팅 기동으로 세지 않는다. 연결에 성공할 때까지 실패를 연속으로 세고, n 번째 실패 뒤 `10 초 × 2^(n-1)`(실패 창 단위, 10 초·20 초) 뒤 다시 띄운다. 연속 3 번째 실패에서 자동 비활성화하며(`auto_disabled: true`, `last_failure`에 마지막 실패, 자동 비활성화 오류 알림 한 건), 그 전에 재시도 없이 `enabled: true`·`running: false`로 남는 것은 아래 번들 업데이트가 끼어든 세 경우뿐이다. (a) 파일을 바꾼 뒤 쓴 파일이 검증을 통과하지 못했거나 config 쓰기가 실패한 경우, (b) 교체가 넘겨받아 새 파일로 띄운 기동이 실패한 경우(사용자 동작이라 재시도하지 않는다), (c) 쓰기 결과가 불확실한 경우다. 다시 띄워 연결하면 남은 surface 를 새 프로세스에 다시 게시한다. 사용자가 끄거나 다시 켜면 재시도 기록을 지우고, 꺼졌거나 제거된 plugin 은 다시 띄우지 않는다. 재시도를 기다리는 동안 번들 업데이트(`tasty plugin upgrade-builtins`)가 그 plugin 의 파일을 바꾸기 시작하면 교체가 재시도를 넘겨받는다. 연결을 기다리는 자동 재시작은 그 프로세스를 멈추고 다시 띄우는 교체(`--restart-running`)만 넘겨받는다. 무응답 재시작이 옛 프로세스를 아직 회수하는 중이면 교체는 회수 뒤 기동을 가져가면서 그 자동 재시작도 넘겨받는다. 두 경우 모두 예약 시각은 교체를 시작한 시각이다. 그 밖의 교체는 기록을 남겨 그 연결의 실패를 재시도한다. 재시도 기록과 예약을 지워 쓰는 동안 옛 파일로 띄우지 않고, 교체가 성공하면 새 파일로 띄운다. 이 기동은 사용자 동작이라 실패해도 재시도하지 않고 자동 재시작의 연속 실패로 세지 않는다. 설치본을 바꾸지 않은 채 교체가 실패하면(쓰기 전 검증 실패, 파일 작업 오류·거절) 넘겨받은 재시도를 실패 수와 예약 시각 그대로 되돌려 원래의 백오프·한도가 이어서 처리한다. 예약 시각이 지났으면 다음 tick 에서 띄운다. 옛 프로세스를 아직 회수하는 중이면 회수 뒤 기동으로 되돌리고 그 기동의 실패는 연속 실패로 이어 센다. 쓰기 결과가 불확실하거나 쓴 파일이 검증을 통과하지 못하면 옛 파일로도 띄우지 않는다(위 (a)·(c)). 사용자가 켠 기동(`enable`)의 실패는 재시도하지 않고 위 알림 경로로 바로 보인다. 요청이 필요로 해 띄운 기동(`start_one_enabled`)의 실패도 재시도하지 않는다(`manager/respawn.rs`, 타이머 `PluginTick::Respawn`).
- namespace 요청 기한은 `2 × (HEALTHCHECK_TIMEOUT + PING_INTERVAL)`, 현재 150 초다. 만료는 모든 caller에 `-32004`로 답한다.
- namespace 연속 만료 3 회는 다음 ping tick에서 재시작한다. 실제 namespace 응답은 늦게 와도 계수를 지운다.
  최근 만료 ID와 일치하는 응답만 한 번 소비하며 pong·hook 응답은 이 계수를 지우지 않는다.
- 늦은 target 응답은 post-hook을 부르지 않고 늦은 pre-hook은 target을 다시 부르지 않는다. 늦은 post-hook도 두 번 회신하지 않는다.
  hook의 지연 실패 계수는 그대로다. `-32004`는 결과를 모른다는 뜻이며 실행 취소를 보장하지 않는다.

#### 종료와 재기동

disable·healthcheck 재시작은 shutdown 요청 후 전용 회수 스레드가 최대 2 초의 정상 종료 기회를 주고 필요하면 kill한다.
메인은 회수 중에만 50ms 타이머로 완료된 스레드를 정리하고 `plugin process retired`에 시간·이유를 남긴다.
새 인스턴스는 회수 후에 시작한다. 회수 중 disable은 재시작 예약을 지운다.
회수 스레드 생성 실패에는 기존 동기 대기가 남는다.

remove·swap·실제 쓰기가 있는 upgrade-builtins·명시적 enable은 해당 회수를 기다린다.
변경할 파일이 없는 upgrade는 기다리지 않는다. 쓰기 뒤 재시작 예약을 잃지 않아야 한다.
disable 응답은 종료 완료가 아니며 회수 중 호출에는 `-32002`가 올 수 있다.
호스트 종료는 회수 중 자식도 정리하고 다시 띄우지 않는다.

재시작·disable·swap·연결 실패는 `forget_plugin_runtime`으로 subscription·pending·shared buffer·설정 페이지·등록 gate를 정리한다.
새 hello가 다시 등록되므로 plugin.loaded 등의 사건은 같은 plugin에 여러 번 올 수 있다.
회신 대상 없는 surface.create·restore·popup open pending도 보낸 plugin 기준으로 회수한다.

SDK shutdown은 ack 후 이미 worker 큐에 들어간 요청까지 처리한다. 백그라운드 HostHandle 때문에 큐가 닫히기를 기다리지 않는다.
수신 루프 종료 전후의 host.call 대기는 HostClosed로 끝낸다. main에서 run이 반환하면 자식 프로세스가 끝난다.

#### Surface kind 철회

disable·remove는 registry 정의를 삭제하지 않고 철회한다. 기존 surface의 저장·아이콘·이름은 get으로 읽고,
새 생성과 목록은 get_live·contains·kinds_snapshot에서 제외한다.
새 생성은 SurfaceKindWithdrawn으로 거절하며 사용자 동작에는 toast, Agent 동작에는 로그로 알린다.
거절된 변환은 최근 목록에도 넣지 않는다.
닫은 탭 복원·프리셋·markdown mirror는 대기 placeholder로 두고 새 hello가 오면 다시 만든다.
재시작·swap·연결 실패는 kind를 철회하지 않는다. 열린 surface 자체는 닫거나 바꾸지 않는다.

### 전송 지연 (Nagle 금지)

호스트와 plugin 사이 메인 채널(TCP · NDJSON)은 IPC · attach 소켓과 같은 **이중 방어**를 쓴다.

- **본문과 개행은 한 버퍼로 보낸다** — 양 끝의 모든 송신 자리가
  `tasty_plugin_protocol::write_line` 을 거쳐 본문과 개행을 한 버퍼로 `write_all` 1 회에 보낸다.
  단위 시험 `line::tests::write_line_emits_one_write_call` 이 시험 writer에 전달된 호출 수를 확인한다(각 호출자가
  이 함수를 쓰는지는 별도로 확인한다).
- **양 끝 소켓은 `TCP_NODELAY`** 다 — 호스트는 listener 가 연결을 받는 자리
  (`crates/tasty-host-plugin/src/listener.rs` `handle_incoming`), plugin 은 SDK `Connection::connect`.
  한 번에 써도 줄이 MSS 를 넘거나 직전 메시지가 아직 unACKed 면 다음 조각이 다시 Nagle 에 걸리므로
  이것이 없으면 안 된다.

보조 핸들 채널(Unix 도메인 소켓 · Windows named pipe)은 TCP 가 아니라 Nagle 이 없어 이 규칙의 대상이 아니다.

`handed_off_stream_has_nodelay`와 `connect_disables_nagle_on_the_host_channel`이
양 끝의 소켓 설정을 검사한다. IPC·attach의 같은 규칙은
[프레임 전송 지연](attach-behavior.md#프레임-전송-지연-nagle-금지)을 따른다.

### 채널 상한 (개수 · 바이트 · 합계)

호스트와 plugin 프로세스 하나 사이의 세 채널(요청 · 응답 · 이벤트)에는 상한이 셋 걸린다.

| 상한 | 값 | 무엇을 묶나 | 근거 |
|---|---|---|---|
| 개수 | 채널마다 1024 건 | 큐에 쌓인 메시지 수 | [IPC 서버](../architecture/ipc-server.md) |
| 큐 바이트 | 큐마다 16 MiB | 큐 하나에 쌓인 줄의 바이트 | [IPC 서버](../architecture/ipc-server.md) |
| 합계 바이트 | 프로세스 전체 64 MiB | 모든 plugin · 모든 채널을 더한 바이트 | docs/architecture/ipc-server.md |

- **포화의 답은 방향이 정한다** — 호스트 → plugin 요청은 **거절**(호스트 프레임이 서지 않게),
  plugin → 호스트 응답·이벤트는 **대기**(plugin 의 소켓 읽기가 선다 = backpressure). 세 상한 모두
  같은 규칙이다.
- **빈 큐는 한 건을 늘 받는다.** 상한은 누적에 걸린다 — 상한보다 큰 한 건도 큐가 비어 있으면
  들어간다. 그러지 않으면 그 한 건이 대기 방향을 영영 세운다. 그래서 실제 상한은 "상한 + 큐마다
  한 건" 이고, 한 줄의 크기는 따로 묶이지 않는다(plugin 소켓에 줄 길이 상한이 없다).
- **바이트는 소켓의 줄 길이로 잰다**(개행 포함). 추정하지 않는다.
- **제어(ping · shutdown)는 합계 상한을 면제한다** — 개수와 큐 바이트 상한은 그대로 받는다. 합계는
  다른 plugin 이 채울 수 있어서, 거기에 제어를 걸면 건강한 plugin 이 남의 포화로 무응답 재시작되거나
  graceful 없이 kill 된다(docs/architecture/ipc-server.md의 전송 거절 처리).
- **합계는 plugin 을 가로지른다.** 합계가 찬 동안에는 **다른** plugin 의 요청도 거절되고 다른
  plugin 의 reader 도 기다린다. 큐 상한이 합계보다 작아 plugin 하나가 혼자서는 합계를 못 채운다.
- 호스트 로그에서 구분된다 — `request queue full`(개수) · `request queue over its byte budget`
  (큐 바이트) · `plugin channels over their total byte budget`(합계).
- 렌더 데이터(egui-mesh 기하·텍스처)는 이 채널을 안 탄다 — 공유 메모리 버퍼 한 칸을 덮어쓰고
  host 는 surface 마다 마지막 프레임만 든다. 쌓이는 큐가 없다(docs/architecture/ipc-server.md의 공유 메모리 예외).
- 현재 누적은 `PluginManager::channel_bytes`(큐별 바이트·최댓값·거절·대기 누계)가 낸다. **이
  값을 읽는 IPC/CLI 는 아직 없다.**

`crates/tasty-host-plugin/src/manager/pump.rs`는 이벤트 처리와 생성·회수 FIFO를 소비한다. `pump/retirement.rs`는 원 surface binding·plugin process에 고정된 회수 요청과 ACK 추적을 담당하며, publication 장벽의 제어 전용 pump와 대기 바이트 예산은 `pump.rs`에 남는다.

### 큐 포화 통지 (호스트가 버린 요청을 plugin 이 안다)

호스트 → plugin 요청 큐는 유한하고, 차면(개수든 바이트든 — 위 "채널 상한") **기다리지 않고 거절**한다 — 그 방향에서
기다리면 호스트 프레임이 통째로 선다([IPC 서버](../architecture/ipc-server.md)).
거절된 요청은 소켓에 안 나가므로 plugin 은 그것이 있었다는 사실 자체를 모른다.

그래서 버린 수를 **다음으로 실제 큐에 들어가는 요청**에 얹는다 —
`PluginRequest.dropped_requests`. 별도 통지 메시지를 만들면 그 통지도 같은(찬) 큐를
써야 해서 자기모순이고, 자리가 났다는 것은 plugin 이 하나라도 소비했다는 뜻이므로
다음 요청이 실제로 전달되면 plugin이 이 값을 읽을 수 있다. 근거는
[IPC 서버](../architecture/ipc-server.md).

SDK 가 셋으로 노출한다.

- **`warn` 로그** — 값이 0 이 아닌 줄을 받으면 SDK 가 자동으로 남긴다
  (`host dropped N request(s) to this plugin before this one`). plugin 이 아무것도 안
  해도 로그에는 남는다.
- **`Plugin::on_host_dropped_requests(dropped)`** — worker 스레드에서 dispatch 직전
  1 회. 기본 구현 no-op 이라 기존 plugin 은 안 움직인다.
- **`HostHandle::dropped_by_host()`** — 누적값. `HostHandle` 은 `Clone` 이고 값을
  공유하므로 자체 background 스레드에서도 읽는다.

**무엇이 버려졌는지는 알 수 없다** — 호스트도 안 들고 있다. 그래서 처방은 재요청이
아니라 **자기 작업량을 줄이는 것**이다(polling 간격, 렌더 빈도, 사용자 통지).

포화로 버려진 요청이 plugin 이 부른 호스트 호출의 결과(`ipc.result`)였으면 호스트는 그 호출을 더 일찍 끝내지 않는다. SDK 수신 루프가 계속 돌면 `HostHandle::call` 은 요청을 보낸 뒤 `HostHandle::timeout`(기본 60초)이 지나 `PluginError::HostCallTimeout` 으로 돌아온다. 다음 요청에 실린 `dropped_requests` 도 그 호출을 끝내지 않는다. 그 전에 연결이 끊기거나 `shutdown` 메시지를 받아 수신 루프가 끝나면 기다리던 호출은 `PluginError::HostClosed` 로 돌아온다.

### 프로세스 수명 결박 (3 OS — 크래시·강제종료 포함)

정상 종료에서는 `PluginProcess::shutdown`과 `Drop`이 자식을 정리한다.
Drop이 실행되지 않는 크래시·강제 종료에 대비해 `PluginReaper`가 아래 장치를 사용한다.
설정 실패 시에는 경고를 남기고 기존 kill 기반 정리로 돌아가므로 모든 종료 상황을
무조건 보장하는 것은 아니다.

| OS | 메커니즘 | 통합 지점 | 손자(node/chrome) |
|----|----------|-----------|--------------------|
| **Windows** | Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). 호스트가 Job 핸들을 `PluginManager` 수명 동안 소유 → 호스트 사망 시 핸들 닫히며 OS 가 Job 내 전 프로세스 강제 종료. | 호스트 `adopt`(각 자식 assign) | **자동 커버**(Job 멤버십 자식 상속) |
| **Linux** | `prctl(PR_SET_PDEATHSIG, SIGKILL)` (자식 `pre_exec`). 부모 사망 시 커널이 직속 플러그인에 SIGKILL. **PDEATHSIG 는 fork 한 *스레드* 종료에 발화**하므로(man prctl 경고) 모든 spawn 은 `PluginReaper::spawn_bound` 가 프로세스 수명의 영속 spawner 스레드에서 fork 한다 — 단명 스레드(부트 워커 등)에서 직접 spawn 하면 그 스레드 종료 시 plugin 전원이 SIGKILL 된다. | 호스트 `prepare`(pre_exec) + `spawn_bound`(영속 스레드 fork) | 고아 허용(범위 밖) |
| **macOS** | PDEATHSIG 등가물 부재 → SDK 런타임 watchdog 이 `getppid` 폴링(500ms)해 부모 PID 변화 감지 시 self-exit. 호스트는 `TASTY_HOST_PID` env 만 주입. | 플러그인 SDK(`runtime.rs`) | 고아 허용(범위 밖) |

모든 결박 실패(Job 생성/assign 실패 등)는 `tracing::warn!` 으로 흡수하고 기존 kill 기반 정리로 degrade — 결박 실패가 기능이나 호스트를 죽이지 않는다.

Linux spawner가 자식을 생성한 뒤 요청자가 결과 채널을 닫았다면, 반환된 자식 핸들로
종료와 wait를 수행한다. 전달받은 호출자가 없다는 이유로 Child를 버리면 프로세스가 남는다.
결과 전달에 성공한 자식은 기존 호출자가 수명을 관리한다.

PTY 셸도 별도 정리 경로가 있다. Windows에서는 `tasty-reaper`의 호스트 Job Object에
`Terminal::new`가 셸 PID를 등록한다. plugin Job과는 별도 인스턴스다.
Unix에서는 PTY master가 닫히며 SIGHUP이 전경 프로세스 그룹에 전달된다.
신호를 무시하거나 분리된 자식까지 모두 종료한다고 일반화하지 않는다.
`portable-pty::CommandBuilder`는 `pre_exec`를 제공하지 않아 셸에 PDEATHSIG를 설치하지 않는다.

정상 종료 경로(surface 닫기/quit)에서는 `tasty-terminal` 의 `Pty` Drop 이 셸을 명시적으로 kill 해 PTY master HUP 에만 의존하지 않는다. 결정 배경·대안·재검토 조건은 [터미널 (Terminal)](../surfaces/terminal/index.md).

### 토큰 핸드셰이크 (보안)

호스트가 `127.0.0.1:0`(랜덤 포트) listen → 토큰을 listener 에 **먼저 등록**(`HostListener::register`)하고 spawn 하며 `TASTY_HOST_IPC_PORT` + `TASTY_PLUGIN_TOKEN` 전달 → 플러그인이 그 포트로 connect 후 **첫 줄에 `AuthMessage{plugin_id, token}`** 전송 → 토큰 일치해야 인증 통과(`HANDSHAKE_TIMEOUT` 10s 내 — 호스트는 이 대기를 메인 스레드 밖에서 한다, 위 "기동과 연결"), mismatch 면 즉시 끊음. 등록이 spawn 보다 앞서는 이유: 채널이 Nagle 을 끄므로 인증 줄이 지연 없이 도착해, spawn 뒤에 등록하면 plugin 이 그 틈에서 이겨 모르는 토큰으로 거절된다(시험 `a_connection_that_authenticates_before_the_wait_is_kept` 은 등록 뒤·대기 전에 도착한 인증을 listener 가 붙잡아 두는지, `a_dropped_registration_is_withdrawn` 은 버린 등록이 거둬지는지 본다). 등록이 spawn 보다 앞선다는 순서 자체는 `manager::tests_connect::the_connection_is_registered_before_the_child_starts` 가 고정한다 — 시험 전용 hook(`process::AFTER_CHILD_SPAWN_DELAY`)이 자식을 띄운 직후 호출 스레드를 1 s 세워, 등록이 그 뒤면 곧바로 연결한 가짜 plugin 이 모르는 토큰으로 거절돼 실패한다. 실행 중에는 GUI 부팅 로그의 `plugin auth with unknown/expired token` 줄 수로도 볼 수 있다(0 이어야 한다). SDK transport 가 이 핸드셰이크를 자동 수행하므로 작성자는 보통 신경 쓸 필요 없다.

## 8. 규약

- **이름**: crate `tasty-plugin-<name>` = binary 이름, id `com.x.<name>`(다어절 hyphen), IPC prefix 와 i18n key root 는 각각 id 마지막 segment 의 `_` 변환. 이름을 짓는 관례이며, 선언한 `contributes.ipc_namespace` 가 id 나 i18n key root 와 같은지는 검사하지 않는다.
- **i18n**: 매니페스트 `*_i18n_key` 는 host 가 lookup. 플러그인이 직접 그리는 텍스트는 `tasty_plugin_sdk::i18n::Translator`(`TASTY_LOCALE` 주입 — host 가 부팅 시 `general.language` 에서 set, §7 표). host 가 lookup 하는 키는 위 i18n key root 로 시작한다. `surface.kind.<kind>` 같은 예외와 겹쳤을 때의 동작은 [국제화](i18n.md#키-이름과-겹칠-때)에 있다.
- **자식 agent 토큰**: 자식 agent 에게 줄 토큰은 `session.issue` 로 필요한 것만 넘긴다. plugin 은 자기가 쥐지 않은 토큰도 넘길 수 있다([plugin-permissions](plugin-permissions.md#agent-caller--session-token--temp-grants)).
- **모듈 분리**: `main.rs`가 약 300줄을 넘으면 역할에 따라 `state.rs`·`handlers.rs`·
  `install.rs` 등으로 나눈다. Claude·Codex·image plugin의 모듈 구성을 참고한다.
  파일별 현재 줄 수는 문서에 복제하지 않는다(docs/documentation-model.md).

- **Cargo**: `tasty-plugin-protocol` 직접 의존 금지 — SDK 가 re-export. `[lints] workspace = true`.

## 9. 빌드 & 설치

```bash
cargo build --release -p my-plugin
tasty plugin install <plugin-dir>    # 신뢰 판정 → 복사 → spawn
```

플러그인 폴더에는 일반 파일과 폴더만 둔다. 같은 폴더에 대소문자만 다른 이름이 둘 있으면 [설치를 거절한다](../features/plugin-system/index.md#설치-승인과-실행-전-대조).

**서명과 공개 키**: 설치(`tasty plugin install`·GUI Add 탭)는 debug·release 모두 폴더를 복사하기 전에 매니페스트 서명을 판정한다([플러그인 시스템](../features/plugin-system/index.md)). 서명하지 않은 커스텀 plugin 은 미인증이며, CLI 는 원인·위험 경고와 함께 거부하고 `--allow-unverified` 로 다시 설치하라고 안내한다. GUI 는 같은 경고를 보이고 사용자가 `Add anyway` 를 고를 때만 설치한다. 선택한 뒤에는 목록의 미인증 표시 외에 실행 제한이 없다. 사용자가 서명 키의 지문을 확인할 수 있도록 서명과 공개 키 파일을 함께 배포한다. Tasty에 내장된 키가 아니면 서명해도 미인증이며, 선택을 저장하지 않으므로 설치할 때마다 같은 경고가 보인다.

```bash
openssl genpkey -algorithm Ed25519 -out my-plugin.pem                       # 1회. 비밀 키는 배포하지 않는다
openssl pkey -in my-plugin.pem -pubout -outform DER | tail -c 32 > <plugin-dir>/tasty-plugin.toml.pub
./scripts/sign-bundle.sh --key my-plugin.pem --manifest <plugin-dir>/tasty-plugin.toml   # → tasty-plugin.toml.sig
```

- `tasty-plugin.toml.sig` 는 매니페스트 SHA-256 digest 의 Ed25519 서명(raw 64 byte)이고, `tasty-plugin.toml.pub` 는 raw 32 byte 공개 키다. 형식은 [플러그인 패키징](plugin-packaging.md#서명)에 있다. 매니페스트를 한 줄이라도 고치면 다시 서명한다.
- 호스트에 내장된 키가 아니면 모르는 키다. GUI 는 fingerprint 를 보이고 `Add anyway` 를 고를 때만 설치하며, CLI `install` 은 `--allow-unverified` 가 있을 때만 설치한다. 사용자가 키를 신뢰 목록에 넣는 기능은 없다.
- `.pub`가 없으면 `missing-pubkey`로 표시한다. 공개 키와 서명이 일치하지 않으면 설치를 거절한다. 서명 판정은 매니페스트 한 파일이 그 키로 서명됐는지만 확인한다. 바이너리 내용이나 실행 중 동작은 확인하지 않으며, 원칙의 인증(공식 플러그인은 공식 릴리스 절차로 만든 산출물, 커스텀 플러그인은 마켓플레이스가 소스를 확인하고 직접 빌드한 산출물. 향후 기능)과 다르다.
- 부팅 탐색은 release에서 승인 기록과 파일이 일치하는 플러그인만 등록한다. debug에서는 서명이 없어도 등록하지만 매니페스트 서명이 일치하지 않으면 거절한다. debug 에서 설치가 통과했다는 사실만으로 release 사용자 경험을 확인했다고 보지 않는다.

**번들 플러그인 개발**: 공식 플러그인(`BUILTINS`, `crates/tasty-host-plugin/src/builtin.rs`)의 소스는 공식 플러그인 레포에 있다. 개발 번들(`target/<profile>/builtin-plugins/`)은 `just build-plugins` 가 잠금 파일의 릴리스 산출물을 받아 준비하고, 플러그인 코드를 고칠 때는 그 레포 체크아웃에서 `just build-plugins --from-checkout [DIR]` 로 빌드해 같은 자리에 놓는다. 호스트 계약(SDK·protocol 등)과 플러그인을 함께 바꾸면 `--with-local-tasty` 를 더해 이 체크아웃의 tasty 패키지로 빌드한다. 받은 산출물과 `--with-local-tasty` 없는 빌드는 플러그인 레포가 기준으로 삼은 tasty 커밋의 계약으로 만들어지므로, 그 뒤 이 체크아웃이 바꾼 계약에는 맞지 않을 수 있다. 명령·옵션·서명 순서는 [build.md "Plugin 빌드 / 스테이징"](build.md#plugin-빌드--스테이징)에 있다. 호스트는 어느 프로필에서도 부팅할 때 workspace 의 크레이트를 번들로 옮기지 않으므로, 모든 프로필에서 해당 프로필의 `just build-plugins`(release 는 `just build --release` 도 된다)로 미리 스테이징한다. bundle→설치 디렉터리 sync(`install_builtins_if_needed`)는 개발 빌드에서만 실행한다. 배포 빌드는 [설치 승인](../features/plugin-system/index.md#설치-승인과-실행-전-대조)을 거친다. 이 복사는 macOS의 `com.apple.quarantine` 같은 확장 속성을 지우지 않는다. 앱 번들 안 파일에 그 속성이 남아 있으면 복사본도 같은 속성을 가질 수 있고, 처리는 사용자가 정한다([본체와 기반 기술](../principles/control-and-data.md#본체와-기반-기술)). **부팅 없이, 실행 중인 tasty 에 플러그인 변경만 반영하는 절차(호스트 재빌드·재시작 불필요)는 아래 §9.1.**

디버깅: `tasty plugin logs <id> --follow` / `~/.tasty/plugins-logs/<id>.log` / `RUST_LOG=debug`.

### 9.1 실행 중인 tasty 에 번들 플러그인만 반복 갱신 (호스트 재빌드·재시작 불필요)

**플러그인은 호스트(tasty 본체)와 별개의 자식 프로세스다.** 번들 플러그인의 코드/매니페스트/임베드 리소스만 고쳤다면 **본체를 재빌드·재시작할 필요 없이 그 플러그인만** 갱신하면 실행 중인 tasty 에 반영된다. (호스트 코드 `src/`·다른 크레이트를 고쳤을 때만 본체 재빌드+재시작이 필요하고, 그건 실행 중 exe 잠금 때문에 보통 사용자 도움이 필요하다.)

**0) 실행 중인 tasty 의 프로필을 먼저 확인** — 그 프로필로 플러그인을 빌드해야 한다. 번들 스테이징 경로가 `target/<profile>/builtin-plugins/` 라, 프로필이 어긋나면 엉뚱한(옛) 바이너리가 sync 된다.
```bash
# 어떤 exe 가 떠 있나: Windows  tasklist | findstr tasty  ·  Linux/macOS  ps aux | grep tasty
# 경로로 profile 판별 (…/target/release/tasty → release, …/debug/… → debug, 설치본 → dist).
# 개발 중이면 보통 target/debug/tasty → 이하 예시도 debug.
```

**1) 정지** — 실행 중인 플러그인은 설치 폴더(`~/.tasty/plugins/<id>/`)의 실행 파일을 쓴다. Windows 는 그 실행 파일을 잠가 3) 의 `upgrade-builtins` 가 설치 폴더를 덮지 못한다. 2) 의 번들 준비는 설치 폴더를 건드리지 않지만 순서를 단순하게 하려고 먼저 정지한다. 다른 OS 도 같은 순서로 한다.
```bash
tasty plugin disable com.tasty.<name>
```

**2) 그 프로필로 번들 준비(서명 포함)**
```bash
PROFILE=debug just build-plugins --from-checkout       # 실행 중 tasty 와 같은 프로필. 고친 플러그인 레포 체크아웃에서 빌드
PROFILE=debug just build-plugins                       # 잠금 파일의 릴리스 산출물로 되돌릴 때
```
release/dist 프로필은 같은 명령이 키 준비 → 빌드(또는 받기) → `sign-bundle.sh --dir` 서명까지 한다. 서명이 없으면 다음 단계가 `untrusted: UnknownKey` 로 skip 한다. debug 호스트는 서명을 보지 않는다. release/dist 의 `upgrade-builtins` 는 workspace 소스를 읽지 않는다.

**3) 재동기화 → 재기동 (순서 중요)**
```bash
# 1) 에서 disable 하지 않았다면 여기서 먼저 정지한다. 안 하면 실행 중 .exe 를 잠가 upgrade 가 'os error 5(액세스 거부)'
# disable은 보통 회수를 별도 스레드에 맡긴다. 다음 upgrade-builtins는 실제로 쓸 때만
# 기존 회수 작업을 기다린다. 정상 종료 기한은 2s이며 kill/wait까지 포함한 전체 상한은 아니다.
# 변경이 없어 건너뛰는 플러그인은 기다리지 않는다.
tasty plugin upgrade-builtins         # 번들→user dir(~/.tasty/plugins) 재sync. 매니페스트 version 올렸으면 upgraded
#   ※ version 을 안 올려도 반영된다 — 같은 버전 갈래는 **내용으로** 판정해 다른 파일만 옮긴다
#      보고문은 여전히 'skipped' 로 나오지만 사유가 갈린다 — 'content resync: files rewritten' 이면 옮긴 것이고
#      'nothing to write' 면 이미 같았다는 뜻이다. `--force` 는 **설치본 버전이 번들보다 높아** 건너뛰는 갈래에만 필요하다.
tasty plugin enable com.tasty.<name>  # 재기동 — 호스트가 새 매니페스트를 레지스트리에 재적재
# 기존 회수가 진행 중이면 enable이 그 작업의 완료를 기다린 뒤 새 프로세스를 시작한다.
# 이 대기도 전체 2s 상한은 아니다. enable 성공은 spawn 완료이며 연결·hello 완료는 아니다(docs/dev-guide/plugin-development.md).
# 새 프로세스가 뜨면 열어 둔 surface 를 다시 게시한다(§ Surface kind 의 재게시 문단).
```

내용 비교를 **해시가 아니라 바이트로** 하는 근거와 잰 값·대안·재검토 조건은
이 문서.

**4) 실행 중 tasty 에 대해 실동작 검증**
```bash
tasty <plugin-cli> --help             # 새 서브커맨드/매니페스트 반영 확인
tasty <plugin-cli> <cmd> ...          # CLI→IPC→실행 중 호스트→플러그인 경로로 실제 동작 확인
```

> **왜 호스트 재시작이 필요 없나**: `tasty <plugin> --help` 는 매번 새 CLI 프로세스가 **설치된 매니페스트**(`~/.tasty/plugins/<id>/`)를 읽으므로 upgrade 즉시 반영되고, IPC 디스패치는 `disable/enable` 이 플러그인 프로세스를 재기동하며 호스트 레지스트리를 갱신한다. 따라서 **본체 GUI 를 껐다 켤 필요가 없다.**

## 10. 한계 (현재 SDK)

- async 미지원 — 모든 콜백 동기(무거운 I/O 는 플러그인 내부 thread).
- HotReload 미지원 — 코드 변경은 재빌드 후 `disable && enable`(전체 반복 절차는 [§9.1](#91-실행-중인-tasty-에-번들-플러그인만-반복-갱신-호스트-재빌드재시작-불필요)). 단 플러그인만 갱신하면 되고 **호스트 재빌드·재시작은 불필요**.
- 플러그인 프로세스의 직접 `std::fs`·네트워크 접근은 OS 샌드박스가 없어 막지 않는다([plugin-permissions 한계](plugin-permissions.md#한계)).

## 관련

- [concepts/plugins](../concepts/plugins.md) — 분류 축·매니페스트 선언 개요
- [plugin-permissions](plugin-permissions.md)
- [plugins/](../plugins/index.md) — 번들 플러그인(= 예제) 카탈로그
- [features/plugin-system](../features/plugin-system/index.md) — 설치/관리 UI

## 실패 후 로컬 정리

hook callback 뒤에 반드시 할 로컬 정리가 있다면 호스트 호출 실패를 기록한 뒤 그 정리를 마친다.
예를 들어 surface가 이미 닫힌 Claude hook은 host 알림 실패 때문에 로컬 hook 상태 정리까지 건너뛰지 않는다.
호출 성공으로 위장하는 것이 아니라 warning과 로컬 정리를 함께 수행하는 규칙이다.
정리가 없는 경로는 기존 오류 전파를 유지할 수 있다. Codex hook 등과 모양만 맞추려고 일괄 변경하지 않는다.

## 튜토리얼 가이드 제공

매니페스트의 `[contributes.tutorial]`에 플러그인의 번역 키 두 개를 지정하면 활성 플러그인의 가이드가 튜토리얼 목록의 커스텀 탭에 나타난다. 제목과 사용 방법을 플러그인의 `lang/` 파일에 함께 배포한다. 가이드를 읽는 데 별도 IPC 호출이나 권한은 필요하지 않다.

```toml
[contributes.tutorial]
title_key = "my_plugin.tutorial.title"
body_key = "my_plugin.tutorial.body"
order = 10 # 같은 탭 안의 표시 순서. 생략하면 0
```

## Surface 키 포커스

SDK의 `Plugin::create_surface_with_focus`와 `Plugin::restore_surface_with_focus`는 요청 최상위의 `focused`를 읽는다. 값이 없는 이전 호스트에서는 `None`이다. 기본 구현은 기존 생성·복원 메서드를 호출한다. 새 일반 surface는 키를 받기 전이라 `Some(false)`로 시작한다. 프로세스 재연결 시에는 마지막으로 전달한 값을 사용한다. egui mesh는 최초 입력과 같은 값을 받는다.

이후 `surface.focused`와 `surface.unfocused`를 모두 구독하고 각 이벤트의 `surface_id`로 상태를 관리한다. 닫힘은 `surface.closed`에서 정리한다. 키 포커스는 창마다 독립적이다. 테마의 `surface_bed_focused()`와 `surface_bed_unfocused()`로 바탕색을 읽을 수 있다. 바탕 변경은 선택 사항이다. 바탕 포커스를 선언하지 않은 종류는 호스트가 띠를 그린다. 원격 점유에 따른 바탕 표시와 키 입력 가능 여부는 다를 수 있다.

`bed_focus`를 선언한 egui mesh 플러그인은 바탕을 보일 영역을 투명하게 남길 수 있다. 호스트는 egui 기본 폰트 텍스처가 있는 프레임에 로컬 바탕을 먼저 그린다. 서버와 mirror는 같은 도형을 받아도 각 창의 포커스와 점유 상태를 적용한다. 숨겨진 탭을 다시 열 때도 포커스에 따라 합성 캐시를 갱신하므로 새 플러그인 프레임을 기다리지 않는다.

## Surface 문맥 메뉴

플러그인이 등록한 종류에 명령을 추가할 때 같은 매니페스트에 항목을 선언한다. 아래 예시는 해당 플러그인이 `viewer`를 선언한 경우다.

```toml
[[contributes.commands]]
id = "viewer.inspect"
title_i18n_key = "viewer.inspect"
scope = "surface"

[[contributes.menu_items]]
menu = "surface"
when = "kind=viewer"
command = "viewer.inspect"
```

표시 이름은 명령의 번역 키에서 가져온다. 종류가 일치하는 로컬 surface에만 표시한다. 다른 플러그인 소유 종류, 선언하지 않은 명령, 전역 명령, host action, 중복 항목은 거절한다. 선택하면 소유 플러그인의 `handle_command`에 원래 surface ID와 명령 ID를 전달한다. 선택 전에 종류가 해제되거나 대상이 사라지면 실행하지 않는다. mirror에서 로컬 플러그인의 명령을 실행하지 않는다.

WebView에서 복사를 제공하고, 로컬 mesh에서 플러그인이 기여한 항목이 있으면 메뉴가 우클릭을 먼저 받는다. 나머지 mesh 입력과 터미널의 마우스 보고 규칙은 유지한다.

## 플러그인 창

호스트가 일반 Tasty 창의 제목 표시줄, 앱 아이콘, 크기와 닫기 동작을 관리한다. 플러그인은 시작할 때마다 `HostHandle::declare_window`로 자기 프로세스가 소유한 surface 종류를 등록한다. `window.declare`의 예시는 다음과 같다.

```json
{"id":"document","kind":"viewer","title_i18n_key":"viewer.document","default_size":[900,640],"min_size":[480,320],"resizable":true,"multi_instance":false,"owner":"window"}
```

크기는 논리 픽셀 단위다. 생략하면 본체 새 창의 크기를 쓴다. `owner`의 기본값은 `none`이다. `window`이면 요청을 받은 창을 닫을 때 함께 닫힌다. 함께 닫힐 플러그인 창만 남는 메인 창을 닫으면 마지막 창을 닫을 때와 같은 종료 절차(닫기 동작 설정)를 따른다. 같은 ID로 선언을 다시 보내면 앞으로 여는 창에 적용된다. `window.undeclare`는 `{"id":"document"}`를 받아 새로 열기를 중단한다.

`host.open_window("document", json!({"file":path}))`는 창 ID를 돌려준다. 응답 시점에 첫 surface 준비는 진행 중일 수 있다. 명령을 처리하는 동안 SDK가 현재 요청 번호를 함께 보내면 호스트가 입력 출처를 확인한다. 다른 스레드나 타이머에서 열면 포커스를 옮기지 않는다. 첫 surface의 인자는 `tab.create`(IPC·CLI)로 만든 새 탭과 같은 규칙으로 정한다. 없는 키에는 `default_params`를 채우고, 상대 경로인 `file`은 절대 경로로 바꾸며, 새 창을 만들 때 `cwd`가 없는 폴더이면 `window.open`을 거절한다. 도구 메뉴 등 화면에서 연 새 탭은 이 셋을 하지 않는다. 상대 경로는 인자에 `file_base`가 있으면 그 폴더, 없으면 요청의 `cwd`가 아니라 Tasty의 실행 폴더를 기준으로 푼다([경로 해석](../concepts/path-resolution.md#실행-폴더)). 실행 폴더를 알 수 없는 경우처럼 풀지 못하면 요청을 거절하지 않고 받은 값을 그대로 넘긴다. `html` 종류의 `url`에 든 파일 경로도 같다. 첫 탭의 이름은 새 탭의 자동 이름과 같은 규칙으로 정하고, 인자에 든 `name`은 탭 이름으로 쓰지 않는다. 자동 이름은 `name_from_param`이 가리키는 인자가 있으면 그 경로의 마지막 이름이고, 없으면 `display_name_i18n_key`의 번역이다. 그 키의 번역이 없으면 키 문자열이 그대로 나온다. 단일 인스턴스에서 다시 열면 같은 ID를 돌려주며 기존 문서 내용은 유지한다.

```toml
[[contributes.tool]]
id = "document"
label_i18n_key = "viewer.document"
action = { kind = "open_window", window_id = "document" }
```

도구 항목을 누르면 빈 인자로 새 문서를 연다. 파일이 필요한 경우 surface 문맥 메뉴 명령에서 `open_window`를 호출한다. 창 종료는 `window.closed`를 구독해 확인한다. 첫 surface를 준비하는 동안 주인 창이 닫히는 등으로 취소된 창도 `host.open_window`가 돌려준 ID로 한 번 알린다. 플러그인 프로세스가 끝나면 창과 선언이 사라진다. macOS에서 앱을 최소화하면(닫기 동작 설정이나 단축키) 플러그인 창은 보관하지 않고 닫히며, 주인이 있던 창의 사유는 `owner_closed`, 없던 창은 `user`다. 그 창 안에 사용자가 연 터미널도 함께 끝난다. 그 창에 연결된 디스플레이 창은 연결이 풀린 채 다른 창과 함께 없어지지만, engine과 View 상태는 보관되어 터미널은 끝나지 않는다. 다만 연결이 풀렸으므로 앱을 다시 띄워도 이 디스플레이 창은 자동으로 돌아오지 않고, 디스플레이 창 목록에서 다시 열 때까지 보관된 채로 남는다. [GPU 오류](gpu-rendering.md#gpu-오류와-창-다시-열기)로 창을 모두 닫을 때도 플러그인 창은 보관하지 않고 닫히며 그 안의 터미널도 함께 끝난다. 사유는 주인이 있던 창이 `owner_closed`, 없던 창이 `crash`다. 연결된 디스플레이 창은 연결이 풀린 채 다른 창과 함께 닫혔다가 다시 열리고, 플러그인 창은 자동으로 다시 열지 않는다. 선언은 남으므로 돌아온 뒤 다시 열 수 있다. 현재 모델리스 창만 제공하며 재시작 복원은 지원하지 않는다.
