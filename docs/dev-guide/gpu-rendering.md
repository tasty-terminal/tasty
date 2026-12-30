# GPU 렌더링 구조

터미널은 wgpu 커스텀 셰이더 파이프라인으로 그린다 — egui UI 와 별도로, 각 셀의 배경 + 글리프를 GPU 인스턴스 렌더링한다. 핵심 렌더러는 `crates/tasty-cell-renderer/src/renderer.rs`의 `CellRenderer`.

## 터미널 내용과 사용자 viewport

`TerminalViewport`는 표시면 소비자가 소유하는 읽기 위치다. `Terminal`과
`TerminalState`는 사용자 offset을 저장하지 않는다. 터미널은 history의 content epoch,
보존된 첫 행의 좌표와 내용 revision을 제공한다. 출력과 앞쪽 trim이 일어나도 살아 있는
행의 좌표는 유지되고, ED3·새 terminal·1049 alternate clear는 이전 좌표를 무효화한다.

`Terminal::with_view(&viewport, |view| ...)`는 parser가 사용하는 기존 mutex를 한 번
잠그고 앵커·치수·행·모드를 같은 내용 cut으로 제공한다. 좌표를 먼저 얻고 별도 terminal
호출로 행을 읽으면 이 보장이 없으므로, 렌더·hit-test·추출은 `TerminalReadView`를 사용한다.
`with_content`는 사용자 선택 없는 live 읽기다. PTY 크기와 VT 응답 경로는 이 viewport와
독립적이다. alternate screen은 live를 표시하며 primary 앵커는 복귀할 때까지 보존한다.
대체 화면의 행 좌표는 기본 화면 history 길이와 무관한 0-origin이다. UI 검색도 대체
grid만 대상으로 하고 공개 content 검색과 IPC whole-buffer 읽기는 별도 계약으로 유지한다.
화면에 필요한 history 행만 읽으며 memory 행은 borrow하고 disk 행만 개별 로드한다.
IME 조합 보정은 dirty View 프레임에서 후보창 위치와 GPU 제출 전에 수행한다. 특정
PTY wake 종류에 의존하지 않아 global wake·직접 parser 주입·attach 출력에도 적용된다.

## 분할선 미리보기와 확정 구조

드래그 중 비율은 `MainViewState.layout_previews`에 있고 Core의 pane/surface tree를 바꾸지 않는다. renderer·divider hit-test·선택 위치·WebView bounds·이동 대상 표시와 PTY 크기 계산은 같은 View geometry를 읽는다. geometry 계산은 기존 leaf 객체를 빌리며 kind·Terminal·Pty를 복제하지 않는다. 기존 grid resize→tap→OS throttle 순서는 명시 surface 크기를 받은 실행 경계에서 유지한다.

로컬 드래그는 시작 시 live projection의 revision과 workspace/tab ID·split path·leaf ID 목록을 고정한다. 마지막 비율을 확정 명령으로 제출한 뒤에도 미리보기를 유지하며, 거절되거나 대상이 사라지면 해당 미리보기를 해제한다. 같은 leaf 배치로 split이 다시 만들어져도 이전 revision의 명령은 적용하지 않는다. 크롬 위 release와 무대 진입은 마지막 유효 비율로 제스처를 끝낸다.

mirror 비율은 서버 구조를 바꾸지 않는 로컬 표시 override다. 완료된 비율은 다음 delta·재연결로 mirror projection token이 바뀔 때까지 유지한다. 새 드래그가 취소되어도 앞서 완료한 override는 남는다. 로컬 구조 journal과 원격 전송 connection epoch의 원본이 아니다.

## 프레임 흐름

창 배율이 바뀌면 크기 변경 이벤트와 재그리기 경로 모두 새 배율의 터미널 글꼴을 먼저 적용한다. 직전에 측정한 탭 표시줄의 논리 높이도 새 배율로 환산한다. 기본 격자와 PTY는 갱신된 셀 크기로 계산한다. 고정 크기 글꼴은 적용할 값이 같으면 다시 만들지 않는다.

1. **Clear pass** — 배경색으로 클리어
2. **Terminal pass** — 아래 4단계 accumulator 로 모든 터미널을 한 번에
3. **egui-mesh pass** — plugin 이 자기 프로세스에서 tessellate 한 mesh 를 surface 영역에 합성 (host chrome 아래 layer). 채널 상세는 [egui-mesh-channel](egui-mesh-channel.md)
4. **egui pass** — 사이드바·탭바·팝업 등 UI 오버레이
5. **WebView 오버레이 pass** — 그림 위치가 오버레이 창이고 그 창이 있을 때만 돈다(아래 절). 그림 위치가 주 표면이면 이 pass 없이 주 표면 present 뒤에 준비 기록을 남긴다
6. **텍스처 해제** — 이번 프레임에 풀 egui 텍스처는 4·5가 모두 끝난 뒤 해제한다(`free_egui_textures`)

키를 받는 페이지 위의 [토스트](../design/systems/toast.md)는 주 표면에 그린다. macOS에서는 새로 드러나는 부분이 있을 때만 present 뒤의 Metal 큐 제출 완료를 기다린다. Windows에서는 메인 창이 자식 창 뒤쪽까지 그린다. 두 경우 모두 같은 프레임에 이어지는 WebView 동기화에서 카드 영역을 잘라낸다.

## WebView 오버레이 pass

native WebView 위에 egui 대상 팝업을 합성할 때의 두 번째 pass다. 모드·대상·backend 계약은 [WebView §egui 오버레이와 native WebView](../design/systems/webview.md#egui-오버레이와-native-webview)에 있다.

- **복제 시점**: 직전 동기화의 모드가 숨김이 아니고 그림 위치가 오버레이 창이며 그 창이 있을 때, `run_egui_frame`의 closure 끝(`end_pass` 전)에 대상 레이어의 shape를 복제해 그 모드·그림 위치·페이지(`planned_pages`)의 paint job을 만든다(`state::webview_overlay::prepare_paint_job`, `gpu/overlay_paint.rs`). 그림 위치가 주 표면이면 복제 없이 shape 없는 job만 만든다. `end_pass`가 레이어를 비우기 때문이다. 주 표면에는 원래대로 모두 그리므로 `ui.screenshot` 결과는 바뀌지 않는다.
- **순서**: 메인 창이 인스턴스 순번으로 정렬한 egui 레이어를 뒤에서 앞으로 그린다. `render_egui_pass_and_mesh_popups`는 셸의 본문 표시를 만날 때 그 플러그인의 mesh를 합성한다. 팝업에 등록된 드롭다운은 소유 셸 바로 위에 놓여 더 높은 팝업에 가려진다.
- **출력 영역**: shape의 clip과 페이지 사각형을 교차한다. `render_popup_body`는 본문 표시가 전달한 clip을 플러그인의 primitive에도 적용한다.
- **좌표·크기**: 오버레이 surface는 주 창 클라이언트 영역과 원점·물리 크기가 같아야 한다. egui pass와 mesh pass 모두 오버레이 surface 크기로 그린다. 크기가 주 surface와 다르면 그 프레임을 그리지 않고 오버레이 실패로 기록한다.
- **준비 기록**: shape가 없어도 투명으로 지운 프레임을 올린다. 보이는 오버레이 창 present가 끝나면 그 모드·그림 위치·페이지·표면 크기를 `OverlayFrame::painted`에 남긴다(`record_present`). 주 표면 job은 렌더가 오버레이 pass 전에 꺼내 주 표면 present 뒤에 같은 방식으로 남긴다. job을 만든 뒤 표면 크기가 바뀌었으면 남기지 않는다. 같은 프레임의 WebView 동기화는 이 기록이 현재 모드·그림 위치·페이지·표면 크기와 같을 때만 대상 팝업 아래 페이지를 드러낸다.
- **텍스처**: 오버레이 pass는 텍스처를 갱신하지 않고 주 pass가 올린 것을 쓴다. 해제는 두 pass 뒤다.
- **실패**: Linux·macOS에서 오버레이 surface를 잃으면 한 번 다시 설정한다. 그래도 얻지 못하면 surface와 host를 함께 버리고 오버레이 실패로 기록한다. 같은 프레임의 WebView 동기화가 그 기록을 읽어 숨김으로 돌아간다.
- **조건**: 오버레이 창(`GpuState::overlay_surface`, `gpu/overlay_surface.rs`)은 WebView 동기화 뒤 창 단위 host 훅이 붙인다([WebView §창 단위 오버레이 host](../design/systems/webview.md#창-단위-오버레이-host)). Linux와 Windows의 투명 모드는 이 host와 오버레이 pass를 사용한다. macOS는 debug 강제 투명 모드에서만 host를 쓰며, 기본 불투명 모드와 Windows 불투명 모드는 주 표면에 그린다. host를 숨겨 두었으면 그리지 않고 기록도 남기지 않는다. 숨긴 채 준비 중인 host에 그린 그림은 페이지를 드러내는 기록(`painted`)이 아니라 host를 보일 기록(`prepared`)으로 남긴다. 창의 텍스처 형식은 주 surface와 같아야 한다. 같은 egui renderer로 그리기 때문이다.
- **크기**: `GpuState::resize`가 주 surface와 같은 크기로 오버레이 surface를 다시 설정한다. 배율 변경도 resize를 거친다.
- **Windows 비트맵**: `gpu/overlay_bitmap.rs`에서 첫 오버레이 pass에 주 표면과 같은 형식의 텍스처와 256바이트 단위로 행을 맞춘 읽기 버퍼를 만들고 크기가 바뀔 때까지 재사용한다. 그릴 때마다 전체 창을 GPU에서 읽는다. BGRA8은 그대로 복사하고 RGBA8은 빨강과 파랑을 바꾼다. 4K에서는 텍스처·읽기 버퍼·DIB가 각각 약 32 MiB를 차지한다. 제출 후 매핑 대기는 250ms를 한도로 둔다. 읽기나 표시가 실패하면 host를 버리고 이번 팝업 구간은 주 표면의 불투명 표시로 전환한다.

## 렌더는 이벤트 루프 스레드에서 돈다 (제약)

winit 콜백과 GPU 렌더는 창 스레드에서 실행한다. 장치 초기화, surface 획득·재설정, 폰트·메시 업로드, 캡처와 present를 기다리는 동안 세션 스레드가 같은 인스턴스의 TCP 요청, 구조 저널과 PTY 출력을 처리한다. 창들은 device와 queue를 나눠 쓰므로 장치 초기화는 쓸 수 있는 device가 없을 때만 한다([윈도우 간 GPU·통신](../architecture/multi-window.md#윈도우-간-gpu통신)). 창에서 픽셀을 읽는 요청은 창이 돌아올 때 응답한다. 이때 다른 연결에서 탭을 만들거나 셸에 입력할 수 있다.

GPU 호출이 반환하지 않으면 해당 창의 키·마우스 입력과 그리기가 멎는다. panic을 일으키지 않은 정지는 crash 보고서를 남기지 않는다. [메인 창과 세션의 경계](../features/main-view/index.md)

wgpu 30 기준으로 호출별 상한은 다음과 같다:

| 호출 | 상한 |
|------|------|
| `surface.get_current_texture()` | **있음** — wgpu-core 가 1 초(`FRAME_TIMEOUT_MS`)를 걸고 초과 시 `CurrentSurfaceTexture::Timeout` 반환 |
| `surface.configure(...)` | **없음** — Vulkan의 이전 swapchain 정리에서 device idle을 기다릴 수 있음 |
| `queue.submit(...)` | **없음** |
| `SurfaceTexture::present()` | **없음** |

상한이 없는 호출에는 wgpu 가 취소·타임아웃 API 를 제공하지 않는다. 그래서 tasty 는 이 상황을 *막지* 못하고 **관측만** 한다 — 아래 "진단" 의 stall 워치독. 렌더 스레드 분리를 채택하지 않은 근거와 재검토 조건은 [렌더 스레드를 나누지 않는 이유](#렌더-스레드를-나누지-않는-이유).

표면 복구 상태의 전이(`Lost`/`Outdated` 재시도 등)는 전부 **호출이 반환됐을 때만** 도는 경로다. 반환하지 않는 상황은 그 분기가 다루지 못한다.

### 렌더 스레드를 나누지 않는 이유

GPU 호출이 돌아오지 않을 때 창 전체가 멎는 문제를 렌더 스레드 분리나 자동 종료로 풀지 않는다.

- **분리 경계가 렌더러 전체다.** `acquire → 렌더 패스 기록 → submit → present` 는 한 덩어리라 나눌 수 없다. egui 는 `take_egui_input(window)`·`handle_platform_output(window, …)` 로 창과 직접 결합돼 있어 프레임 준비 단계도 함께 옮겨야 한다.
- **macOS 에서 결합이 되살아난다.** winit `Window` 는 `Send + Sync` 이지만 macOS 에서는 메인 스레드가 아닌 곳의 창 호출이 메인 스레드로 넘겨지고, 호출한 스레드는 그동안 기다린다. 렌더 스레드가 창을 만지면 메인 스레드와 다시 묶인다.
- **얻는 것이 적다.** 스레드를 나눠도 마지막 프레임이 화면에 남으므로 사용자에게는 여전히 멈춘 창이다. 종료 화면도 렌더가 필요하다([종료 화면](../architecture/shutdown-sequence.md#종료-화면)).
- **시간 제한을 걸 수 없다.** 위 표대로 상한 없는 호출에는 wgpu 의 취소·시간 제한 API 가 없다. 다른 스레드에서 부르고 호출자만 시간 제한을 두는 방식은 결국 렌더 스레드 분리이고, 그 스레드는 돌아오지 않은 채 남는다.
- **자동 종료하지 않는다.** 워치독이 임계를 넘을 때 프로세스를 끝내면 살아 있는 PTY 세션이 모두 사라진다. 절전 복귀나 디버거 정지 같은 오탐 한 번이면 사용자 작업을 잃는다.

다음 경우에는 이 선택을 다시 검토한다.

- `Render phase` 가 GPU 단계인 stall 보고(`hang-*.log`)가 실사용에서 쌓인다. 이 단계 표시는 호출 위치를 확정하지 않는다(예: `submit` 단계에는 렌더 패스 기록도 들어 있다). 호출 위치까지 확인한 보고와 구분해 센다.
- wgpu 가 상한 없는 호출(`configure`·`submit`·`present`)에 취소나 시간 제한 API 를 제공한다.
- `SurfaceError::Timeout` 이 아래 "표면 복구" 로 회복하더라도 실사용에서 반복되거나, 재시도와 재구성으로 회복하지 못한 반환 오류가 나온다. 그때 전용 대응을 검토한다. 0.16.0에서 반복된 시간 초과에는 아래처럼 획득만 옮겼다.

### 시간 초과가 난 표면의 획득은 다른 스레드에서 한다 (Linux)

이미지를 돌려주지 않는 표면은 획득할 때마다 상한 1초를 다 쓴다. 창 스레드에서 다시 시도하면 그동안 모든 창의 입력과 그리기, 원격 attach 스트림이 멈춘다. 2026-12-18 gx10(X11, NVIDIA)에서 창 하나가 이 상태로 4시간 반 이상 남아 2초마다 1초씩 멈췄다. 원인 조건은 재현하지 못했다.

그래서 표면이 시간 초과를 내면 그 표면의 다음 획득부터 스레드 하나(`surface-acquire`)에 맡긴다(`src/gfx/gpu/surface_acquire.rs`). 획득만 옮기고 프레임 준비·기록·제출·present는 창 스레드에 남는다.

- 처음 시간 초과까지는 창 스레드에서 획득하므로 그 1초는 막힌다. 정상 표면의 획득 경로는 바뀌지 않는다.
- 맡긴 프레임은 보이지 않은 프레임(`SurfaceError::Waiting`)으로 끝난다. 획득이 끝나면 창을 깨우고, 다음 프레임이 받아 둔 이미지에 그린다.
- 획득하는 동안 그 표면을 구성하거나 새로 만들지 않는다. 그사이 온 크기 변경은 끝난 뒤 다음 시도 전에 구성한다. 받아 둔 이미지는 구성하기 전에 버린다.
- present가 `SETTLED_PRESENTS`(8)번 이어지면 창 스레드의 획득으로 돌아간다. 다시 구성한 swapchain은 새 이미지 몇 장을 내준 뒤 다시 막힐 수 있어 한 번의 성공으로 돌아가지 않는다.
- 창을 닫으면 도는 획득이 끝나기를 기다린 뒤 표면을 버린다. wgpu의 상한이 있어 1초 안에 끝난다. 5초를 넘기면 오류를 남기고 기다리기를 그만둔다.
- macOS와 Windows는 증상을 확인하지 않아 창 스레드에서 획득한다. WebView 오버레이 표면의 획득도 창 스레드에 남아 있다.

## 터미널 렌더 = 누적 후 1회 flush, 단일 패스 (필수 모델)

GPU 터미널 패스는 각 영역의 ID·사각형·포커스 표시와 그 창의 viewport로 읽는 셀을 입력으로 받는다. 표시할 터미널과 읽기 전용 미러는 프레임을 준비하는 쪽에서 고른다. 서피스 캡처도 같은 콘텐츠 읽기를 사용하되 요청한 ID의 viewport를 캡처 시점에 선택한다. 셀 패스를 호출하기 전에 각 영역에서 보이는 행·커서·화면 모드를 같은 시점에 읽어 소유한 프레임으로 넘긴다. 셀 패스와 서피스 캡처는 터미널 핸들을 보관하지 않는다. 잠금을 푼 뒤 이 자료로 글리프 업로드와 GPU 호출을 하므로, 장치 응답을 기다리는 동안 PTY 출력 스레드는 같은 터미널에 쓸 수 있다. 스크롤된 화면은 보이는 과거 행만 가져온다.

여러 터미널을 *각각 submit* 하지 않는다. 한 프레임의 모든 surface 인스턴스를 Vec 에 **누적**하고, 버퍼에 **한 번** 쓰고, **단일 render pass** 에서 surface 별 scissor + 인스턴스 range 로 그린다.

```rust
renderer.begin_frame();                       // ① accumulator 클리어
for surface in surfaces {                      // ② 각 surface 인스턴스를 Vec 에 push
    let frame = display.frame();
    renderer.append_terminal_viewport(&frame, queue, &viewport, ansi, ...);
}
renderer.flush_buffers(device, queue);         // ③ 누적분을 버퍼에 1회 write (drawable 획득 전)
// 단일 render pass 안에서:
renderer.render_all(&mut render_pass, w, h);   // ④ 배경 → 밑줄 → 글리프 → 취소선·윗줄, surface 별 scissor
```

### 연속 프레임의 인스턴스 재사용

`CellRenderer`는 직전 프레임의 CPU 버퍼와 surface별 배경·글자·장식선 구간을 한 프레임 동안 유지한다. 같은 surface ID의 내용 세대와 revision, 보이는 줄, 격자와 물리 영역, 팔레트와 전경·배경, 커서 및 반전 상태, atlas eviction 수가 모두 같을 때만 복사한다. 선택·vi 커서·IME·링크·검색 강조가 있거나 일부 이력을 읽지 못한 프레임은 다시 계산한다. 글꼴 재설정은 버퍼와 키를 함께 폐기한다. 매 프레임 GPU 업로드는 유지한다.

복사한 글자 페이지도 현재 프레임의 접근으로 표시한다. 이미 사용 중인 페이지는 해당 프레임에서 재활용하지 않는다. 할당을 미룬 경우 그 결과의 재사용도 막는다. 계측 중에는 동일한 칸과 바이트 서명을 넘기고 계측을 막 켠 프레임은 다시 계산한다. 별도 surface 캡처는 화면용 ID를 지정하지 않아 기록을 공유하지 않으며 전체 화면 무대에서는 터미널 pass를 생략한다.

### ① `begin_frame()`

per-frame accumulator(`bg_instances`, `glyph_instances`, `surface_ranges`, `decorations`)와 draw 카운터를 클리어하고 glyph atlas frame 카운터를 bump(per-page LRU stamp 일관성).

그 bump 는 LRU stamp 만이 아니라 **atlas의 프레임당 eviction 제한을 초기화한다** — atlas 는 한 프레임에 페이지를 한 번만 evict 하고, 그 제한을 푸는 것은 이 bump 뿐이다. 그래서 이 호출을 건너뛴 렌더 경로는 **다음 프레임으로 인식하지 못해 추가 eviction을 거절하고**, 증상은 glyph 가 조용히 rasterize 되지 않는 것으로만 나타난다. 그 상태 기계(`FrameClock`)는 device 없이 단독으로 검증된다(`cargo test -p tasty-font`).

### ② `append_terminal_viewport(...)`

한 surface 의 셀들을 `BgInstance`/`GlyphInstance`/`LineInstance` 로 만들어 accumulator Vec 에 push 한다. 동시에 그 surface 의 `(scissor rect, bg range, glyph range)` 를 `surface_ranges` 에 기록한다. **viewport offset 은 per-instance 로 각 인스턴스에 baked** 되므로(전역 uniform 을 surface 마다 다시 쓰지 않는다), surface 마다 uniform 갱신/submit 이 필요 없다. `ansi` 팔레트는 호출자가 **프레임당 1회** 읽은 테마 사본에서 꺼내 넘긴다(surface 마다 테마를 다시 읽지 않음).

셀 하나는 bg 인스턴스 하나다. 칸이 긋는 선은 `renderer/cell_decor.rs` 한 곳에서 고르고, 현재 화면 경로(`fill_surface`)와 스크롤한 위치의 경로(`render_cell`)가 같은 `push_cell`로 낸다. 선 판단은 공백 칸 검사 앞이라 글자가 없는 칸도 선을 긋고, 넓은 글자는 왼쪽 칸 기준으로 판단해 두 칸에 긋는다(줄 끝에서는 한 칸). preedit가 덮는 칸은 긋지 않는다. 숨긴 칸(SGR 8)은 바탕만 내고 글리프와 프로그램 선을 내지 않는다(`draws_glyph`, `lines_for_cell`).

배경 인스턴스는 위치, viewport 오프셋, 색만 담아 32바이트다. 배경 셰이더는 색만 반환한다. `LineGeometry::for_grid`가 셀 높이와 기준선에서 선의 위치와 두께를 정한다. 밑줄(SGR 4, 링크)은 글리프 아래에, 취소선(SGR 9)과 윗줄(SGR 53)은 글리프 위에 모은다. 두 층은 장식 전용 셰이더를 공유하고, 밑줄 무늬는 격자 왼쪽을 기준으로 이어진다.

강조(선택 → vi 커서 → 링크 → 검색)는 별도 인스턴스가 아니라 **그 셀의 bg 색을 바꾸고**(vi 커서 칸의 글자는 `vi_cursor_fg()`), bg 파이프라인은 `BlendState::REPLACE` 로 쓴다. 그래서 강조색의 alpha 는 GPU 가 아니라 CPU 에서 반영한다 — `renderer/overlay.rs` 의 `composite_over` 가 강조색을 그 셀의 현재 bg 위에 source-over 로 합성한다(불투명 강조색은 그대로 통과). 셀 기본 bg · 셀 속성 bg · Block 커서는 합성하지 않는다. 근거: [테마 시스템 (운영 상세)](../design/systems/theme.md).

### ③ `flush_buffers(device, queue)`

누적된 인스턴스를 `bg_instance_buffer`/`glyph_instance_buffer` 에 `write_buffer` 로 **한 번** 쓴다. 용량이 모자라면 ×2 로 키워 재할당(hard cap 16M 인스턴스 ≈ 1 GiB, 초과 시 clamp + warn).

### ④ `render_all(render_pass, w, h)`

장식 버퍼는 각 층에 선이 처음 생길 때 할당한다. 프레임마다 선이 있는 층만 한 번씩 업로드한다.

단일 render pass 안에서 **배경 → 밑줄 → 글리프 → 취소선·윗줄** 순으로 draw 한다. 각 층은 surface 별 `set_scissor_rect(...)` 후 instanced `draw(0..6, range)`(6 vert = quad). 빈 range 는 skip.

> **왜 이 구조인가**: 예전엔 공유 버퍼를 offset 0 부터 덮어써서 *터미널마다 encoder+submit 을 분리* 해야 했다. 지금은 인스턴스를 누적하고 per-instance offset 을 baking 하므로, 버퍼당 write 1회 + render pass 1개로 끝난다 — submit 폭증 없이 N 개 surface 를 그린다.

## 셀 렌더러와 호스트

`tasty-cell-renderer`의 `CellRenderer`는 터미널 격자에서 GPU 인스턴스를 만든다. 선택·vi 커서·링크 하이라이트·검색 강조·preedit·ANSI 팔레트는 호스트의 `src/gfx/gpu/render_pass.rs`가 앱 상태에서 조립해 전달한다. 창·surface·device와 이벤트 루프는 호스트의 `GpuState`가 관리한다.

렌더러는 선택의 `tasty-selection`, 링크의 `tasty-terminal-link`, 셀 폭의 `tasty-cell-width`, 글리프 atlas의 `tasty-font`, 좌표의 `tasty-type-geometry`를 직접 사용한다. [아키텍처 개요](../architecture/index.md)에 크레이트 계층을 두며 매니페스트의 의존 방향을 가드로 검사한다.

본체의 `gui`가 렌더러의 `gpu` feature를 켠다. 렌더러와 헤드리스 `debug.glyph_color`는 같은 `tasty_cell_renderer::compute_cell_colors`를 호출한다. 기본 feature로도 이 색 계산과 단위 테스트를 실행할 수 있다.

## Surface configure 치수 clamp

`GpuState`(`src/gfx/gpu.rs`)는 `surface.configure` 에 넘기는 width/height 를 winit 경계에서 `device.limits().max_texture_dimension_2d`(어댑터별 실제 한계, 런타임 조회 — 하드코딩 금지)로 **clamp** 하고, 실제로 clamp 가 걸리면 `warn!` 을 남긴다. 상한을 넘는 치수가 오면 wgpu 가 panic 하기 때문이다(예: 외부 `SetWindowPos` 가 winit `Resized` 로 `1100×65535` 유입). 하한은 `1`(configure 는 0 불가), 0 은 최소화 신호로 `resize` early-return 이 configure 를 스킵한다. `resize` 와 `new`(startup) 모두 공통 `clamp_surface_dims(w,h,max)` 헬퍼를 쓴다.

**거부+안내 계층은 없다** — IPC/CLI/시작단/split 어디에도 상한 초과 치수를 주입하는 진입점이 없어(창 크기 변경 명령·저장된 geometry 복원 부재) winit OS 이벤트 경계가 유일한 유입 경로다. OS 이벤트는 거부할 수 없으므로 방어는 clamp + `warn!` 하나로 일원화한다. 정상 범위(≤max)에서는 no-op 이라 기존 동작에 영향이 없다.

### 중복 크기 통지와 강제 복구

`GpuState::resize`는 요청을 clamp한 물리 크기가 현재 크기와 같고 표면이 유효하면
주 표면과 오버레이의 configure를 생략한다. 요청이 어댑터 한계를 초과했으면
이 생략 판정 전에도 기존 clamp 경고를 남긴다. 실제 크기가 바뀌면 두 표면과 터미널
renderer 치수를 함께 갱신한다. 0 크기는 복구 중에도 configure하지 않는다.
`reconfigure`는 같은 크기도 재설정하는 명시 호출이다. 표면의 복구 상태(아래
[표면 복구](#표면-복구))가 재구성이나 재생성을 요구하면 `resize`도 같은 크기를 구성한다.
잃은 표면은 구성 전에 같은 Instance와 창으로 새로 만든다(wgpu 30의
`CurrentSurfaceTexture::Lost` 안내). 재생성 간격이 남았거나 만들지 못하면 크기 변경도
옛 표면을 구성하지 않는다. 성공한 구성이 무효 상태를 해제한다.

이 생략은 GPU 치수 판단에만 적용한다. MainView의 배율 동기화·기본 grid·PTY resize와
오버레이 geometry 후처리를 크기 동등성 때문에 건너뛰지 않는다. 배율 변경 뒤 terminal
font signature는 다음 프레임에서 renderer 폰트와 uniform을 갱신한다. 설정·플러그인·
프리셋·종료 확인 창도 공용 resize를 사용한다.

`TASTY_LOG=tasty::gpu::surface=debug`는 주 표면의 configure/acquire/submit/present를
각각 반환 뒤 `elapsed_us`로 기록한다. submit은 같은 device queue의 오버레이·
offscreen 작업도 포함한다. configure 수는 시작 시 최초 설정을 제외한
재설정 호출 수이며, acquire 오류와 present 완료를 구분한다. 오버레이의 acquire와
present는 별도 표면 경로다. 완료 로그가 없다고 호출을 취소했거나 복구했다고 판단하지
않는다. 중복 configure 억제는 호출 빈도를 줄이며 남은 native 호출의 무상한 대기를
제거하지 않는다. 창 스레드 밖으로 옮기는 GPU 호출은 상한이 있는
[시간 초과가 난 표면의 획득](#시간-초과가-난-표면의-획득은-다른-스레드에서-한다-linux)뿐이고, 상한이 없는
호출은 옮기지 않는다.

## 주요 버퍼

| 버퍼 | 내용 |
|------|------|
| `uniform_buffer` | **전역** cell_size + viewport_size (창 생성 직후·크기 변경·글꼴 변경 때 갱신) |
| `bg_instance_buffer` | 셀 배경 인스턴스 (pos + bg_color), per-instance viewport offset baked |
| `glyph_instance_buffer` | 글리프 인스턴스 (pos + uv + fg_color + glyph_size), offset baked |

per-surface 위치 정보가 인스턴스에 들어가 있으므로 uniform 은 전역 1개로 충분하다.

`CellRenderer::new`는 첫 viewport 크기로 `ViewportSize`를 받아 uniform을 처음부터 그 크기로 만든다. `ViewportSize`는 숫자로 직접 만들 수 없고 `SurfaceConfiguration`에서만 만든다(`ViewportSize::of_surface`). 그 설정이 실제로 configure한 것인지는 타입이 확인하지 않는다. `GpuState`는 `surface.configure`에 쓴 같은 설정으로 `ViewportSize`를 만들어 넘긴다. 시작 직후 오는 크기 통지는 같은 크기라 위의 중복 생략으로 renderer 치수를 갱신하지 않기 때문이다. 생성과 `resize`는 같은 uniform 생성 함수를 쓴다. 이 값이 surface 크기와 다르면 셰이더의 NDC 변환이 어긋나 터미널이 확대·이동되어 그려진다(배율 2 화면에서 2배).

## 프레임 구동 정책 — 무엇이 프레임을 유발하고 무엇이 상한을 거는가

프레임은 **`View::mark_dirty()` 하나로 수렴**한다. 이 호출은 `base.dirty`를 세우고 repaint gate가 허용하면 `Window::request_redraw()`를 요청한다. 지연된 요청은 dirty를 유지한다. `prepare_surface_frame`(`src/view/main/redraw.rs`)은 dirty인 창에서만 프레임을 준비한다. 앱은 그 프레임을 받은 뒤 세션 참조 없이 `submit_gpu_frame`을 호출한다.

### 표면 복구

MainView는 GPU 시도 직전에 dirty만 소비하고, `GpuState::submit_frame`이 실제 present를 마친
`Ok`에서 repaint의 성공 기준 시각을 갱신한다. 일반 프레임은 egui의 글꼴과 탭 높이를 확정한 뒤 터미널 인스턴스 누적과 업로드를 끝내고 drawable을 획득한다.
획득 실패 시에도 이번 egui texture delta를 적용하고 해제 목록을 처리한다. 이미 사용한 입력은 다시 처리하지 않는다.
성공한 일반 프레임은 터미널이 없어도 terminal pass의 첫 attachment를 배경색으로 지운다.
전체 화면 무대는 기존 독립 clear pass를 유지한다. 커서 복원 예약은 획득한 프레임에서만 갱신한다.

창 표면 하나의 복구 상태는 `SurfaceRecovery`(`crates/tasty-surface-recovery`) 한 값에 둔다.
창 종류도 GPU도 모르는 순수 상태이고 시각은 호출자가 넘긴다. 본체의 창은 표면을 가진
`GpuState`가 하나씩 가지고(`GpuState::surface_recovery`), 갤러리는 자기 런타임에 하나 둔다.
부팅 로딩 창의 `GpuState`를 메인 창이 이어받으면 복구 상태도 함께 이어진다.

| 축 | 상태 | 뜻 |
|---|---|---|
| 표면 | 정상 | 그대로 획득한다 |
| 표면 | 재구성 필요 | 구성한 뒤 획득한다 |
| 표면 | 재생성 필요(다음 시도 시각) | 같은 Instance와 창으로 새로 만들고 구성한 뒤 획득한다. 그 전에는 옛 표면을 획득하지도 구성하지도 않는다 |
| 대기 | 실패 대기(마감) | 마감 전에는 다시 시도하지 않는다 |
| 대기 | 가림 대기(마감, 또는 사건만) | 마감 전이나 보인다는 사건 전에는 다시 시도하지 않는다 |
| 대기 | 획득 중 | 다른 스레드가 획득하고 있다. 끝날 때까지 획득도 구성도 하지 않고 시각으로 깨우지도 않는다 |
| 대기 | 크기 0 대기 | 창의 한 축이 0이다. 표면 상태와 관계없이 획득하지 않는다. 0이 아닌 크기 변경 전에는 다시 시도하지 않고 시각으로 깨우지도 않는다 |

| 사건 | 전이 |
|---|---|
| 다른 스레드의 획득 시작 | 획득 중 |
| 다른 스레드의 획득 끝 | 획득 중을 연다. 그사이 구성 요청이 왔으면 재구성 필요. 실패였으면 이어서 아래 전이 |
| 획득 Timeout·그 밖의 오류 | 연속 실패 +1, 실패 대기. Timeout이면 다음 획득부터 창 스레드 밖에서 한다(`may_block`). 4번째와 16의 배수 번째면 재구성 필요. 본체는 macOS에서 연속 Timeout 세 번째에도 재구성한다(표 아래. 갤러리에는 없다) |
| 획득 Outdated | 연속 실패 +1, 실패 대기, 재구성 필요(재생성 필요는 그대로) |
| 획득 Lost | 연속 실패 +1, 실패 대기, 재생성 필요 |
| 획득 Occluded | 실패로 세지 않고 가림 대기. 가림 해제 사건을 받는 창은 마감 없이, 아니면 연속 가림 횟수의 간격표로 |
| 재생성 성공 | 재구성 필요 |
| 재생성 실패 | 재생성 실패 +1, 간격표만큼 다음 시도 시각. 무효 상태를 그대로 둔다 |
| 구성 | 재구성 필요 → 정상 |
| device 분실 통지 | 획득 Lost와 같다. 잃은 device마다 한 번만 알린다 |
| 새 device로 옮김 | 정상, 모든 대기를 지운다. 실패 횟수는 그대로 둔다 |
| present 성공 | 실패·가림 횟수, 모든 대기, 재생성 상태를 지운다. `may_block`은 8번 이어져야 풀린다 |
| 보인다는 사건 | 가림 대기만 연다. 실패 대기는 마감을 지킨다 |
| 획득하려는 창의 한 축이 0(표면 상태와 관계없이) | 크기 0 대기 |
| 0이 아닌 크기 변경 | 크기 0 대기를 연다 |
| 마감 전의 다시 그리기 요청(OS가 보낸 것, 큐에 있던 것) | 아무것도 바꾸지 않는다. 시도로 세지 않고 실패 횟수와 마감도 그대로다 |

간격표는 n번째 연속 시도 뒤 16ms에서 두 배씩 늘어 1초에서 멈춘다(`tasty_surface_recovery::delay_after`).
실패 대기, 시각으로 다시 시도하는 가림 대기, 재생성 간격이 모두 같은 표를 쓴다. 같은 swapchain을
다시 획득해도 이미지를 돌려주지 않는 상태로 굳으면 재시도만으로 회복하지 못하므로, 이어지는
Timeout에는 4번째와 16의 배수 번째에 재구성한다. 일시적인 실패에는 재구성하지 않는다.
본체의 `GpuState`는 macOS에서 이 표와 따로 Timeout만 세는 횟수를 하나 더 둔다
(`src/gfx/gpu/surface_lifecycle.rs`의 `observe_timeout`).
획득 결과를 복구 상태에 알리기 전에 보며, 연속 Timeout 세 번째에 그 자리에서 표면을 다시 구성한다.
획득 성공과 다른 오류는 이 횟수를 0으로 돌리고, Occluded는 늘리지도 끊지도 않으며, 표면을 구성하면
0으로 돌아간다. 그래서 macOS의 본체에서는 위 표의 4번째보다 먼저 재구성이 일어난다. 갤러리
(`crates/tasty-gallery/src/main.rs`)는 macOS에서도 이 횟수 없이 공용 복구 상태만 쓰므로 위 표대로다.
`surface.configure`에는 시간 상한이 없으므로 드라이버가 응답하지 않으면 이 호출에서 멎을 수 있다.

이 값이 답하는 것은 넷이다.

- `step`: 지금 할 일(기다림, 재생성 뒤 획득, 재구성 뒤 획득, 획득). 기다림이면 표면에도 상태에도
  아무것도 하지 않는다.
- `configure_step`: 크기 변경 같은 구성 요청에서 할 일. 대기와 관계없이 구성하되, 재생성할 표면은
  간격이 지났을 때 만든 뒤에만 구성한다.
- `next_wake`·`take_wake`: 대기 마감과 재생성 시각이 모두 지나는 시각. 마감이 있는 대기는 그
  시각에 한 번 깨운다. 그 사이의 시도가 보이지 않고 끝나도 예약은 사라지지 않는다. 사건만
  기다리는 가림 대기와 크기 0 대기는 시각이 없다.
- `failed`의 반환값: 연속 실패 1, 2, 4, 8, …번째에만 참이다. 그때만 warn 로그와 crash report를
  남겨 경고 폭주를 막는다. warn 로그에는 실패 수, 막힌 시간, 창 ID(X11에서는 XID), 보임·최소화·포커스,
  위치와 크기, 모니터, present 방식을 함께 적는다. 두 번 이상 이어진 실패가 풀리면
  `surface recovered after N failures`를 남긴다.

`GpuState`의 획득·구성·present 경계(`src/gfx/gpu/surface_lifecycle.rs`)가 이 값에 전이를 알린다.

- `acquire_surface`는 모든 창의 공용 획득이다. 이미지를 획득하기 전의 준비(`prepare_acquire`)가
  먼저 복구 상태에 묻는다. 기다림이면 획득하지 않고 `SurfaceError::Waiting`을 돌려준다. 마지막으로
  구성을 요청한 창 크기의 한 축이 0이면 표면 상태(정상, 실패 대기·가림 대기의 시각이 지난 뒤,
  재구성·재생성 필요)와 관계없이 크기 0 대기를 두고 `Waiting`이다. 재생성·재구성이 필요하면 먼저
  하고, 하지 못했으면(재생성 실패, 0 크기) 역시 `Waiting`이다. 획득 실패는 `failed`로 알린다.
- `acquire_sized`는 화면 기술자를 먼저 만드는 메인 창과 보조 창의 획득이다. 준비의 복구 구성으로
  표면 크기가 기술자와 달라졌으면 이미지를 획득하기 전에 `SurfaceError::SizeChanged`를 돌려주고 창의
  다시 그리기를 요청한다. 옛 크기의 기술자와 배치로 새 표면에 그리지 않고(wgpu는 표면을 넘는
  scissor를 검증 오류로 거부한다), present하지 않을 이미지를 획득하지도 않는다(wgpu 30의 Vulkan은
  획득한 이미지의 discard가 아무것도 하지 않아 이미지와 acquire semaphore가 돌아오지 않는다). 다음
  프레임을 새 크기로 그린다. 실패로 세지 않는다. 다른 창(로딩, 셸 설정, 부팅 오류, 홈 사용 중)과
  갤러리는 획득한 뒤 기술자를 만든다.
- 획득 준비의 복구 구성이 표면 크기를 바꾸면 `take_recovery_resize`가 한 번 참이다. 메인 창의 다음
  프레임이 이를 새 터미널의 기본 격자(`default_cols`·`default_rows`)를 다시 정할 사유로 쓴다. 재생성
  간격 중에 온 크기 변경은 표면 크기를 바꾸지 못해 옛 크기의 기본 격자를 냈기 때문이다. 새 PTY와
  journal의 새 터미널이 이 값을 읽는다.
- `resize`·`reconfigure`는 `configure_step`을 따르고 요청한 창 크기를 기억한다. 0 크기는 구성하지
  않고 표면 상태를 그대로 둔다. 다음 획득 준비가 크기 0 대기를 둔다. 크기 변경이 구성한다.
- `present_surface`는 `presented`를 부른다.
- `note_surface_event`는 창 사건 하나를 `tasty_view::window::open_surface_wait`로 넘긴다. 보인다는
  사건은 가림 대기를, 0이 아닌 크기 변경은 크기 0 대기를 열고, 열었으면 창의 다시 그리기를 요청한다.
  `handle_egui_event`와 편집 키 입구(`handle_egui_event_with_edit_keys`·`handle_egui_event_for_window`)가
  부른다.
- `show_first_window`는 숨겨 만든 첫 창(부팅, 셸 설정, 부팅 오류, 홈 사용 중)을 보이고(debug 배경
  실행이면 뒤로 보내고) 가림 대기를 연다. 숨긴 채 그린 첫 프레임이 받은 Occluded를 푼다.
- `surface_taken_over`는 메인 창이 부팅 창의 표면을 넘겨받을 때 부른다. 창이 이미 보이면 가림 해제
  사건이 다시 오지 않으므로 가림 대기를 연다.

창마다 남는 코드는 언제 묻고 어떻게 깨우는가뿐이다. 보이지 않은 프레임은 다시 그릴 dirty를
남긴다(메인 창 `ViewBase::surface_missed`, 보조 창 `UiPresent::Missed` → `ViewState::finish_ui_frame`).

| 창 | 그리기 전에 묻는 곳 | 깨우는 곳 |
|---|---|---|
| 메인 창 | `ViewBase::ready_to_draw`(`MainView::ready_for_surface`) | `ViewBase::drive_deferred`가 `take_wake`에 dirty를 세우고 redraw를 요청하며, `next_wake`를 `drive_deferred_repaints`의 WaitUntil에 합친다 |
| 설정·프리셋·플러그인·종료 확인 | `render()` 진입의 `ViewBase::ready_to_draw` | 메인 창과 같다 |
| 홈 사용 중 오류 | `render()` 진입의 `GpuState::surface_ready`. 일반 사건, `EguiRepaint`, 만기된 `repaint_at`은 대기 중에도 기점처럼 redraw를 요청하지만, 그 redraw는 이 진입에서 돌아가 획득하지 않는다. 오류 갈래의 redraw 요청은 없다 | `about_to_wait`가 `GpuState::drive_surface_wake`를 기존 `repaint_at`과 합쳐 WaitUntil로 둔다 |
| 셸 설정·부팅 오류 | RedrawRequested의 `GpuState::surface_ready`. 모든 사건이 `handle_egui_event(_with_edit_keys)`를 지난다. 부팅 오류는 부팅 창의 `GpuState`를 넘겨받고 `show_first_window`에서 가림 대기를 연다 | `drive_deferred_repaints`가 `App::drive_offview_surface_wakes`를 합친다 |
| 부팅·종료 로딩 | 기존의 프레임마다 다시 그리기 요청을 유지한다. 대기 중에는 공용 획득이 획득·재생성을 하지 않는다. 부팅 창은 View가 아니므로 부팅과 종료 중의 모든 사건을 App 입구가 `GpuState::note_surface_event`로 넘긴다. 첫 프레임 뒤 `show_first_window`가 창을 보이고, 메인 창은 `finish_boot`에서 `surface_taken_over`로 넘겨받는다 | 기존 루프 |
| 갤러리 | `render_frame` 앞의 `step`. 크기 변경은 `configure_step`을 따른다 | 기존 `about_to_wait` 루프 |

repaint gate는 표면 대기를 모른다. 대기 중에도 유발원별 상한이 요청을 미루거나 통과시키고,
통과한 redraw는 그리기 전 묻기에서 걸러진다(dirty는 남는다). 표면 시각의 깨움은 상한을 거치지
않고 redraw를 요청한다. 입력이 섞인 미룬 프레임의 시각이 아직이면 그 시각까지 기다린다.
WebView가 없는 창에서도 프레임 뒤 WebView 동기화의 dirty 재요청이 실행되므로, 그 재요청도
같은 묻기를 거친다.

가려진 창(`Occluded`)은 오류로 다루지 않는다. warn 로그·crash report에 남기지 않고 실패 횟수와
재구성 차례에도 넣지 않는다. winit이 가림 해제(`Occluded(false)`)를 보내는 창(macOS, X11)은
가려진 동안 시각으로 깨우지 않는다(`tasty_view::window::occlusion_events_arrive`). 고정한 winit은
macOS(`platform_impl/macos/window_delegate.rs`)와 X11(`platform_impl/linux/x11/event_processor.rs`)에서
보내고 Windows·Wayland에서는 보내지 않는다(`WindowEvent::Occluded` 문서). 보내지 않는 창은 간격표로
깨운다. 가림 해제, 포커스 획득, 크기 변경, 키, 마우스(버튼, 이동), 휠, IME가 오면 가림 대기를
연다(`tasty_view::window::opens_surface_wait`). View 창(메인·보조)과 부팅 창(종료 중 포함)은 모달이나
입력 보류와 관계없이 사건이 App에 도착할 때 연다(`ViewBase::surface_visible_on`,
`GpuState::note_surface_event`). 실제 가림이 아닌데 Occluded를 받은 창(아래 debug 주입)도
사용자가 창을 쓰면 다시 그린다. 갤러리는 이 사건으로 대기를 열지 않으므로 가림 대기도 시각으로
깨운다. 셸 설정·부팅 오류·부팅 로딩·홈 사용 중의 첫 프레임은 창을 보이기 전에 그리므로 Metal이
Occluded를 돌려줄 수 있다. 이것은 경고로 남기지 않고, 창을 보이는 순간(`show_first_window`) 그 가림
대기를 연다. 창이 보인 뒤 다른 창 역할로 표면을 넘겨받을 때도 연다(`surface_taken_over`, 부팅 오류는
`show_first_window`).

wgpu 30은 OutOfMemory를 알리지 않는다. debug 빌드의 주입만 이 값을 만들고, 복구 상태는 그 밖의
오류로 다룬다. 종료 코드를 새로 정하지 않는다. View 제거는 그 `GpuState`와 함께 복구 상태를
버린다. 창 스레드 밖의 획득이 돌고 있으면 끝나기를 기다린 뒤 버린다. 해제할 반복 타이머는 없다.

`TASTY_LOG=tasty::gpu::surface=debug`의 `phase="main_present"`는 MainView가 실제
present를 마친 프레임만 센다. 로딩 화면·모달의 present와 구별한다. `phase="recreate"`는
표면을 새로 만든 때다. 유휴 복구 검증은 초기 로딩 프레임 수나 캡처 요청 자체를 성공으로
해석하지 않고, 안정된 View에서 한 번 유발한 실패 뒤 추가 요청 없이 이 완료 로그와 예약했던
캡처 파일을 대조한다.

Debug 빌드의 opt-in 결함 주입은 `src/gfx/gpu/debug_surface.rs`에 격리하고 공용 획득에서 쓴다.
`TASTY_DEBUG_GPU_FAULT=timeout:1`(또는 occluded/lost/outdated/oom/device-lost/device-lost-drawing/error)과
`TASTY_DEBUG_GPU_FAULT_AFTER_MS`는 각 창 표면의 첫 획득 이후 지정 시간이 지난 다음 획득
시도를 합성 오류로 끝낸다. 설정 같은 보조 창도 자기 첫 획득부터 시간을 잰다. 창별 오류 횟수는
최대 1000회, 지연은 최대 60초이며 유휴 창을 스스로 깨우지 않는다. 주입한 오류는 실제 오류와
같은 전이를 거치므로 lost는 실제로 표면을 새로 만든다. device-lost는 오류를 돌려주는 대신 창들이
나눠 쓰는 device를 실제로 버린다. device-lost-drawing은 이미지를 획득한 뒤 그리는 도중에 버린다.
error는 device에 메모리 부족 오류가 보고된 것으로 남겨 [창을 모두 닫고 다시 연다](#gpu-오류와-창-다시-열기).
다시 연 창도 새 표면이라 주입이 되풀이되므로 `TASTY_DEBUG_GPU_FAULT_WINDOW`로 한 표면만 고른다. `TASTY_DEBUG_GPU_RESIZE_REPEATS`는 첫
시도에 동일 크기의 실제 공용 resize를 최대 1000회 호출하는 계측 fixture다. OS의 중복 이벤트를
발생시켰다는 뜻은 아니다. `TASTY_DEBUG_GPU_FAULT_BLOCK_MS`(최대 5000)는 주입한 오류를 돌려주기 전에
획득하는 스레드를 그 시간만큼 붙잡아, 실제 시간 초과처럼 막히는 획득을 만든다.
`TASTY_DEBUG_GPU_FAULT_WINDOW=<n>`은 n번째로 첫 획득을 한 표면에만 주입한다(1부터. 부팅 창이 1이다).
`TASTY_DEBUG_GPU_INIT_FAIL=<n>`은 이 프로세스의 처음 n번 GPU 생성을 오류로 끝낸다. release에는 이 모듈과 환경 변수 처리 경로가 없다.

### device 분실

드라이버가 재시작되는 등으로 잃은 device는 돌아오지 않는다. 표면만 다시 만들어서는 회복하지 못하므로
창이 GPU 자원을 모두 새 device에서 다시 만든다(`src/gfx/gpu/device_recovery.rs`).

- **발견**: wgpu의 분실 콜백이 `SharedDevice`에 표시한다. 창은 깨울 시각을 정할 때
  (`ViewBase::drive_deferred`, `GpuState::drive_surface_wake`) 이 표시를 보고 복구 상태에 한 번 알린다.
  device를 나눠 쓰므로 그릴 일이 없던 창도 이때 깨어난다. 모든 창이 쉬고 있으면 다음 GPU 제출에서
  발견한다.
- **시점**: 획득 준비(`prepare_acquire`)가 기다림과 크기 0을 확인한 뒤 옮긴다. 그 프레임의 터미널과
  메시는 옛 device에 준비했으므로 그리지 않고 `Waiting`을 돌려주며 다시 그리기를 요청한다. 옮기기 전에는
  크기 변경이 와도 표면을 구성하지 않고, 옮길 때 창의 그때 크기로 구성한다.
- **획득 중의 분실**: 다른 스레드가 표면을 획득하는 동안에는 통지를 미룬다. 획득이 끝나 창이 깨어나면
  그때 알리고 옮긴다. 옛 표면에서 획득해 둔 이미지는 그리지 않고 버린다.
- **그리는 도중의 분실**: 제출이 분실을 알릴 수 있으므로 이미지를 획득한 뒤에도 잃는다. 잃은 device에서는
  egui 렌더러가 버퍼를 쓰지 못해 패닉하므로 그 프레임의 남은 egui 그리기를 건너뛴다. 획득한 이미지는
  wgpu 30이 돌려주지 않아, 그 표면을 버릴 때 Vulkan backend가 패닉한다. `WindowSurface`의 drop이 이
  패닉을 막는다. 앱은 계속 돌지만 패닉 훅이 crash report를 하나 남긴다.
- **새 device**: 창들이 같은 `DeviceSlot`에서 받는다. 먼저 옮기는 창이 만들고 나머지는 그것을 나눠 쓴다.
  만드는 동안 창 스레드가 멈추는 것은 첫 창과 같다.
- **egui 텍스처**: egui는 텍스처를 바뀔 때 한 번만 보낸다. `EguiPainter`가 이미지 텍스처의 원본을 쥐고
  있다가 다시 올리고, 글꼴 아틀라스는 egui가 가진 것을 읽는다. 그래서 창의 egui 텍스처 갱신과 해제는
  `EguiPainter`의 메서드로만 한다. 이미지가 살아 있는 동안 그 픽셀이 메모리에도 남는다.
- **플러그인 화면**: 대상별 렌더러를 버린다. 새 대상에는 텍스처가 없어 전체 재전송을 요청하고, 받을
  때까지 그 영역은 비어 있다.
- **WebView 오버레이**: Windows는 비트맵만 다시 만든다. 다른 OS는 host를 떼고 WebView 동기화가 다시
  붙인다.
- **실패**: 새 device를 만들지 못하면 표면 재생성 실패와 같은 간격표로 다시 시도한다. 이 경로는 어댑터를
  다시 고르지 않는다. 어댑터 자체가 사라졌으면 앱을 다시 시작해야 한다.

### GPU 오류와 창 다시 열기

GPU 장치를 준비하지 못하거나, 쓰던 device가 오류(메모리 부족, 검증, 내부)를 보고해도 호스트를 끝내지
않는다. engine은 parked로 남아 터미널·IPC·workflow가 계속 돌고, 창은 모두 닫았다가 새 device로 다시
연다(`src/app/gpu_outage.rs`). 오류 없이 device만 잃으면 [제자리에서 옮긴다](#device-분실). 분실과 오류가
함께 오면 닫고 다시 연다.

- **발견**: `SharedDevice`가 `on_uncaptured_error` 핸들러를 건다. 핸들러가 없으면 wgpu는 이 오류를 패닉으로
  끝낸다. 핸들러는 첫 오류만 `DeviceSlot`에 남기고 로그 한 줄을 쓴다. 그때부터 그 device의 창은 잃은
  device와 같이 그리지 않고 제자리 복구도 하지 않는다. App은 다음 `about_to_wait`에서 오류를 보고
  처리한다.
- **닫기**: 모달과 플러그인 창은 닫고 다시 열지 않는다. 메인 창과 디스플레이 창은 View 상태를 보관한다.
  만들던 창은 GPU 자원만 놓고, engine이 준비되면 보관했다가 함께 연다. 창을 기다리던 IPC 요청에는 오류로
  답한다. 그다음 어댑터와 device를 버린다. 옛 device의 늦은 오류는 새 창에 영향을 주지 않는다.
- **다시 열기**: 닫고 0.25초 뒤 어댑터부터 다시 고른다. 실패하면 0.5초, 1초, 2초, 4초 뒤에 다시 하고, 다섯 번
  모두 실패하면 창 없이 남아 30초마다 계속 시도한다. 창 위치와 크기는 기본값이고 포커스를 가져가지 않는다.
- **창 요청**: 창이 없는 동안 새 창을 요청하면 시각을 기다리지 않고 바로 시도한다. 열리면 닫혔던 나머지 창도
  이어서 연다. 실패하면 요청자에게 오류로 답한다.
- **되풀이**: 다시 연 뒤 30초 안에 또 오류가 나는 일이 세 번 이어지면 빠른 시도를 건너뛰고 30초 간격으로만
  시도한다.
- **알림**: 다시 열린 창마다 경고 토스트를 한 번 띄운다. 창 없이 남게 되면 오류 로그 한 건과 시스템 알림 한
  건을 남긴다. 시스템 알림은 창이 돌아온 뒤 보인다.
- **부팅**: GPU가 없어도 engine 부팅을 끝까지 하고, 첫 engine을 보관한 뒤 같은 일정으로 창을 연다. 첫 실행
  마법사는 셸을 쓸 수 있으면 건너뛰고 메인 창을 만들어 기본 설정으로 부팅한다.
- **끝내는 경우**: 화면 없이는 진행할 수 없고 남길 engine도 없을 때만 진단 로그를 남기고 `exit(1)` 한다. 쓸 수
  있는 셸이 없어 셸 설정 화면이 필요한데 다섯 번 모두 실패한 때, 부팅 오류 화면을 그릴 GPU가 없는 때다.
- **한계**: 오류를 낸 바로 그 호출 안에서 wgpu나 egui 렌더러가 스스로 패닉하는 경우는 막지 못한다.

### 유발원과 상한 적용

상한은 `RepaintGate`(`crates/tasty-view/src/repaint.rs`)가 `mark_dirty` 안에서 건다. 유발원은 `RepaintSource` 로 분류한다.

| 유발원 | `RepaintSource` | 상한 | 좌표 |
|---|---|---|---|
| 키·마우스·IME·리사이즈·포커스·구조 변경 | `Interactive` (기본값) | 입력 상한 | `mark_dirty()` 호출 전반 |
| 입력 직후 같은 surface 의 PTY 출력(에코) | `InputEcho` | 입력 상한. surface 지정 처리에서 DEC 2026 블록 안이면 보류([동기화 출력 보류](#동기화-출력-보류)) | `src/app/event_handler.rs` `deliver_terminal_output`·`output_repaint_source` |
| PTY 출력 | `TerminalOutput` | 출력 상한. surface 지정 처리에서 DEC 2026 블록 안이면 보류([동기화 출력 보류](#동기화-출력-보류)) | `src/app/event_handler.rs` `deliver_terminal_output` |
| egui 내부 delay 0 즉시 repaint | `EguiAnimation` | 주사율까지 coalesce | `AppEvent::EguiRepaint` 핸들러 |
| egui 지연 repaint(`request_repaint_after`) | `EguiAnimation` | 주사율까지 coalesce | `AppEvent::EguiRepaintAfter` → `Tick::EguiRepaint(창)` 발화 |
| attach mirror 갱신 | `AttachMirror` | 주사율까지 coalesce | `src/app/attach/attach_poll.rs`, `src/app/attach/attach_client.rs` |

PTY 출력 때문에 다시 그리는 것은 처리한 surface가 보이는 창뿐이다. 새 출력이 있었는지는 아래의 전체 처리만 확인한다. 보인다는 것은 그 창의 활성 워크스페이스에서 각 pane이 그리는 탭에 속한다는 뜻이다. attach 임시 탭이 그 pane을 덮으면 그 아래 탭은 보이지 않는다(`MainViewState::shows_any_surface` → `draws_tab`, `src/state/layout/accessors.rs`). 레이아웃 스윕도 같은 판정을 쓴다. 숨은 surface의 출력도 읽고 이벤트 후속 처리를 하지만 redraw는 요청하지 않는다. 보이게 될 때 전환이 다시 그린다.

- GUI의 터미널 깨움은 대상(surface 하나 또는 전체)을 `DomainWake`의 대기 목록에 넣고, 세션 스레드와 창 스레드를 깨운다(`src/app/native_owner/terminal.rs`). 창 스레드를 깨우는 `AppEvent::SessionOutputReady`에는 대상이 없다. 출력은 창 스레드(`handle_terminal_output`)나 세션 스레드(`poll_terminal`)가 처리하고, 창을 dirty로 만드는 것은 어느 쪽이 처리했든 창 스레드의 `deliver_terminal_output`이다.
- surface 지정 wake(대상 `Some(id)`)는 그 surface를 처리한 뒤 보일 때만 창을 dirty로 만들고 다시 그리기를 요청한다. 새 출력이 있었는지는 보지 않는다. DEC 2026 블록 안이면 안전 상한이 지나기 전까지 dirty만 세우고 요청은 보류한다([동기화 출력 보류](#동기화-출력-보류)).
- global drain(대상 `None`)은 창의 engine과 parked engine의 모든 터미널을 처리하고, engine마다 이번 처리에서 새 출력이 있던 surface 목록(`ProcessPtyOutcome::output_surfaces`)을 받는다. parked engine에는 다시 그릴 창이 없다. 목록 중 보이는 surface가 있는 창만 아래 입력 에코 분류(`InputEcho`·`TerminalOutput`, `output_repaint_source`)로 dirty를 만들고, 없는 창은 아래 native webview 대기가 있을 때만 `TerminalOutput`으로 dirty를 만든다. 이 분기는 DEC 2026 동기화 보류를 하지 않는다. 터미널 출력 중 이 경로를 타는 것은 surface 없이 만든 터미널의 깨움, 대기 목록에서 전체 대상으로 합쳐진 지정 wake(전체 대상이 함께 대기 중이거나, 대기 중인 surface가 이미 `BATCH_LIMIT`(64)개일 때 다른 surface가 더해진 경우), 그리고 `performance.targeted_pty_polling`이 꺼져 있을 때의 모든 PTY 출력이다. 꺼져 있으면 `EngineRef::make_waker`(`src/runtime/engine/engine_access.rs`)가 터미널마다 engine 기본 waker를 준다.
  - 전체 대상 깨움은 터미널 출력이 아닌 루프 깨움에도 쓴다. engine 기본 waker와 플러그인 default waker가 이 깨움이다. 이 깨움들 자체는 터미널 내용을 바꾸지 않으므로, 같은 처리에 새 PTY 출력이 없으면 출력 surface 목록이 비고 보이는 surface 판정으로는 창을 다시 그리지 않는다. 다른 깨움과 합쳐져 새 PTY 출력이 함께 처리되면 그 출력은 위 규칙대로 창을 다시 그린다. 깨움 뒤의 처리가 화면을 바꾸면 아래처럼 각자의 경로로 창을 dirty로 만든다.
    - 플러그인 수신 스레드는 받은 줄마다 default waker를 부른다(`crates/tasty-host-plugin/src/process.rs`, `crates/tasty-host-plugin/src/process/connect.rs`). 수신 결과는 about_to_wait의 플러그인 처리가 다시 그린다(아래 host call 규칙과 surface frame·팝업·배너·intent 처리).
    - 에이전트 자식 회신(`src/adapters/ipc/handler/remote/agent_children.rs`), 원격 surface 읽기(`src/adapters/ipc/handler/structure/surface/remote_read.rs`), attach 클라이언트에 HTML 응답을 보내는 쪽(`src/remote/html_http_host.rs`), attach 구독 전송의 예산 소진 뒤 후속 처리(`src/remote/subscription.rs`)는 루프를 깨워 응답·전송을 이어 간다. 이 창의 화면을 바꾸지 않는다.
    - 본문 ACK 뒤 CR 제출(`src/runtime/terminals/pending_submit.rs`)은 루프를 깨워 제출을 진행한다. 깨움 자체는 화면을 바꾸지 않고, 제출 뒤 터미널 출력은 PTY 출력 경로로 다시 그린다.
    - attach 쪽(`src/app/attach/attach_client/html/http.rs`, `src/app/attach/attach_client/html/viewer.rs`, `src/app/attach/attach_client/output.rs`, `src/app/attach/attach_client/pending.rs`, `src/app/attach/attach_client/connection.rs`)과 attach mirror 본문 webview의 자원 요청·폐기 알림(`src/app/webview/webview_sync/construction.rs`의 `EntryResponseSource::with_notify`)은 루프를 깨운다. 이어지는 attach poll과 attach HTML viewer 동기화가 `AttachMirror` 유발원으로 창을 다시 그린다.
    - native webview 준비·reload 교체·trust 확인(`src/app/webview/webview_sync.rs`, `src/app/webview/webview_sync/construction.rs`의 `PendingNative::poll`)은 완료 콜백이 결과를 저장하고 engine 기본 waker만 부른다. 결과는 redraw 안의 `webview_sync::synchronize`가 꺼내므로, global drain은 대기 작업이 있는 창을 다시 그린다(`webview_sync::awaits_webview_work`). 대기는 준비 중인 webview, reload 교체를 기다리는 HTTP webview, 그 세션에 꺼내지 않은 trust 요청이 있는 HTTP webview다. 로드·reload·trust가 모두 끝난 창은 대기가 아니다. 다만 프로세스 공용 trust probe(`src/host_api/webview/http_native/trust.rs`)가 진행 중이면 어느 창의 일인지 가릴 수 없어, 그동안은 HTTP webview가 있는 창을 모두 대기로 센다. 이 깨움을 쓰는 것은 Linux(GTK)뿐이라 다른 OS에서는 이 판정이 항상 거짓이다.
  - 플러그인 host call은 창 하나를 dirty로 만든다. host call 기본 분기는 응답만 보내고 자체 dirty가 없기 때문이다. 대상 경로는 셋이다. `process_plugin_ipc_calls`(`src/app/dispatch/plugin_ipc.rs`)가 대기열에서 호출을 꺼냈을 때, IPC 회차가 요청 게이트(writer·권한 결과)에 보류했던 호출을 재개했을 때(`advance_request_gates`, `src/app/requests_in/ipc.rs`), 원격 행 연결을 기다리던 호출을 재개했을 때(`advance_row_waits`, `src/app/attach/auto_attach/row_use.rs`)다. 재개 사실은 `App::plugin_calls_resumed`에 남고 같은 회차의 플러그인 처리 뒤 판단이 가져간다. 플러그인 호출에는 창이 정해져 있지 않아 안내와 같은 대체 규칙(`notice_window_mut`, `src/app/window_access.rs`)으로 고른다. focused 창이 Main이면 그 창이고, 포커스가 설정·플러그인 창 같은 모달 View에 있으면 첫 Main 창이다. 유발원은 CLI 요청 처리 뒤와 같은 `Interactive`라 입력 상한(`performance.input_redraw_fps`)을 거친다. CLI 요청 처리 뒤에는 focused Main 창만 다시 그린다.
- 실행 중 표시처럼 출력으로 바뀌는 사이드바·탭 표시는 이 dirty에 기대지 않는다. busy 집합이 바뀌면 `poll_busy_states`(`src/app/ticks/busy.rs`)가 따로 창을 다시 그린다. 프로세스 종료처럼 구조를 바꾸는 이벤트도 각자의 후속 처리에서 창을 dirty로 만든다.
- attach mirror 출력은 이 규칙 밖이다. mirror 갱신은 `AttachMirror` 유발원으로 따로 dirty를 만든다.

egui 지연 repaint 는 repaint 콜백(`src/gfx/gpu.rs`)이 창마다 하나의 예약 시각만 유지해 보낸다. 아직 오지 않은 더 이른 예약이 있으면 같은 프레임에서 반복되는 요청을 보내지 않고, 더 이른 요청만 예약을 앞당긴다(`src/gfx/gpu/delayed_repaint.rs`). App 은 그 시각까지 남은 시간을 창별 일회성 타이머로 등록하고(`src/app/ticks/egui_repaint.rs`), 발화하면 즉시 요청과 같은 경로로 창을 다시 그린다. 그래서 툴팁 표시 지연, modifier-hint 표시 지연처럼 입력 없이 시간이 지나야 바뀌는 egui 화면이 제때 그려진다. 지연 요청이 없는 유휴 상태에서는 깨움이 늘지 않는다. UI 입력란 커서는 깜박이지 않는다. 호스트는 `tasty_egui_theme::apply_theme_to_egui` 가, 플러그인 egui-mesh 컨텍스트는 SDK 의 `EguiMeshCore` 가 `text_cursor.blink` 를 끈다. 깜박이면 포커스된 입력란이 있는 동안 0.5초마다 프레임을 그리고, 플러그인은 그때마다 호스트와 프레임을 주고받는다. 캐럿 모양 규칙은 [테마](../design/systems/theme.md#애니메이션과-스크롤)에 있다.

입력과 출력의 상한을 나누는 이유는 반응성이다. 입력 기인 프레임은 출력 상한에 묶이지 않으므로 출력이 많아도 타이핑·클릭 반응이 늦어지지 않는다. 키 입력의 에코는 PTY 출력으로 돌아오므로 출력 경로에서 다시 가른다. 해당 surface 의 마지막 활동 출력이 busy 판정의 입력 에코 구간(`last_input_at <= last_activity_at <= last_input_at + INPUT_ECHO_WINDOW`, 200ms, [busy 표시](../design/policies/busy-indicator.md) (3))에 있으면 `InputEcho` 다. 판정은 busy 와 같은 술어 `Terminal::last_output_is_input_echo`(`crates/tasty-terminal/src/accessors.rs`)를 쓴다. 상태 락이 사용 중이면 에코로 보지 않는다. targeted PTY polling 을 끈 전역 출력 처리(surface ID 없음)도 같은 술어를 쓴다. 이번 처리에서 새 출력이 있었던 surface 목록(`TerminalStore::process_all` 반환값)을 받아, 보이는 출력 surface가 있는 창만 분류한다. 그중 하나라도 에코면 그 창을 `InputEcho` 로, 아니면 `TerminalOutput` 으로 표시한다(`RepaintSource::for_output`). 보이는 출력 surface가 없는 창은 native webview 대기가 있을 때만 `TerminalOutput` 으로 표시하고, 그 밖에는 표시하지 않는다(위 global drain 항목). 숨은 대상이 보이게 되는 첫 프레임(탭·workspace 전환)은 그 전환 조작의 `Interactive` 요청이 그린다.

### 상한값

상한은 프레임 사이 최소 간격이다. 유발원마다 다음 간격을 쓴다.

| 간격 | 설정 키 | 기본값 | 대상 |
|---|---|---|---|
| 입력 상한 | `performance.input_redraw_fps` | 60 | `Interactive`, `InputEcho` |
| 출력 상한 | `performance.output_redraw_fps` | 30 | `TerminalOutput` |
| 모니터 간격 | 없음 | 모니터 주사율 | `EguiAnimation`, `AttachMirror` |

- 값은 15 / 30 / 60 / 120 / 144 / 240 / `-1`(무제한) 중 하나다(`tasty_settings::REDRAW_FPS_CHOICES`). 설정 파일을 읽을 때 목록 밖 값은 기본값으로 정규화하고 warn 로그를 남긴다. 실행 중 설정 적용 요청의 목록 밖 값은 `Settings::validate_runtime` 이 거절한다.
- 적용값은 min(설정값, 창이 있는 모니터 주사율)이다. 모니터 간격보다 짧은 간격으로는 그리지 않는다. 저장 값이 모니터 주사율보다 커도 값은 그대로 두고 적용만 제한한다.
- 무제한(`-1`)은 출력·입력 모두 모니터 간격이다. 주 surface 는 Mailbox present 를 우선 고르므로 present 가 주사율에서 멈춘다고 기대할 수 없어 게이트가 간격을 지킨다.
- 마지막 present 로부터 간격이 이미 지났으면 바로 그린다. 그래서 쉬던 창의 첫 입력은 기다리지 않는다.
- 미룬 요청 중에 입력 기인 요청(`Interactive`·`InputEcho`)이 있으면 그 프레임 전체가 입력 상한 시각에 그려진다. 출력이 먼저 미뤄져 있었어도 입력 상한 시각으로 옮긴다. 출력 요청이 이미 승인돼 `request_redraw` 를 발행한 뒤 그 redraw 를 처리하기 전에 입력이 합류해 미뤄졌다면, `RedrawRequested` 처리(`ViewBase::ready_to_draw` → `RepaintGate::holds_mixed_frame`)가 그리지 않고 dirty 와 미룬 예약을 그대로 둔다. 그 프레임은 입력 상한 시각의 WaitUntil 깨움이 그린다. 표면 복구 대기는 이 판정과 따로 `ViewBase::ready_to_draw`가 먼저 묻는다([표면 복구](#표면-복구)).
- 설정은 창 View 가 들고 있지 않으므로 부팅(`src/app/startup/boot_machine.rs`)과 설정 적용(`apply_settings_after_structure`)이 `install_redraw_caps` 로 프로세스 공유값을 갱신하고, 게이트가 요청마다 읽는다. 그래서 실행 중 설정 적용 경로로 값이 바뀌면 열린 창 전부가 다음 요청부터 새 값을 쓴다. agent·debug 설정 적용은 `SettingsUpdated` → `cascade_settings_updated`로, 설정 창 Save 는 모달을 닫을 때(`src/app/modal.rs`) `cascade_settings_updated`를 직접 불러 들어오고, 둘 다 `apply_settings_after_structure`에 합류한다.
- 두 설정은 설정 창 Terminal › Frame rate 에서 바꾸며 Save 하면 바로 적용된다. 설정 파일(`~/.tasty/config.toml` 의 `[performance]`)을 직접 고치면 실행 중인 Tasty 는 이 파일을 다시 읽지 않으므로 재시작해야 적용된다.

모니터 간격은 **모니터가 보고하는 주사율**(`MonitorHandle::refresh_rate_millihertz()`)에서 구한다. 5 초 TTL 로 재조회하므로 창을 다른 모니터로 옮기면 따라간다. 보고값이 없으면 60Hz 폴백, 상식 범위를 벗어나면 24~480Hz 로 clamp 한다. 모니터 간격에 고정 상수를 쓰지 않는 이유는 그 상수가 고주사율 환경에서 **오히려 상한**이 되기 때문이다. 설정 화면에 보일 선택지는 연결된 모니터 중 가장 높은 주사율(반올림 Hz) 이하의 값과 무제한이다(`tasty_settings::redraw_fps_choices`). 주사율을 보고하지 않는 모니터는 한 대씩 60Hz로 센다(`tasty_settings::max_refresh_millihertz`). 그래서 50Hz 모니터와 보고 없는 모니터가 함께 있으면 60 fps까지 보인다. Frame rate 섹션(`src/view/settings/ui/tabs/frame_rate.rs`)은 그 섹션을 그리는 프레임마다 설정 창의 `Window::available_monitors()`로 이 목록을 다시 만든다. 저장 값이 가장 빠른 모니터보다 높으면 값을 바꾸지 않고 무제한 앞 숫자 순서 자리에 "above monitor" 라벨로 끼워 선택해 둔다(`tasty_settings::redraw_fps_options`, 표기까지 만드는 쪽은 `redraw_fps_rows`). 섹션 본문은 갤러리 견본과 같은 `tasty_ui_widgets::frame_rate_section`이 그린다.

상한 상태는 `ViewBase` 필드라 **창마다 독립**이다.

### 미뤄진 요청은 반드시 되살아난다

게이트는 `request_redraw()` 를 미룰 뿐 `dirty` 를 지우거나 요청을 버리지 않는다. 미뤄진 요청의 만기 시각은 `about_to_wait`(`drive_deferred_repaints`)이 `ControlFlow::WaitUntil` 로 재예약하며, 만기 tick 에서 `request_redraw()` 를 발화한다. 이 재예약이 유일한 복구 경로다 — 빠뜨리면 아무 이벤트도 오지 않는 순간에 그 프레임이 영영 오지 않는다. 예외는 [동기화 출력 보류](#동기화-출력-보류) 중인 surface의 출력만 미룬 요청이다. 그 요청은 블록 종료나 보류 마감이 다시 내므로 만기 때 건너뛴다.

`dirty` 를 **억제하지 않는** 것은 계약이다. attach 서버의 원격 mirror 중계가 `dirty` 프레임에 종속돼 있어, 프레임을 없애면 원격 사용자 화면이 갱신되지 않는다. 상한은 요청 간격만 늦추고 프레임 자체는 계속 흐르게 한다.

### 동기화 출력 보류

DEC 2026 동기화 출력(`CSI ? 2026 h` … `CSI ? 2026 l`) 블록 안이면 surface 지정 처리는 보이는 surface의 redraw를 요청하지 않는다(`crates/tasty-view/src/sync_hold.rs`, `ViewBase::mark_block_output`). 안전 상한이 지난 블록은 예외다(아래 "안전 상한"). 전체 처리는 블록 상태를 읽지 않으므로, 이 절에서 보류를 걸고 푸는 출력은 모두 지정 처리의 출력이다. 보류는 그 출력의 유발원과 관계없이 적용된다. 입력 에코로 분류된 출력(`InputEcho`)도 블록 안이면 보류된다. PTY 읽기가 블록 중간에서 끊겨도 그 출력이 반쯤 갱신된 화면으로 프레임을 열지 않게 하기 위해서다. 판정은 출력 처리를 마친 뒤 그 surface의 `Terminal::synchronized_output_block()`을 읽어 한다. 블록 밖이면 `None`이고, 블록 안이면 블록 세대를 돌려준다. 세대는 모드가 꺼진 상태에서 켜질 때마다 하나씩 오르는 값이다.

- **dirty는 세운다.** 보류는 그 surface 출력이 내는 요청만 막는다. 사용자 입력(`Interactive`)·다른 surface 출력·egui·attach mirror가 연 프레임은 그대로 그리고, mirror 중계도 그 프레임에서 계속된다.
- **블록 종료**: 블록이 끝난 상태의 출력(`2026 l`을 포함한 출력)이 오면 보류를 풀고 그 출력의 유발원(입력 에코면 `InputEcho`, 아니면 `TerminalOutput`)으로 요청한다. 그래서 블록을 끝낸 입력 에코는 입력 상한을, 그 밖의 출력은 출력 상한을 따른다. RIS(`ESC c`)도 블록을 끝낸다.
- **블록 경계**: 출력 묶음 하나가 블록을 끝내고 다음 블록을 시작하면(`2026 l` 뒤 `2026 h`) 처리 뒤 모드는 켜진 채로 읽힌다. 그래서 surface마다 마지막에 본 세대를 기억하고, 세대가 바뀌면 이전 블록의 보류와 만료 기록을 버린다. 새 블록은 처음부터 보류하고 마감도 새로 정한다.
- **안전 상한**: 블록에 들어간 첫 출력부터 `SYNC_HOLD_LIMIT`(150ms)이 지나면 출력이 더 오지 않아도 그 시점 grid를 그린다. 마감은 `RepaintGate`의 지연 슬롯과 따로 두고 `drive_deferred_repaints`가 WaitUntil에 합친다. 지연 슬롯은 아무 present에서나 비워지므로 같은 슬롯에 두면 다른 프레임 하나로 마감 깨움이 사라진다. 마감으로 그린 surface는 블록이 끝날 때까지 다시 보류하지 않는다. 블록 중에 멈춘 앱의 출력은 평소처럼 그린다.
- **숨은 surface**: 보류 기록은 그 창에 보이는 surface의 것만 둔다. `drive_deferred_repaints`는 마감을 처리하기 전에, 탭 전환 등으로 보이지 않게 됐거나 없어진 surface의 기록을 지운다(`MainView::forget_hidden_sync_holds`). 그래서 숨은 surface의 마감은 dirty도 redraw도 만들지 않는다. 숨은 surface의 출력은 원래 redraw를 요청하지 않는다. 다시 보이면 전환 프레임이 그 surface를 그리고, 그 뒤 블록 출력은 처음부터 다시 보류한다.
- **미룬 요청의 소유**: 게이트가 미룬 요청이 모두 지금 보류 중인 surface의 출력이면, 만기돼도 그리지 않는다. 블록 시작 직전 출력이 미룬 요청이 블록 중간에 만기되어 중간 상태를 그리는 것을 막는다. 다른 원인이 하나라도 섞였으면 그린다. 그 surface는 블록 종료나 마감에서 다시 요청한다.
- **한계**: 렌더러는 grid를 직접 읽으므로, 다른 원인이 연 프레임에서는 동기화 중인 surface의 블록 중간 상태가 보일 수 있다. 블록 동안 직전에 그린 상태를 유지하려면 surface 단위로 그린 결과를 보존해야 한다. attach mirror 출력(`AttachMirror`)도 보류하지 않는다.

### 왜 present 층이 아니라 요청 층인가

`present_mode` 는 `Mailbox` 가 가능하면 `Mailbox`, 아니면 `Fifo` 다(`src/gfx/gpu.rs`, 선택 결과를 `info!` 로 남긴다). `Fifo` 로 고정하면 상한은 서지만 **모든** 리페인트에 최대 한 프레임의 present 블록이 실려 입력 반응성이 함께 나빠진다. 게다가 가상 디스플레이(xrdp 계열)에는 하드웨어 vblank 가 없어 `Fifo` 가 실제로 프레임을 묶어 준다는 보장도 없다. 요청 층에서 걸면 유발원별로 갈라 처리할 수 있어 반응성을 지키면서 초과 프레임만 없앤다.

원격 데스크톱 경유에서 이 상한이 특히 중요한 이유는 프레임당 비용이다. GPU 스캔아웃 경로가 없어 present 마다 GPU→CPU readback → X11 `PutImage` → 서버측 재인코딩을 타므로, 해당 경로에서는 프레임당 화면 전체(1920×1080×4B ≈ 8MB)의 전송 비용이 생긴다. 주사율을 넘겨 그린 프레임은 화면에 나타나지 못한 채 그 비용만 물고 버려진다.

## 성능 측정

GPU 렌더 파이프라인(단일 render pass batching + multi-page atlas — 이 문서 위 절들)이 surface 수·글리프 다양성 증가에 따라 *폭발하지 않는지* 를 실측하는 방법.

핵심 질문 둘: (1) draw call 수가 `O(surface)` 선형에 머무는가, (2) `terminals_ms` 가 surface 수에 따라 폭증하지 않는가.

### 측정 segment (`src/gfx/gpu.rs::render()`)

`Instant` 로 단계별 시간을, `CellRenderer` 카운터로 atlas/draw 통계를 잰다. 단계별 시간은 `src/gfx/gpu/frame_timing.rs::FrameBreakdown` 한 값에 모인다. 모든 시간은 CPU 벽시계다. GPU가 명령을 실제로 실행한 시간이 아니며 GPU timestamp query는 쓰지 않는다. 제출 뒤 GPU 실행이 늦으면 그 대기는 다음 프레임의 `acquire_ms`나 `present_ms`에 나타난다.

| 변수 | 의미 |
|------|------|
| `terminals_ms` | `begin_frame` + N×`append_terminal_viewport` + `flush_buffers` + `render_all`. 핵심 영역 |
| `terminals_build_ms` | `terminals_ms` 중 인스턴스를 쌓는 구간. `prepare_terminals` 첫머리(테마·ANSI 팔레트 조회 전)에서 시작해, 마지막 `append_terminal_viewport` 뒤 바뀐 칸 집계를 마무리하는 `finish_change_frame()`까지다. 바뀐 칸 집계가 켜진 프레임은 칸 서명 계산과 직전 프레임 비교를 포함한다 |
| `terminals_submit_ms` | `terminals_ms` 중 `flush_buffers`(업로드)·`render_all`(draw 기록)·제출 |
| `acquire_ms` | `surface.get_current_texture()` 대기. 창이 보이지 않거나 compositor가 늦으면 여기서 기다린다 |
| `overlay_acquire_ms` | WebView 오버레이 창의 `get_current_texture()` 대기. 오버레이가 없으면 0이고 `acquire_ms`에 들어가지 않는다(`other`에 들어간다) |
| `egui_frame_ms` | egui UI 실행(`run_egui_frame`) |
| `post_egui_ms` | egui 프레임 뒤 처리. 프레임마다 부르는 `tasty_egui_theme::apply_theme_to_egui`와 터미널 글꼴 갱신이 여기에 들어간다 |
| `tessellate_ms` / `clear_ms` / `egui_pass_ms` / `present_ms` | egui 도형 분할, 화면 영역 산출과 텍스처 뷰 생성, egui pass(mesh 팝업 포함), 화면 캡처 처리와 present |
| `gpu_total_ms` | 일반 프레임 전체. 터미널 준비와 제출 사이의 acquire 시간은 별도로 센다 |
| `other` | `gpu_total_ms`에서 나머지 구간 합을 뺀 값. 글꼴 갱신, mesh surface·WebView 오버레이·배너 합성처럼 따로 재지 않는 구간이다. 이 값이 크면 계측하지 않은 구간이 느린 것이다 |
| `draw_calls_total` | `RenderPass::draw()` 호출 수(`set_pipeline`/`set_scissor_rect` 별도; 장식이 있는 surface마다 밑줄과 취소선·윗줄에 각각 최대 1회 추가) |
| `surfaces` | 활성(bg/glyph range 비어있지 않은) surface 수 |
| `atlas_evictions` | 누적 페이지 eviction(단조 증가 — *전후 차이* 가 의미) |
| `atlas_active_pages` / `atlas_entry_count_sum` | 마지막 sample 의 절대치(percentile 아님) |
| `bg_instances` / `glyph_instances` | 그 프레임에 쌓은 터미널 bg·glyph 인스턴스 수 |
| `changed_surfaces` | 터미널 내용 revision(`ContentCut.revision`)이 직전 프레임과 다르거나 직전 프레임에 그리지 않은 surface 수 |
| `changed_cells` | 칸 좌표별 (문자열, 속성, 적용된 색) 서명이 직전 프레임과 다른 칸 수. 커서·선택·검색·링크·조합 중 글자 같은 덮개도 서명에 들어가므로 커서가 옮겨 가면 두 칸이 바뀐다. 격자 크기가 바뀌었거나 처음 그린 surface는 모든 칸을 센다 |
| `changed_instance_bytes` | surface별로 같은 순번 인스턴스끼리 비교해 바이트가 다른 인스턴스와 늘거나 준 인스턴스의 바이트 합. 업로드를 줄일 수 있는 양의 추정치다. glyph 인스턴스에는 atlas 좌표가 들어 있어 내용이 같아도 eviction 뒤에 달라지므로 바뀐 칸 수와 따로 센다 |

바뀐 칸은 인스턴스가 아니라 서명으로 센다. 칸 하나가 내는 인스턴스 수는 글리프·선·커서 덮개에 따라 달라지기 때문이다. 서명은 `crates/tasty-cell-renderer/src/renderer/change_track.rs`가 렌더러와 같은 칠 함수(`paint_cell`)로 격자를 한 번 더 훑어 만든다. 이 계산과 직전 프레임 사본은 바뀐 칸 집계가 켜진(`tasty::gfx::perf` trace) 프레임에서만 한다. 꺼진 프레임은 보관한 사본도 버린다.

redraw 콜백 안이지만 `render()` 밖인 구간은 `src/app/frame/view_frame.rs`에서 따로 잰다.

| 변수 | 의미 |
|------|------|
| `prepare_ms` | 공용 목록 동기화(`sync_shared_lists`)와 `prepare_redraw` |
| `mesh_relay_ms` | 구독 중인 mesh surface 중계(`relay_subscribed_mesh`) |
| `webview_sync_ms` | WebView 동기화와 오버레이 host 맞춤 |

### perf 로그 활성화

`src/gfx/perf.rs::PerfAggregator` 가 `WINDOW = 300` 프레임 ring buffer 를 모아 `DUMP_EVERY = 300` 마다 p50/p99/max 한 줄을 dump 한다.

- log target: `tasty::gfx::perf` (본체 기본 필터에서 비활성).
- 활성: `TASTY_LOG=tasty::gfx::perf=info` — 본체가 읽는 변수는 `TASTY_LOG` 다([crash-diagnostics](crash-diagnostics.md)).
- 켜짐 판단: 스위치가 둘이다. 둘 다 `tracing::enabled!`로 이 target의 해당 수준이 어느 출력 층에든 나가는지를 본다.
  - 구간·잠금 시간: `crate::gfx::perf::enabled()`, `tasty::gfx::perf` info. debug 빌드는 파일 로그 층이 debug 이상을 받으므로 늘 켜져 있다. 꺼져 있으면 프레임·redraw 표본을 보관하지 않고 300프레임 집계·정렬·줄 생성도 하지 않는다.
  - 바뀐 칸 집계: `crate::gfx::perf::changes_enabled()`, `tasty::gfx::perf` trace(`TASTY_LOG=tasty::gfx::perf=trace`). 칸 서명과 직전 프레임 사본은 이때만 만든다. debug 빌드의 기본 파일 필터에서는 꺼져 있다. 칸 서명 계산은 표시용 프레임을 확보하고 터미널 잠금을 푼 뒤에 수행한다. 그 비용은 `terminals_build_ms`와 `gpu_total_ms`에 포함된다. 잠금 줄의 `view`는 표시할 행과 모드를 읽는 구간을 포함한다. trace는 프레임마다 `frame_sample` 줄도 남긴다.
  - 계측이 꺼졌을 때의 비용은 release 빌드에서 잰다.
- 프레임 줄: `perf n=300 surfaces=10 draws=20 terminals_ms p50=… p99=… max=… gpu_total_ms p50=… p99=… max=… acquire_ms p50=… p99=… max=… atlas_evictions=… atlas_pages=… atlas_entries=…` 뒤에 `terminals_build_ms`·`terminals_submit_ms`·`egui_frame_ms`·`post_egui_ms`·`tessellate_ms`·`clear_ms`·`egui_pass_ms`·`present_ms`·`overlay_acquire_ms`가 각각 `p50=… p99=…`로, `bg_instances`·`glyph_instances`가 `p50=… p99=… max=…`로 이어진다. 끝은 `changes_n=<계측한 프레임 수> changed_surfaces p50=… p99=… max=… changed_cells … changed_instance_bytes …`이고, 창 안에 계측한 프레임이 없으면(info로만 켠 경우 포함) `changes=untracked`다.
- redraw 줄: 같은 시점에 `perf_redraw n=… prepare_ms p50=… p99=… max=… mesh_relay_ms … webview_sync_ms …`. 모집단은 최근 300번의 메인 창 redraw 콜백이다. 렌더를 건너뛴 콜백도 들어가므로 `n`이 프레임 줄과 다를 수 있다.
- 잠금 줄: 같은 시점에 `perf_lock ingest n=… wait_us mean=… max=… hold_us mean=… max=… view n=… …`. TerminalState 잠금을 PTY reader가 출력을 넣을 때(`ingest`, `TerminalIngest::on_bytes`)와 소비자가 화면 한 컷을 읽을 때(`view`, `Terminal::with_view`) 기다린 시간과 잡고 있던 시간이다. `crates/tasty-terminal/src/lock_timing.rs`가 같은 켜짐 판단(`tasty::gfx::perf` info)으로 잴 때만 시각을 읽는다. 곳마다 횟수·합·최댓값을 한 Mutex에 묶어 한 dump가 같은 표본 집합의 세 값을 읽는다. 이 Mutex는 TerminalState 잠금을 놓은 뒤에 잡으므로 기록 비용은 보유 시간에 들어가지 않는다. 표본이 없는 곳은 `n=0 wait_us mean=none max=none hold_us mean=none max=none`이다. 값은 직전 dump 뒤의 프로세스 전체 누계(모든 터미널·모든 창)이므로 창이 여럿이면 먼저 dump한 창의 줄이 그 누계를 가져간다. 백분위가 아니라 평균과 최댓값이다.
- IPC 회차: 메인 스레드가 IPC 명령 처리에 쓴 시간은 `TASTY_LOG=tasty::ipc::perf=info`의 `ipc_rounds` 줄이다([IPC 서버](../architecture/ipc-server.md#dispatch-회차-예산)). 모집단은 명령을 처리한 최근 300회차다.
- 프레임마다 TRACE `frame_sample`(`TASTY_LOG=tasty::gfx::perf=trace`)이 위 프레임 값을 필드로 낸다. 바뀐 양을 재지 않은 프레임은 `changes_tracked=false`다.

### 두 집계 줄의 모집단

perf 줄과 repaint 줄은 모집단이 다르므로 한 줄의 수치를 다른 줄의 수치로 나누지 않는다.

- `perf` 줄(`tasty::gfx::perf`)은 perf가 켜진 동안 메인 창 일반 렌더가 present에 성공한 최근 300개 표본이고, 그런 표본 300개마다 한 번 나온다. 전체화면 무대 프레임, 보조 창(설정·종료·플러그인·프리셋), acquire에 실패한 시도는 표본에 들어가지 않으므로 `perf`의 `n`·출력 주기는 `repaint` 줄의 `present`나 `gpu_stats`의 `presents`와 다를 수 있다. 표본(메인 창 일반 렌더의 성공한 present)이 초당 10개 쌓이면 30초마다, 60개 쌓이면 5초마다 나오고 각 줄이 덮는 시간이 다르다. 전체화면 무대만 그리는 동안에는 표본이 늘지 않으므로 이 주기로 나오지 않는다. 유휴 창에서는 다음 줄이 오래 나오지 않는다.
- `repaint` 줄(`tasty::view::repaint`)은 창마다 직전 줄 뒤 실제로 지난 구간의 요청·present·유발원별 프레임 수다. 요청이나 present가 들어올 때만 경과를 확인해 1초 이상 지났으면 줄을 내므로 구간이 1초보다 길 수 있고, 줄 머리의 `repaint <경과 초>s`가 그 길이다. 초당 프레임 수는 `present`를 그 경과 초로 나눈 값이다.
- `perf_redraw` 줄은 최근 300번의 메인 창 redraw 콜백이고(렌더를 건너뛴 콜백 포함), `perf_lock` 줄은 직전 dump 뒤 프로세스 전체 누계이며, `ipc_rounds` 줄은 명령을 처리한 최근 300회차다.

### 렌더 때문에 밀린 창 이벤트 추정 (loop 표본)

새 IPC 없이 debug 빌드의 콜백 표본(`TASTY_DEBUG_LOOP_SAMPLES`, 형식은 [종료 순서](../architecture/shutdown-sequence.md)의 "Writer 종료 시간과 콜백 원시 표본" 절)으로 계산한다. 표본에는 이벤트가 OS에 도착한 시각이 없으므로 대기 시간의 상한만 구한다.

1. 측정할 동안 `TASTY_DEBUG_LOOP_SAMPLES=<출력 파일>`로 격리 debug 인스턴스를 띄우고 정상 종료해 파일을 받는다. `dropped`가 0이 아니면 앞부분이 빠진 표본이라 함께 적는다.
2. `samples`를 `start_ns` 순서로 정렬한다. site 3은 redraw, site 2는 window event 콜백이다.
3. site 3 표본 R 바로 다음에 시작한 콜백이 site 2 표본 W이고 `0 <= W.start_ns - R.end_ns`이고 그 값이 작으면(예: 200µs 미만) W는 R이 끝나기를 기다렸을 수 있는 이벤트다. 이 쌍마다 `R.end_ns - R.start_ns`가 W가 렌더 때문에 기다린 시간의 상한이다. 하한은 0이다(이벤트가 R이 끝나기 직전에 왔을 수 있다). 값이 음수인 W는 R 안에서 시작한 중첩 콜백이므로 쌍에서 뺀다.
4. 쌍의 수를 전체 site 2 표본 수와 함께 적고, 상한 분포의 p50/p99/max를 낸다. site 2는 입력 외의 창 이벤트도 포함하므로 입력만 따로 볼 수는 없다. 중첩 콜백은 구간이 겹치므로 합산하지 않는다.

예(`jq`로 3단계까지): `jq '[.samples | sort_by(.start_ns) | . as $s | range(1; length) | select($s[.-1].site == 3 and $s[.].site == 2 and (($s[.].start_ns - $s[.-1].end_ns) | . >= 0 and . < 200000)) | ($s[.-1].end_ns - $s[.-1].start_ns) / 1e6]' <출력 파일>` 은 쌍마다 상한(ms) 목록을 낸다.

### 재현 시나리오 (`scripts/bench/`)

| 스크립트 | surface | 부하 | 핵심 관찰 |
|----------|---------|------|-----------|
| `perf-10-surfaces.sh` | 10 (split 9회) | 각 surface 에 `seq 1 5000 → echo` | `terminals_ms`/`draw_calls_total` 의 surface-scaling |
| `perf-cjk-atlas.sh` | 4 | CJK(한자/히라가나/한글) 대량 unique 코드포인트 | `atlas_evictions` delta + `atlas_pages` |
| `wasm-vs-process.sh` | — | WASM SDK vs 프로세스 plugin 비교 | plugin 런타임 오버헤드 |

- env: `PERF_DURATION_SECS`(기본 60), `PERF_PROFILE`(`release` 기본 / `dist` = full LTO, ~3.5× 빌드), `PERF_LOG_DIR`(perf 로그 위치, 기본 OS 임시 디렉토리 아래 `tasty-bench/` = `${TMPDIR:-/tmp}/tasty-bench`). `wasm-vs-process.sh` 의 csv 위치는 `BENCH_OUT_DIR`(같은 기본값). 회귀 측정은 동일 프로필 안에서.
- 스크립트는 `cargo run` 기동 → `tasty list info` 폴링으로 ready 대기 → `tasty split` 으로 surface 늘림 → 입력 주입 → perf 로그 마지막 샘플 추출. 두 perf 스크립트는 로그 필터 `warn,tasty::gfx::perf=info`를 `TASTY_LOG`로 넘긴다. 출력 로그 경로는 각 스크립트 상단 `LOG_DIR` 참조.
- CJK 시나리오의 fallback 폰트 부재 사전 점검(`font fallback missing|no glyph for codepoint` grep → abort)은 무효다 — 그 문구와 `tasty::font` target 을 내는 코드가 없어 절대 abort 하지 않는다.

### 회귀 임계값

- `gpu_total_ms > 30.0`인 프레임을 느린 프레임으로 센다(`SLOW_RENDER_MS`, `src/gfx/gpu/frame_timing.rs`). 경고는 프레임마다 내지 않는다. 메인 스레드가 파일 로그에 동기로 쓰므로 프레임마다 쓰면 로그 크기와 메인 스레드 I/O가 함께 늘기 때문이다.
  - **구간 요약**: 첫 느린 프레임에서 60초 구간(`SUMMARY_WINDOW`)을 열고, 구간이 끝난 뒤 처음 렌더하는 프레임에서 warn 한 줄을 낸다. `slow gpu render summary: <느린 프레임 수> frames over 30ms in <구간 초>s; worst <최대 ms>ms [<최대 프레임의 분해>]; item max [<항목별 최대>]`. 렌더가 멈춘 동안에는 요약이 나오지 않고 다음 렌더 때 나온다. 그래서 구간 길이가 60초보다 길게 찍힐 수 있다. host가 종료되면 마지막 구간의 요약은 남지 않는다.
  - **즉시 경고**: 1000ms 이상인 프레임(`IMMEDIATE_RENDER_MS`)은 요약을 기다리지 않고 바로 `slow gpu render: <총합>ms [<분해>]` 한 줄을 낸다. 이 프레임도 구간 요약에 들어간다.
  - **분해 항목**: `layout, acquire, egui_frame, post_egui, platform_output, tessellate, clear, terminals, egui_pass, present, other` 순서다. 각 값은 위 측정 segment 표의 뜻이며 항목 합은 총합과 같다(`other`가 나머지를 받는다). 표시는 소수 첫째 자리로 반올림하므로 표시된 값의 합은 총합과 조금 다를 수 있다.
- `draw_calls_total > 2 × surfaces` → batching 회귀 가능성(perf 로그 `draws` vs `surfaces` 비교).

### 범위 밖

RSS/GPU 메모리 profile, flamegraph, scrollback viewport scroll 부하(release IPC 비노출이라 GUI viewport scroll 트리거 불가 — debug IPC 필요), `cargo bench` harness/CI 자동 임계 검사, Windows PowerShell 포트(스크립트는 bash 전제)는 본 측정 범위 밖.

## 진단

- `draw_call_count()` / `active_surface_count()` — 프레임의 bg/glyph draw 수, 활성 surface 수.
- 프레임 타이밍 계측은 `src/gfx/gpu/frame_timing.rs`(구간 분해·느린 프레임 경고)와 `src/gfx/perf.rs`(perf 집계). `tracing::warn!` 은 위 "회귀 임계값"의 구간 요약과 즉시 경고만 낸다.
- 셀 색이 의심되면 debug 의 `debug.glyph_color`(렌더러가 push 하는 실제 RGBA) — [debug-ipc.md](debug-ipc.md).
- **이벤트 루프 stall 워치독** (`crates/tasty-platform/src/stall_watchdog.rs`, 전 빌드) — 반환하지 않는 콜백, `about_to_wait` 에 닿지 못한 iteration(`starved_iteration`), 처리할 IPC 명령이 남은 채 콜백 바깥에서 진행이 없는 구간(`outside_callback`)을 보고만 하는 관측 장치다. 원인을 확정하거나 복구하지 않는다. 정확한 판정은 `stall_watchdog.rs` 의 `should_report`, 보고 필드와 읽는 법·한계는 [크래시 진단](crash-diagnostics.md)의 "이벤트 루프 stall" 절을 따른다. debug 재현은 `tasty debug gpu-stall --ms N`이다([debug-ipc.md](debug-ipc.md)).
  - **메인 스레드를 의도적으로 막는 동기 호출은 `stall_watchdog::without_stall_watch(..)` 로 감싼다.** 두 번째 실행 실패를 알리는 OS `MessageDialog`처럼 "돌아오지 않는 것이 정상" 인 구간을 감싸지 않으면, 사용자가 선택에 5 초만 써도 `crash-reports/` 에 오탐 리포트가 남아 그 디렉토리가 신호를 잃는다.
- 리페인트 유발원별 요청 수 / 지연 수 / 실제 present 수는 1 초 창 dump: `TASTY_LOG=tasty::view::repaint=info`. 줄에는 모니터 간격(`cap`), 적용 중인 출력·입력 간격을 fps 로 환산한 값(`out_cap`·`in_cap`, 무제한이면 모니터 주사율), 유발원별 `통과+지연d`(`interactive`·`output`·`echo`·`egui`·`mirror`)가 있다(dev 빌드는 `~/.tasty-debug/debug-dev.log` 에 그냥 남는다). 요청이 많아도 실제 렌더가 합쳐졌는지를 이 한 줄로 구분한다. 줄 끝의 `drawn interactive=… output=… echo=… egui=… mirror=… none=…`은 그 창에서 그린 프레임을 연 유발원별 수다. 직전 present 뒤에 들어온 요청(통과·상한으로 지연·DEC 2026 동기화 보류 모두)의 유발원을 모아 두었다가 present 때 그 유발원마다 한 프레임을 센다(`crates/tasty-view/src/repaint/attribution.rs`). 보류된 출력은 상한 판정을 거치지 않아 `통과+지연d`에는 없고 `drawn`과 `gpu_stats` 누계에만 들어간다. 메인 창과 보조 창(설정·종료·플러그인·프리셋) 모두 present에 성공한 뒤에 센다. surface를 얻지 못해 present하지 않은 시도는 `present`와 유발원별 수에 들어가지 않고, 모아 둔 유발원은 다음 present에 센다. 여러 유발원이 한 프레임을 함께 열면 각각 세므로 합이 `present`보다 클 수 있고, 요청 없이 그린 프레임(OS redraw)은 `none`이다. 실패한 프레임의 유발원은 남아 있다가 재시도 present에 귀속되고, 재시도를 기다리는 동안 들어온 요청도 그 present에 귀속된다.
  - 이 줄은 요청이나 present가 있을 때만 확인하므로 아무 일도 없는 동안에는 `present=0` 줄이 나오지 않는다. 유휴 판정에는 `system.gpu_stats`(CLI `tasty list gpu-stats`)의 창별 `repaint` 누계를 두 번 읽어 차이를 본다. 조회 자체가 IPC 처리라 창을 다시 그리게 할 수 있으므로 두 조회 사이의 차이에서 조회가 만든 프레임을 구분해야 한다.
