# 의존성 이슈 모니터링

외부 의존성에서 비롯돼 우리 코드로 즉시 해결할 수 없는 빌드 이슈 추적.

## `winit` — 포크 핀 (IME · Wayland 비밀 칸 조합 · X11 서버 재연결 · X11 커서 진입 · X11 키 출처 · 외부 토큰 활성화 · Windows 커서 복귀)

`Cargo.toml` 의 `[patch.crates-io]` 가 winit 을 포크 `tasty-terminal/winit-ime-fix` 의 `tasty/wayland-secret-ime-20261224` 브랜치에 공개된 커밋에 핀:

```toml
winit = { git = "https://github.com/tasty-terminal/winit-ime-fix.git", rev = "e459d49b2ebb8d2faebccdb740eabcafc982e321" }
```

- **포크가 담은 패치**: 업스트림 winit 0.30.13 위에 아래 변경을 얹었다.
  - 한글·CJK IME 입력 수정(macOS 한글 IME 트리거 키, 입력 소스 전환 뒤 첫 글자, 2벌식이 선택된 채 처음 활성화됐을 때의 첫 자모, Cmd 키를 누른 동안 IME 처리 건너뛰기). 업스트림 PR [#4478](https://github.com/rust-windowing/winit/pull/4478) 에는 이 중 한글 IME 트리거 키(조합을 확정시킨 스페이스 등의 중복·누락) 수정만 들어 있다. 나머지 셋은 이 PR 에 없다.
  - Linux Wayland 에서 `ImePurpose::Password` 를 text-input-v3 의 목적 `normal` 과 힌트 `sensitive_data` 로 보낸다. 업스트림은 목적 `password` 와 같은 힌트를 보낸다. 목적이 `password` 이면 ibus-hangul 과 기본 설정의 fcitx5 가 조합을 하지 않고, GNOME Shell 은 ibus 가 아닌 자판이 함께 있으면 ibus 입력 소스를 끈다. 그러면 다른 기기에서 정한 한글 암호를 비밀 입력칸(`SecretInput`)에 칠 수 없다. 힌트가 남아 있어 입력기는 민감한 글자라는 것을 안다. `Normal` 과 `Terminal` 이 보내는 값과 다른 OS 의 동작은 업스트림과 같다. 업스트림에는 이 변경이 없다. 시험: 포크의 Wayland `text_input` 모듈 안 단위 시험(`password_is_sensitive_normal_text`).
  - macOS `NSApplicationDelegate` 를 외부에서 바꿔도 panic 하지 않게 하는 수정.
  - Linux X11 원격 XIM을 이벤트 기반 프로토콜로 처리하고 응답 기한이 지나면 연결 세대를 폐기한다. 서버 광고 또는 재시도 기한 뒤 다시 연결한다. local Compose와 키의 불확실한 결과, 자원 수명 및 검증 한계는 [X11 IME 서버 복구](x11-ime-recovery.md)에 있다.
  - Windows `WM_MOUSELEAVE` 에서 마지막 커서 위치를 비운다. 업스트림은 이 값을 남겨, 포인터가 창(또는 자식 창인 WebView)을 떠났다가 떠난 화소로 곧바로 돌아오면 같은 좌표의 이동으로 보고 `CursorMoved` 를 내지 않는다. 그러면 다음 누름에서 둘이 따로 어긋난다. Tasty 는 좌표 없는 버튼 사건을 받아 누름이 닿은 대상을 찾지 못하고 pane 을 활성화하지 못한다(`src/view/main/pointer/mouse.rs` 의 `MainView::pointer_hit_now` 가 마지막 커서 위치로 찾는다). egui-winit 은 `CursorLeft` 에서 비운 포인터 위치가 다시 채워지지 않아 그 누름으로 egui `PointerButton` 을 만들지 않는다(`State::on_window_event` 의 `CursorLeft` 처리, `State::on_mouse_button_input`).
  - Linux X11 커서 진입(XI2 Enter)이 보고한 좌표를 마지막 커서 위치로 기록한다. 업스트림은 진입 좌표를 `CursorMoved` 로 내면서도 떠나기 전 좌표를 마지막 위치로 남긴다. 그래서 포인터가 창을 떠났다가 들어온 뒤 떠나기 전 마지막 자리로 옮기면 같은 좌표의 이동으로 보고 `CursorMoved` 를 내지 않는다. 그러면 egui 가 다음 누름을 옛 위치로 만든다(명령 팔레트를 연 채 웹 화면을 누르면 팔레트 행이 눌렸다). 시험: `tests/x11_cursor_reentry.rs`.
  - Linux X11 `KeyEvent` 가 X 키 사건의 출처를 알린다. `KeyEventExtX11::x11_origin` 이 X keycode, `send_event`, `subwindow`, 원격 XIM 서버가 돌려준 사건인지(`im_returned`)를 담은 `X11KeyOrigin` 을 돌려준다. Wayland 는 `None` 이다. 원격 XIM 클라이언트는 서버가 돌려준 키를 큐에 되돌려 넣을 때 그 사본을 별도 목록에 적고, 큐에서 그 사건을 꺼낼 때 다른 처리보다 먼저 대조해 표시한다. 원격 XIM 객체가 없을 때는 열린 Xlib 입력기의 서버 binding 이 Local 이 아니면 모든 키를 서버가 돌려준 사건으로 표시한다. 업스트림에는 대응 API 가 없다.
  - Wayland 외부 xdg-activation 토큰으로 이미 있는 창을 활성화하는 `WindowExtWayland::activate_with_token`. 업스트림에는 대응 API 가 없다. Tasty 는 이 API 를 직접 호출한다(`crates/tasty-platform/src/window_activation.rs`). 그래서 `[patch.crates-io]` 를 걷으면 컴파일이 실패한다.
  - macOS 조합 취소 `WindowExtMacOS::discard_ime_preedit`. 앱이 조합 중인 글자를 이미 처리했을 때 OS 입력기에 남은 조합(marked text)을 버린다. 조합 중이 아니면 아무 일도 하지 않는다. 업스트림에는 대응 API 가 없다. Tasty 는 이 API 를 직접 호출한다(`src/view/main/keys/ime.rs` 의 `discard_native_preedit`). 그래서 `[patch.crates-io]` 를 걷으면 macOS 컴파일이 실패한다.
- **빌드 결합**: X11 프로토콜 처리는 선택 의존성 `xim-parser = 0.2.2`, `xim-ctext = 0.4.1`을 사용한다. 포크의 최소 Rust 버전은 1.82이며 본체의 고정 도구 체인 1.96.0이 이를 충족한다. Wayland·macOS·Windows 입력 구현은 이 프로토콜을 사용하지 않는다.
- **왜 `rev` 핀인가**: `branch =` 핀은 브랜치가 움직이면(force-push 포함) 빌드 입력이 조용히 바뀌어 재현성이 깨진다. 고정 commit(`rev`)에 핀해 빌드 입력을 동결한다. 포크 갱신이 필요하면 `rev` 를 의도적으로 갱신한다.
- **리스크**: 포크 레포가 사라지거나 commit 이 GC 되면 빌드 재현 불가. 핀한 커밋을 가리키는 `tasty/wayland-secret-ime-20261224` 브랜치를 보존한다. 앞 핀 커밋을 가리키는 `tasty-macos-first-hangul`·`tasty-macos-cmd-preedit`·`tasty/cursor-enter-20261128`·`tasty/win-leave-20261128`·`tasty/xim-bounded-20261024` 브랜치도 지우지 않는다. 이 커밋에 도달하는 참조를 모두 지우거나 force-push 하면 GC 대상이 된다. 포크 rev 를 바꿀 때는 새 커밋이 원격 브랜치에 push 된 뒤 바꾼다(그 전에는 새 clone 의 `--locked` 빌드가 fetch 에 실패한다). winit 0.30 업스트림 업그레이드는 포크가 따라가야 가능(wgpu/egui-winit 업글과 충돌 여지).

### 점검 / 전환 트리거

- 전환 조건: 아래가 모두 공식 crates.io 버전에 들어오면 `[patch.crates-io]` 항목을 제거한다.
  - PR #4478(한글 IME 트리거 키 수정)의 머지·릴리스.
  - macOS 에서 입력 소스를 바꾼 뒤 첫 글자를 조합하는 상류 수정.
  - macOS 에서 2벌식이 선택된 채 처음 활성화됐을 때 첫 자모를 조합하는 상류 수정.
  - macOS 에서 Cmd 키를 누른 동안 IME 처리를 건너뛰는 상류 수정.
  - X11 XIM 서버 종료·교체 시 동기 요청 보호와 fallback 이후 재연결을 제공하는 상류 수정. 전환할 때 [복구 계약](x11-ime-recovery.md)의 생존 확인·콜백 경계를 대조한다.
  - Wayland 에서 비밀 칸을 목적 `password` 없이 민감 정보 힌트만으로 알릴 수 있는 상류 수정이나 API. 또는 ibus-hangul·fcitx5(기본 설정)·GNOME Shell 이 목적 `password` 에서도 조합을 하게 되면 이 패치는 필요 없다.
  - 이미 있는 창을 외부 xdg-activation 토큰으로 활성화하는 상류 API. 들어오면 `window_activation.rs` 의 Wayland 호출을 그 API 로 바꾼다.
  - Windows 에서 `WM_MOUSELEAVE` 뒤 같은 좌표로 들어오는 이동도 `CursorMoved` 로 알리는 상류 수정.
  - Linux X11 에서 커서 진입 좌표를 마지막 커서 위치로 기록하는 상류 수정.
  - Linux X11 `KeyEvent` 의 X 키 출처 API(`KeyEventExtX11::x11_origin`: X keycode·`send_event`·`subwindow`·원격 XIM 반환 표시)를 제공하는 상류 수정. 없으면 `src/app/webview/webview_keys.rs` 의 확장 트레이트 호출이 컴파일되지 않는다.
  - macOS 에서 앱이 처리한 조합을 OS 입력기에서 버리는 상류 API. 들어오면 `src/view/main/keys/ime.rs` 의 `discard_native_preedit` 호출을 그 API 로 바꾼다.
  - `NSApplicationDelegate` 교체 수정의 상류 반영. 또는 Tasty 가 이 수정에 의존하지 않는지 확인한다(Tasty 는 위임자를 바꾸지 않고 winit 위임자 클래스에 메서드를 주입한다, `crates/tasty-platform/src/macos_delegate.rs`).
- PR #4478 상태와 외부 토큰 활성화 API·조합 취소 API 의 상류 진행을 주기적으로 확인한다(머지/클로즈/대체 PR 여부).
- **대비책**(포크 레포 소실 시): 해당 commit 을 조직 레포에 미러링하거나 `vendor/` 로 캐싱. 핀 고정으로 충분할 수 있으므로 레포 소실 징후가 보일 때만 착수(과투자 주의).

## `tiny_http` — 레포 사본 + 최소 패치 (공식 버전 전환 대기)

`Cargo.toml` 의 `[patch.crates-io]` 가 tiny_http 를 레포 안의 사본에 핀:

```toml
tiny_http = { path = "vendor/tiny_http" }
```

- **왜 사본인가**: 상류 0.12.0 의 `Content-Length` 리더는 요청을 파괴할 때 읽지 않은 body 를 끝까지 읽는다(drain). 웹훅 413 이 그 drain 없이 연결을 닫게 하는 공개 API(`Request::respond_and_close`)를 더한 최소 패치다. 결정·대안·재검토 조건은 [웹훅 (Inbound webhook listener)](../features/webhook/index.md), 사본 범위·패치 목록은 [`vendor/tiny_http/PATCHES.md`](../../vendor/tiny_http/PATCHES.md).
- **워크스페이스 멤버가 아니다**: 루트 `Cargo.toml` 의 `exclude` 에 있다 — 워크스페이스 lint·clippy·fmt·파일 SLOC 게이트가 상류 코드를 판정하지 않고, `crates/` 크레이트 수에도 안 들어간다.
- **리스크**: `cargo update` 가 이 의존을 올리지 않고 상류 수정도 자동으로 포함되지 않는다.
- **공식 플러그인도 이 사본을 쓴다**: 이 레포에서 이 사본을 링크하는 것은 본체뿐이다. 공식 agent-stream 플러그인의 SSE 서버는 공식 플러그인 레포 루트 `Cargo.toml` 의 `[patch.crates-io]` 가 이 레포의 커밋을 git 의존으로 가리켜 같은 사본으로 빌드한다. 패치를 바꾸면 그 커밋 고정도 함께 올려야 공식 플러그인에 반영된다.

### 점검 / 전환 트리거

- 전환 조건: 상류가 요청 단위로 잔여 body 를 읽지 않고 연결을 닫는 공개 API 를 릴리스 → 사본과 `[patch.crates-io]` 줄을 지우고 그 API 로 옮긴다. 옮긴 뒤 `src/webhook/tests/listener_body_tests.rs` 의 `raw_oversize_*` 시험 넷(413)과 `raw_blocked_source_is_closed_without_draining`(429)이 통과해야 한다 — 뒤의 것은 이름 패턴이 달라 `raw_oversize_*` 로 걸리지 않는다.
- RustSec 에 `tiny_http` 권고가 붙으면 사본에 수정을 옮기거나 상류 새 버전 위에 패치를 다시 얹는다.

<a id="epaint-포크-패치"></a>

## `epaint` — egui 포크의 패치 (글리프가 atlas보다 클 때 패닉)

`Cargo.toml` 의 `[patch.crates-io]` 가 epaint 를 egui 와 같은 포크 커밋에 핀:

```toml
epaint = { git = "https://github.com/tasty-terminal/egui-fix.git", rev = "544c8e3a52f1e845b716cfaa4409dfb8f5c57c96" }
```

- **왜 패치인가**: 상류 0.37.0 은 큰 글리프를 최대 65535×65535 픽셀로 먼저 그린 뒤 버리고, 버린 글자의 폭은 그대로 두어 같은 줄의 나머지를 창 밖으로 민다. 파일을 미리 판정해서는 막을 수 없다. 글자 크기와 배율에 달려 있고, 정상 글꼴도 해당된다(`NotoSansArabic-Bold`의 U+FDFD, 72pt, 배율 4). 패치는 포크의 `tasty/0.37.0-patches-20261225` 브랜치에 있다. 포크 커밋은 패치마다 하나이고 메시지와 주석에 `Tasty patch: not part of upstream` 표지가 있다.
- **포크가 담은 epaint 패치** (상류 0.37.0 `841a328ba2` 기준):
  - 큰 글리프 비우기. 그리기 전에 외곽선 크기를 재어 상류 상한 `MAX_GLYPH_SIZE`(1024px)를 넘는 글리프를 비우고, 폭을 1em 이하로 줄인다.
  - atlas 이미지 높이 상한. 상류는 행이 이미지 높이에 정확히 맞으면 이미지를 두 배로 늘리고 넘침 판정 한도도 함께 올라가, 이미지 높이가 GPU 텍스처 한도를 넘을 수 있다. `resize_to_min_height` 는 이미지 높이가 폭에 이르면 더 늘리지 않는다.
  - `MONO_LINE_SANS_FAMILY`. `tasty_ui_widgets::label_font` 가 ja·zh-Hans 에서 쓰는 family 다. 등록 없이 Proportional 체인을 쓰고, 모든 면을 첫 Monospace 글꼴의 ascent 와 행 높이로 놓으며, 그 Monospace 글꼴을 마지막 대체로 쓴다. 면은 다른 family 와 공유하므로 같은 글자가 atlas 에 한 번만 들어간다. 상류 epaint 로는 이 이름이 등록되지 않은 family 라 패닉한다. 상류의 `line_height` 와 `FontTweak::y_offset` 으로는 baseline 이 맞지 않는다(크기·배율 60가지 중 59가지가 최대 0.687px 어긋난다).
  - 글꼴별 글자 범위 제외(`FontTweak::skip_chars`). 정본(tasty-page `vendor/RULES.md` 8절 "CJK ranges")은 ja·zh-Hans 에서 UI 면 D2Coding 이 한자·가나·CJK 구두점·전각 형태를 그리지 않게 한다. 상류 egui 는 체인의 첫 글꼴이 그 글자를 가지면 쓰고, 글꼴별로 글자를 거르는 설정이 없다. 패치는 `FontTweak` 에 `&'static` 범위 조각 칸 `skip_chars`(기본 빈 조각, `serde` 에서는 건너뜀)를 더해 그 글자를 체인의 다음 글꼴로 넘긴다. `MONO_LINE_SANS_FAMILY` 의 마지막 대체는 체인 첫 글꼴의 범위를 그리지 않는다. 범위 표는 포크에 없고 Tasty 가 정본 범위를 넘긴다.
  - 0.31 의 글자 배치(`TextOptions::legacy_layout`, 기본 꺼짐). 0.37 은 글자 사이 자리를 픽셀로 반올림하지 않고, 글꼴 크기를 em 기준으로 그대로 쓰며, 커닝·합자·문맥 대체를 적용한다. 그러면 11px 고정폭 한 칸이 6px 에서 5.5px 로 줄고 D2Coding 의 `->`·`!=` 가 합자로 바뀐다. 이 값을 켜면 글자마다 자리를 픽셀로 반올림하고, 글꼴 높이가 정수 픽셀이 되는 크기로 그리며, 그 기능들을 끈다. 어느 글꼴에도 없는 글자는 첫 글꼴의 `.notdef` 대신 `◻`(U+25FB, 이 글자도 없으면 `?`)로 그려 폭도 이전과 같다. `glyph_width` 도 이전처럼 그 배율에서 배치한 전진 폭을 돌려준다. Tasty 는 `tasty_egui_theme::keep_defaults` 에서 켠다. 상류에는 이를 정하는 공개 설정이 없다. 0.31 과 다르게 남는 것은 글리프 픽셀, 가운데·오른쪽 정렬한 행 상자의 0.5px 이하 자리, 글자 사이를 벌린 여러 줄 글의 둘째 줄부터 첫 글자 앞 간격이다. 줄바꿈은 상류를 따라 전각 문장부호(`，`·`？`·`）` 등)로 줄을 시작하지 않는다(0.31 은 시작할 수 있었다).
  - 패치가 바꾸지 않는 것: 허용 크기 안의 글리프가 atlas 를 넘치게 하면 상류와 같이 앞선 글리프 자리를 덮어쓰고 다음 프레임에 atlas 를 다시 만든다. egui-mesh 채널의 와이어 형식에 닿지 않는다.
- **적용 범위**: `[patch.crates-io]` 는 이 workspace 의 빌드에만 적용된다. `tasty-official-plugins` 레포는 자기 workspace 로 빌드하며, 그 레포 루트 `Cargo.toml`의 `[patch.crates-io]`가 epaint 와 egui 를 같은 포크 rev 로 받는다. 플러그인 릴리스가 빌드에 쓴 epaint 와 이 workspace 의 포크가 같은 트리인지는 릴리스 때 해석기가 후보마다 본다([계약 호환 가드](plugin-packaging.md#계약-호환-가드)).
- **시험**: `crates/tasty-egui-theme/tests/it/oversized_glyphs.rs` 가 앞의 두 패치를, `crates/tasty-ui-widgets/src/drawing/label_font.rs` 의 시험이 `MONO_LINE_SANS_FAMILY` 의 행 높이·baseline·글자 폭을 잰다. 포크 저장소에도 epaint 패치마다 시험이 있다(포크에서 `cargo test -p epaint --lib`).
- **egui 를 올릴 때**: 포크 브랜치에서 이 패치들을 새 판 위로 옮긴다. `Cargo.lock` 의 epaint 판이 포크와 어긋나면 `[patch]` 가 쓰이지 않으므로 위 시험을 같이 돌린다. 포크 rev 를 바꾸면 `epaint_fork` 의 계약 행도 바꾼다.
- **빌드 입력 대조**: 계약 행은 포크 루트 `Cargo.toml` 의 blob 도 고정한다. epaint 의 매니페스트가 버전 요구와 feature 를 여기서 물려받기 때문이다. 루트 매니페스트가 바뀐 rev 로 옮길 때는 물려받은 의존 선언·버전 요구·feature 가 달라졌는지 본 뒤 값을 바꾼다.
- **패치를 걷는 조건**: 상류 epaint 가 큰 글리프를 그리기 전에 거르고 폭을 줄이며, 이미지 높이가 GPU 텍스처 한도를 넘지 않고, 라벨 family 를 옮길 곳과 글꼴별 글자 범위를 거르는 공개 설정이 있을 때다. 걷는 순서와 계약 조건은 아래 egui 절 "점검 / 전환 트리거".
- **상류와의 차이를 재는 방법**: 포크에서 `git diff 841a328ba2 544c8e3a52 -- crates/epaint` 로 본다.

### 남는 한계

- **글자 깨짐**: 허용 크기 안의 큰 글리프가 atlas 를 넘치게 하면 상류대로 앞선 글리프 자리를 덮어쓰고, 다음 프레임에 atlas 를 다시 만든다. 그동안 화면의 다른 글자 일부가 깨져 보인다. 패치 전 바이너리에서도 정상 글꼴 250pt, 배율 2 로 같은 화면을 확인했다. 입력란 상한 72pt 에서 정상 글꼴(D2Coding, 배율 4)은 넘침 경고가 없었다.
- **1024px 초과 글리프**: 폭이나 높이가 1024px 를 넘는 글리프는 항상 빈다. 상류의 상한이다.
- **이미지 높이 상한**: atlas 이미지 높이는 폭(앱은 2048)에서 멈춘다. 상류는 행이 이미지 높이에 정확히 맞으면 이미지를 늘리므로, 판정을 통과한 크기만으로 8192 를 넘겨 wgpu 업로드에서 패닉한다(`Dimension Y value 16384 exceeds the limit of 8192`). 앱의 wgpu 한도는 8192 다. 상한의 대가로 행이 2048 에 정확히 맞으면 다음 행에서 넘친다.
  - 글리프 단계 비교: `D2Coding`, `NotoSansCJK-Regular`, `NotoSerifCJK-Regular`, `NotoNastaliqUrdu-Bold`, `NotoSansArabic-Bold` 에 ASCII 와 한글 11172자, 한자 20902자, 아랍 문자를 한 atlas 에 차례로 넣었다(10~72pt 2pt 간격, 배율 1·1.25·1.5·2·3·4, 2880칸). 상한을 뺀 사본과 2840칸은 atlas 픽셀까지 같다. 40칸이 다르고, 모두 상한 없는 쪽 이미지가 2048 을 넘어 커진 칸이다. 그 칸에서는 처음 넘치는 시점이 앞당겨진다. 예: `NotoSansCJK-Regular` 한글 14pt 배율 2 는 6144자 근처, 72pt 배율 2 는 320자 근처(64자 단위 측정). 상한 없는 쪽이 얼마나 더 버티는지는 칸마다 재지 않았다. 40칸 중 3칸(`NotoSerifCJK-Regular` 한자, 20pt 배율 4, 40pt 배율 2, 64pt 배율 1.25)은 상한 없는 쪽 높이가 16384 까지 커진다. 즉 상류에서는 수열에 맞춰 만든 글꼴이 아니어도 서로 다른 글자가 많으면 한도를 넘는다. 이 입력의 앱 실행은 재지 않았다.
  - 넘침 시점: 이 2880칸 중 1249칸이 넘치고, 처음 넘치는 시점은 128자(64pt 배율 4)에서 20032자(16pt 배율 2) 사이다.
  - 앱 비교: 설정 미리보기와 일반 화면을 상한을 뺀 빌드와 픽셀로 비교했다. D2Coding 14pt 배율 1·2, NotoSansCJK 14pt 배율 1·2, NotoSansCJK 72pt 배율 2, 언어팩 글꼴 NotoSansCJK 배율 1, 한국어·일본어 UI 배율 1·2 의 10칸, 창 2개씩 20쌍이 모두 차이 0 이고 넘침 경고도 0 이다. 같은 빌드를 두 번 찍은 노이즈 바닥도 0 이다. 서로 다른 글리프를 수천 개 그리는 egui 화면은 앱에서 재지 않았다.
  - 패닉 입력(폭 2048, 높이 341~1024 글리프 9개): 적용, 설정 열기, 다시 그림, 재시작, 재시작 후 설정 열기, 다시 그림의 6칸 모두 패닉과 크래시 보고가 없다. 넘침이 계속되므로 큰 글리프가 화면을 덮고 다른 글자 일부가 깨진다.
- **경고 로그**: 본체는 빈 글리프마다 경고 한 줄을 남긴다. atlas 를 다시 만들면 글리프 캐시가 함께 버려지므로 넘침이 계속되는 입력에서는 다시 그릴 때마다 반복된다. 경고는 epaint 가 `log` 로 남긴다. epaint 0.37 에서 `log` 는 feature 가 아니라 필수 의존이므로, `Justfile` 이 `-p` 로 빌드하는 번들 플러그인과 `--workspace` 빌드가 다르지 않다.
- **확인 범위**: Linux 에서 설정 창과 언어팩 경로를 실제 실행으로 확인했다. Windows·macOS 실행과 플러그인 프로세스의 실제 실행, atlas 폭 8192·16384 의 임의 순서 시험, 넘침이 계속될 때의 재업로드 비용은 재지 않았다.

## `vtparse` — 레포 사본 + 상태 조회 패치 (attach 효과 소유자의 시퀀스 끝 판정)

`Cargo.toml` 의 `[patch.crates-io]` 가 vtparse 를 레포 안의 사본에 핀:

```toml
vtparse = { path = "vendor/vtparse" }
```

- **왜 사본인가**: 상류 0.6.2 는 파서 상태를 `is_ground()` 로만 알리고, CSI·DCS 머리·SOS/PM 을 ESC 나 C1 도입자로 떠날 때 콜백이 없다. attach 효과 소유자가 떠난 뒤 그가 시작한 시퀀스가 끝나는 바이트를 찾으려면 바이트마다 상태를 읽어야 한다(`effects_held_prefix`, `crates/tasty-terminal/src/attach_stream.rs`). 상태를 읽는 함수 하나를 더한 패치다. 사본 범위와 패치 내용은 [`vendor/vtparse/PATCHES.md`](../../vendor/vtparse/PATCHES.md).
- **워크스페이스 멤버가 아니다**: 루트 `Cargo.toml` 의 `exclude` 에 있다 — 워크스페이스 lint·clippy·fmt·파일 SLOC 게이트가 상류 코드를 판정하지 않는다. 사본의 시험은 루트에서 `cargo test -p vtparse` 로 돌지 않는다(방법은 PATCHES.md).
- **적용 범위**: 이 workspace 에서 vtparse 를 직접 의존하는 루트 `tasty`(gui 기능), `tasty-terminal`, termwiz 가 이 사본으로 빌드된다. 패치는 조회만 더하므로 파싱 동작은 상류와 같다. `tasty-official-plugins` 레포는 vtparse 를 쓰지 않는다.
- **리스크**: `[patch]` 의 경로 사본은 0.6.2 후보를 하나 더할 뿐이다. 의존 쪽 요구 `"0.6.2"` 는 0.6.3 같은 호환 판도 허용하므로, 그런 판이 레지스트리에 나오면 `cargo update` 만으로 레지스트리 판이 골라지고 패치가 빠진다(cargo 는 `Patch ... was not used in the crate graph` 경고를 낸다). 레지스트리 판에는 상태 조회가 없어 빌드가 깨진다. 그때는 사본을 그 판으로 옮기거나 `cargo update -p vtparse --precise 0.6.2` 로 `Cargo.lock` 판을 고정한다. termwiz 를 올려 vtparse 판이 바뀔 때도 사본을 그 판으로 옮긴다. 상류 수정은 자동으로 들어오지 않는다.
- **확인**: `cargo tree -i vtparse` 의 첫 줄이 `vendor/vtparse` 경로를 출처로 보여야 한다.

### 점검 / 전환 트리거

- 걷는 조건은 [`vendor/vtparse/PATCHES.md`](../../vendor/vtparse/PATCHES.md) "걷는 조건"을 따른다.
- RustSec 에 `vtparse` 권고가 붙으면 사본에 수정을 옮기거나 상류 새 버전 위에 패치를 다시 얹는다.

## `egui` — 포크 핀 (modal 하한, 레이어 순서, 스크롤 위치, 0.31 의 입력과 모양, PRIMARY 선택)

`Cargo.toml` 의 `[patch.crates-io]` 가 egui 를 포크 `tasty-terminal/egui-fix` 의 `tasty/0.37.0-patches-20261225` 브랜치에 공개된 커밋에 핀:

```toml
egui = { git = "https://github.com/tasty-terminal/egui-fix.git", rev = "544c8e3a52f1e845b716cfaa4409dfb8f5c57c96" }
```

- **포크가 담은 패치**: 상류 egui 0.37.0(`841a328ba2`) 위에 egui·egui-winit·epaint 커밋과 그 시험을 얹었다. epaint 커밋은 [위 epaint 절](#epaint-포크-패치)이다.
  - `Memory::sync_top_modal_layer(Option<LayerId>)`. egui 가 한 패스 동안 읽는 modal 하한은 지난 패스 끝에 등록된 값이고, 상류에는 이를 바꾸는 공개 API 가 없다. 그래서 패스 사이(그리기 밖의 명령, `close_orphans`)에 닫힌 창 전체 덮개의 하한이 다음 패스의 첫 Tab 을 막는다. Tasty 는 패스 첫머리 `PopupManager::release_closed_focus`(`src/adapters/ui/popup/key_input/focus.rs`)에서 그 하한을 그 패스의 창 덮개 후보(host·plugin, 무대 화면은 없음) 가운데 z 최대 덮개의 덮음 막이로 다시 정하고, 후보가 비면 하한을 비운다. 그래서 덮개가 닫히거나 접히거나 범위가 숨거나 무대로 바뀌어 후보에서 빠지면 그 패스부터 남은 후보로 하한을 다시 정한다. 빠진 것이 아래 덮개면 하한은 그대로이고, 위 덮개가 빠지면 남은 맨 위 덮개로 바뀌며, 남은 후보가 없으면 비운다(판정은 그 함수 주석). Tasty 가 이 API 를 직접 호출하므로 `[patch.crates-io]` 를 걷으면 컴파일이 실패한다.
  - `Areas::place_above(layer, below)`. 레이어를 같은 `Order` 의 다른 레이어 바로 위로 옮기고, 그 패스의 층 비교(`compare_order`, modal 하한과 입력 허용 판정)에 바로 적용한다. 상류 egui 는 직전 패스에 보이지 않던 Area 와 눌린 Area 를 패스 끝에 맨 위로 올리고 함께 올린 레이어끼리는 기존 순서를 지키며, 이미 순서에 있는 레이어를 다른 레이어 바로 위로 옮기는 공개 API 가 없다. 그래서 막이를 처음 그린 패스(열기·펼치기)와 egui 가 막이만 올린 패스(막이만 다시 보이거나 막이만 눌림) 끝에는 막이가 그 덮개 본체 위에 서고, 펼친 패스에 처음 그린 창 레이어가 본체와 막이 사이에 낄 수 있다. 덮개 레이어를 함께 올린 누름 패스는 본체가 막이 위에 남는다. Tasty 는 `release_closed_focus` 에서 하한을 다시 정하기 전에, 후보마다 본체를 막이 바로 위로, 그다음 host 덮개의 등록 자식을 지금 순서대로 바로 앞에 옮긴 레이어 위로 옮긴다(`place_above_block`). 그래서 하한은 늘 막이이고, 덮개 자신은 막이 위, 그 패스에 본체와 막이 사이에 낀 창 레이어는 막이 아래다. 덮개가 이미 열려 있는 동안 처음 뜬 창 Area 는 egui 가 그 패스 끝에 맨 위로 올려 막이 위에 서고, `place_above_block` 은 그 레이어를 내리지 않는다. API 는 막이를 옮기지 않고 덮개 쪽 레이어(본체와 자식)를 막이 위로 옮기는 `Areas::place_above` 다.
  - `scroll_area::State::set_offset(Vec2)`. 0.37 은 스크롤 위치 칸을 비공개로 바꾸고 쓰는 방법을 두지 않았다. Tasty 는 가로 사이드바 트랙, 가로 탭의 화살표, 탐색기의 끌기 스크롤에서 위치를 정한다.
  - 새 `Area` 의 포인터 판정. 0.37 은 크기를 재는 첫 패스의 Area 를 포인터가 통과하게 해서, 덮개나 팝업이 뜬 직후의 클릭이 그 뒤의 위젯에 간다. 패치는 0.31 처럼 첫 패스부터 Area 가 포인터를 받게 한다. `Area::sizing_pass(true)` 로 크기를 다시 재는 패스는 상류를 따른다.
  - `TextEdit` 의 누름과 키 순서. 0.37 은 키를 먼저 처리하고 누름을 나중에 처리해서, 누름과 같은 패스에 들어온 글자가 누른 자리에 들어가지 않는다. 패치는 0.31 처럼 누름을 먼저 처리한다. 글자를 넣거나 지운 패스에 바로 글자와 힌트를 바꿔 그리고, 힌트 글이 스스로 정한 색도 지킨다.
  - 위젯 모양. 테두리를 준 `Button` 의 크기가 테두리만큼 늘지 않고, `Checkbox` 상자가 가리킬 때 넓어지며, 스크롤바가 Tab 포커스를 받고, 작은 `Spinner` 를 점 20개로 그린다. `Visuals::fade_towards_background`(기본 꺼짐)를 켜면 끈 위젯과 약한 글자가 투명해지지 않고 배경색 쪽으로 흐려진다. Tasty 는 `keep_visuals` 에서 켠다.
  - 포커스 규칙. 0.37 은 수식 키를 누른 Tab·방향키·Esc 로 포커스를 옮기거나 놓지 않으며, `Response::lost_focus` 를 포커스를 잃은 다음 패스까지 두 번 알린다. 패치는 0.31 의 규칙을 지킨다. 한 번만 알리지 않으면 포커스를 잃을 때 값을 확정하는 칸(설정의 숫자 칸 등)이 두 번 확정한다. `Area` 와 스크롤 영역의 배경에 Tab 이 서지 않는 것은 상류를 따른다.
  - 입력을 받지 않는 `Area` 안의 hover. 0.37 은 `interactable(false)` 인 Area 를 적중 검사에서 모두 빼서 그 안 위젯이 hover 를 알리지 않는다. 응답 대기 칩과 도구 모음 미리보기처럼 이런 Area 에서 툴팁을 띄우는 화면이 있어 0.31 처럼 hover 를 알린다. 툴팁 층만 포인터를 통과시킨다.
  - 그림 자리. 0.37 의 `Image::paint_at` 은 받은 사각형을 픽셀로 반올림한 뒤 텍스처 크기를 고른다. 0.31 처럼 받은 사각형을 그대로 쓴다.
  - 선택한 글자의 색과 컨테이너 툴팁. 0.37 은 선택한 글자를 `selection.stroke` 색으로 칠하고, 컨테이너가 자식 위에서도 툴팁을 띄운다. 패치는 선택한 글자의 색을 두고, 컨테이너 툴팁을 띄우지 않는다. 단어 경계는 상류를 따른다. 단어 끝을 유니코드 규칙과 `.` 으로 정해 한글 등 ASCII 가 아닌 글자도 단어 단위로 고른다(0.31 은 ASCII 글자·숫자·밑줄의 연속만 단어로 봤다).
  - egui-winit `State::set_primary_selection(bool)`. 0.37 은 가운데 버튼을 누르면 창 스레드에서 PRIMARY 선택을 읽는다. X11 에서는 선택을 가진 앱의 응답을 최대 4초 기다리므로 화면이 멈출 수 있고, 끄는 설정이 없다. Tasty 는 창을 만들 때 끈다.
- **같은 워크스페이스 crate**: 포크의 egui·epaint·egui-winit 은 서로와 emath·ecolor·epaint_default_fonts 를 포크 워크스페이스 경로로 가리킨다. 셋은 `[patch.crates-io]` 가 같은 포크 rev 로 돌리므로 egui-wgpu 가 쓰는 것과 한 벌이다(같은 출처로 다시 patch 하면 Cargo 가 거절한다). emath·ecolor·epaint_default_fonts 는 `Cargo.toml` 의 `[patch."https://github.com/tasty-terminal/egui-fix.git"]` 가 crates.io 판으로 돌려 한 벌만 남긴다.
- **적용 범위**: `tasty-official-plugins` 는 이 API 를 쓰지 않지만 포크 epaint 와 함께 컴파일되도록 egui 도 같은 포크 rev 로 받는다. 패치는 epaint wire 형식을 바꾸지 않는다([egui 버전 호환](#egui-버전-호환)).
- **왜 `rev` 핀인가**: winit 항목과 같다. 고정 commit 에 핀해 빌드 입력을 동결하고, 갱신이 필요하면 `rev` 를 의도적으로 바꾼다.
- **리스크**: 핀한 커밋을 가리키는 `tasty/0.37.0-patches-20261225` 브랜치를 보존한다(앞선 릴리스가 쓴 `tasty/cjk-font-range-20261210` 등 이전 핀의 브랜치도 그대로 둔다). 포크 rev 를 바꿀 때는 새 커밋이 원격 브랜치에 push 된 뒤 바꾼다(그 전에는 새 clone 의 `--locked` 빌드가 fetch 에 실패한다). egui 를 올릴 때는 이 패치들을 새 버전 위로 옮긴다.

### 점검 / 전환 트리거

- 전환 조건: 상류 egui 에 아래 네 포크 API 가 하는 일을 하는 공개 API(또는 동작)가 모두 들어오고, 0.31 의 입력과 모양을 지키는 나머지 패치가 필요 없어지면 egui 핀을 걷는다. 하나는 그 패스가 읽는 modal 하한을 패스 첫머리에 바꾸는 것이다. 새로 연 덮개의 막이로 하한을 올리고, 덮개가 닫히거나 접히거나 범위가 숨으면 남은 덮개의 막이로 바꾸거나 비우고, 무대 화면에서는 비워야 한다. 닫힌 modal 의 하한만 풀어 주는 API 로는 모자란다. 다른 하나는 이미 순서에 있는 레이어를 다른 레이어 바로 위로 옮기고 그 패스의 입력 판정에 바로 적용하는 것이다. 패스 끝에만 순서를 바꾸는 API 로는 모자란다. 나머지 둘은 스크롤 위치를 쓰는 것과 egui-winit 의 PRIMARY 읽기를 끄는 것이다. 앞의 두 API 를 바꿀 자리는 `release_closed_focus` 안의 `sync_top_modal_layer` 호출 하나와 `place_above_block` 안의 `place_above` 호출 하나이고, 그 함수가 함께 하는 포커스 해제와 후보 기록은 그대로 둔다. 무엇을 걷는지는 epaint 패치가 어디 있느냐에 따른다.
  - egui 쪽 API 만 상류에 오면 `[patch.crates-io]` 의 egui·egui-winit 항목만 걷는다. epaint 는 계속 포크에서 받으므로 포크 URL patch 절의 공통 crate 정렬은 남긴다. 채택할 상류 egui 와 남길 포크 epaint 가 한 호환 버전 그래프로 풀려야 한다.
  - epaint 패치만 상류에 오고 egui 핀이 남으면 `[patch.crates-io]` 의 epaint 항목을 걷고, 포크 URL patch 절에 epaint 를 레지스트리 판으로 돌리는 줄을 넣는다(emath·ecolor·epaint_default_fonts 줄은 그대로). 포크 egui 가 workspace 경로로 요구하는 epaint `0.37.0` 과 호환되는 레지스트리 판이어야 하므로, 패치가 더 새 minor 에서 처음 상류에 오면 핀을 걷는 것만으로는 그 판을 고를 수 없다.
  - 모두 상류에 오면 세 항목과 포크 URL patch 절을 지운다.
  - epaint 를 레지스트리 판으로 바꾸는 두 경우는 공식 플러그인 계약 (e)축의 계약 행이 거절한다. 맞는 공식 플러그인 릴리스를 내고 (e)축 검사를 새 출처에 맞게 고치는 것도 걷는 조건이다([계약 호환 가드](plugin-packaging.md#계약-호환-가드)).
- 상류 API 가 없으면 egui 를 올릴 때 이 패치들을 새 버전으로 옮긴다. 옮긴 뒤 `the_first_tab_after_closing_the_chooser_with_a_focused_crumb_moves_in_the_window`·`the_first_tab_after_closing_the_chooser_with_a_crumb_reached_by_shift_tab_moves_in_the_window`(`src/view/settings/ui/tests/file_chooser_popup_tests.rs`)와 `a_cover_opened_with_the_close_floors_the_pass_on_the_top_candidate`·`a_cover_opened_with_the_only_close_floors_its_first_pass`(`src/adapters/ui/popup/key_input/tests/cover_floor_tests.rs`)와 `src/plugin_bridge/popup_render/tests/cover_floor_tests.rs` 를 돌린다. `a_window_area_first_drawn_on_the_expanded_pass_is_blocked_on_the_next_pass`(plugin 시험)와 `a_window_area_first_drawn_on_the_host_expand_pass_is_blocked_on_the_next_pass`(`src/adapters/ui/popup/key_input/tests/cover_floor_tests.rs`)가 `place_above` 를 잰다.

<a id="은퇴-egui_commonmark--egui-버전-lockstep"></a>

## egui 버전 호환

markdown 본문은 WebView로 그리지만 대용량 파일·파일 열기 확인 팝업은 egui-mesh를 쓴다.
따라서 다른 mesh plugin과 같이 host·plugin의 epaint wire 호환을 확인해야 한다.
기준은 [egui-mesh 채널](egui-mesh-channel.md)을 따른다.
