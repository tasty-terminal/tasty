# 포트 (Ports)

- **Status**: Implemented
- **주체**: 로컬 사용자 (원격 접속 사용자는 mirror 로 동일 화면을 본다)
- **설계**: 없음
- **코드**: `src/adapters/ui/popup/kinds/port_scanner.rs`, `crates/tasty-portscan`
- **화면**: [아래 절](#화면)

## 목적

서버를 시작하기 전에 로컬 TCP 포트 번호를 저장하고, 도구 메뉴에서 **포트…**를 열 때마다 즐겨찾기의 현재 상태부터 본다. Tasty 터미널에서 시작한 프로세스와 컴퓨터 전체의 포트는 각각 별도 탭에서 찾고 주소를 복사한다.

## 내부 동작

### 스캔 상태 머신

Tasty 탭은 `port_scan`, 즐겨찾기와 전체 포트 탭은 `port_favorites_scan`을 쓴다. 각 슬롯은 `Idle → Loading → Ready | Failed`로 바뀐다. 보이는 탭의 슬롯이 Idle이면 조회한다. 즐겨찾기가 비어 있으면 첫 항목을 추가할 때까지 조회하지 않는다.

- 새 팝업은 항상 즐겨찾기로 열린다. 이전 시스템 조회가 끝났으면 다시 조회하고 진행 중이면 이어받는다. 본문 닫기와 Escape는 두 슬롯을 비운다. 바깥 클릭·제목줄 닫기·명령은 슬롯을 유지한다. 윈도우를 최소화했다 되돌리면 같은 팝업의 탭, 입력과 진행 중인 조회가 남는다.
- 새로고침과 재시도는 현재 범위를 다시 조회하고 다른 슬롯을 Idle로 돌린다. 요청마다 발급한 표가 현재 슬롯의 표와 일치해야 결과를 받으므로 늦은 응답이 새 결과를 덮지 않는다.
- 백그라운드 스레드가 스캔하고 mpsc 채널로 결과를 보낸다. 메인 루프가 매 프레임 poll 한다.
- OS 조회가 실패하면 빈 목록이 아니라 `Failed`가 된다. 권한이 없어 읽지 못한 개별 프로세스는 건너뛰고 나머지 결과를 보여준다.
- Linux는 `/proc/net/tcp`와 `/proc/net/tcp6` 가운데 하나라도 읽지 못하면 전체를 실패로 본다. 읽은 쪽만 보여주면 읽지 못한 쪽에서 LISTEN인 포트가 닫힌 것처럼 보이기 때문이다. IPv6를 끈 커널처럼 `tcp6` 파일이 없으면 IPv6 소켓도 없으므로 빈 표로 본다.

### 즐겨찾기 (favorites)

- 입력란은 앞뒤 공백을 뺀 뒤 ASCII 숫자로 쓴 1~65535만 받는다. `0080`은 80이다. Enter나 추가 버튼으로 저장한다. 빈 값은 등록할 수 없다. 잘못된 값은 입력란에 남고 아래에 이유가 나온다.
- 번호만 저장하면 라벨은 비어 있고 주소 칸에는 ‘모든 주소’가 보인다. 같은 번호를 다시 제출하면 입력과 목록은 그대로이고 중복 안내가 나온다. 새 항목은 끝에 추가하고 그 행까지 스크롤한다. 입력란을 비우고 포커스를 돌려준다.
- 표의 별은 주소와 번호가 일치하는 항목을 즉시 켜거나 끈다. 새 라벨은 프로세스 이름이며 모르면 비워 둔다. 예전에 저장한 주소와 라벨은 그대로 읽는다. 주소 항목과 번호 항목은 같은 번호로 함께 둘 수 있다.
- 휴지통은 해당 항목만 즉시 지운다. 다른 윈도우가 먼저 지웠더라도 되살리지 않는다. 다음 행의 휴지통으로 포커스를 옮기고 마지막 행을 지웠으면 앞 행, 목록이 비었으면 입력란으로 옮긴다. 모든 윈도우가 한 목록을 공유하고 재시작 뒤에도 유지한다.
- 판정에는 검색이나 상태 필터를 적용하지 않는다. 시스템 전체에서 번호 항목은 어느 IPv4·IPv6 주소든, 주소 항목은 그 주소에서만 TCP LISTEN 소켓이 있으면 **열림**이다. 성공적으로 조회했지만 LISTEN이 없으면 ESTABLISHED나 CLOSE_WAIT만 있어도 **닫힘**이고 항목은 남는다. 조회 도중에는 **확인 중…**, 오류가 나면 **확인 실패**로 표시한다.
- 주소 항목에는 저장된 라벨을 표시한다. 열려 있으면 라벨과 다른 프로세스 이름, PID, 워크스페이스 중 아는 값을 가운데점으로 이어 붙인다. 번호 항목은 상세 칸을 비운다.

### 데이터 (7컬럼)

Port / Proto / Address / Process / Workspace / Tab / State.

- **Proto**: 현재 TCP 고정 (UDP 미지원).
- **Workspace / Tab**: Tasty 프로세스 트리 소속 행만 채워지고, External 행은 em-dash(`—`).
- **State**: 연결 상태(`PortState` — Listen / Established / CloseWait / …). `LISTEN` → green dot + pulse, 그 외 → yellow dot. `reduced_motion` 시 정적 dot. 백엔드는 전 상태를 수집하지만 뷰어는 기본적으로 LISTEN 만 표시한다(아래 상태 필터).

### scope (Tasty / System)

- **Tasty에서 동작 중인 포트**는 Tasty 셸의 자손 PID에 속한 TCP 소켓을 보여 준다.
- **전체 포트**는 호스트 전체 TCP 소켓을 보여 준다. Tasty 자손 PID에 해당하면 워크스페이스와 탭도 표시한다.
- 탭을 바꾸면 선택 행을 지우고 열 선택기와 상태 필터 드롭다운을 닫는다. 검색어, 정렬, 열 표시와 적용한 상태 필터는 유지한다.

### 검색 / 정렬

- **검색**: 전 컬럼 case-insensitive substring (port / addr / pid / process / workspace / tab). 빈 query 는 전체 통과. **데이터 기준**이라 컬럼 숨김과 독립(숨긴 컬럼도 검색 대상).
- **정렬**: Port / Address / Process / Workspace / Tab 가능, **Proto / State 는 불가**. None·빈 값은 정렬 방향과 무관하게 항상 tail. 숨긴 컬럼이 활성 sort key 여도 정렬은 그대로 유지(데이터 정렬은 표시와 독립).
- 필터·정렬·컬럼 표시 상태는 `MainViewState.port_filter`에 둔다. 팝업을 닫거나 창을 최소화했다 되돌려도 남고 앱을 끝내면 사라진다.

### 컬럼 폭 / 가로 스크롤

- 각 컬럼은 **최소폭**을 가진다 (Port 84 / Proto 76 / Address 140 / Process 200 / Workspace 120 / Tab 80 / State 140). 값은 컬럼별 토큰(`port-port-col-width`·`port-proto-col-width`·`port-addr-col-min-width`·`port-process-col-min-width`·`port-workspace-col-width`·`port-tab-col-width`·`port-state-col-width`)이다. Process 외의 컬럼은 최소폭을 그대로 쓰고 늘거나 줄지 않는다(Address 도 고정). 보이는 컬럼 최소폭 합이 본문 가용폭을 넘으면 컬럼을 줄이거나 숨기지 않고 **테이블 본문이 가로 스크롤**된다. 가용폭이 남으면 Process 가 여유폭을 모두 받아 빈 공간 없이 채우고, Process 가 숨겨져 있으면 마지막 컬럼이 받는다. 기본 popup 폭(660)에서는 최소폭 합이 더 커서 본문이 가로 스크롤된다.
- 컬럼 정의(최소폭·flex 여부·정렬)와 표 꾸밈은 갤러리 예제와 같은 공용 정의를 쓴다.
- 가로 스크롤은 **본문 영역에만** 갇힌다. sticky 헤더는 본문과 수평 동기 이동(세로로는 고정), footer / 구역 divider 는 popup 폭에 고정 유지된다.
- 행·헤더 치수는 공용 Table 기본값을 쓴다. 헤더와 본문 행 높이는 `table-cell-height`(28), 헤더 셀 좌우 패딩은 `table-cell-padding-x`(12)다. 본문 스크롤 영역은 최소 한 행 높이를 남긴다.

### 컬럼 표시/숨김 (column chooser)

- 헤더 우측 컬럼 아이콘 버튼을 누르면 컬럼 목록 팝업이 열리고, 컬럼별 체크박스로 표시/숨김을 토글한다 (예: System scope 에서 의미가 옅은 Workspace / Tab 숨김).
- **Port 는 식별 / 기본 정렬 컬럼이라 항상 표시**(체크박스 잠금) — 전부 숨김이 구조적으로 불가능하다.
- 표시 상태는 `MainViewState.port_filter`에 두어 팝업을 닫았다 열어도 유지된다. (per-column 값 필터가 아니라 컬럼 전체의 표시/숨김이다.)
- 키: 체크박스는 Tab 순서에서 컬럼 버튼 바로 뒤, Refresh 앞에 든다. 잠긴 Port 체크박스와 팝업 영역 자체는 건너뛴다. 첫 Escape 는 팝업만 닫고 포커스를 컬럼 버튼으로 돌리며, 다음 Escape 가 창을 닫는다. 순서와 두 단계는 `port_scanner.rs` 시험 `tab_walks_the_header_and_the_column_chooser_in_screen_order`·`the_first_escape_closes_the_chooser_onto_columns_and_the_second_closes_the_scanner` 가 잰다.

### 상태 필터 (state filter, 기본 LISTEN-only)

- 필터 행 우측의 funnel 버튼을 누르면 **표시할 TCP 상태** 드롭다운이 열린다. `FilterState.visible_states` 는 **표시(shown) 집합**으로, 기본값은 `{Listen}`(LISTEN-only). 백엔드가 전 상태를 수집해도 뷰어는 기본적으로 listening 소켓만 보여준다.
- 드롭다운은 **현재 scope 에 실제로 존재하는 상태들**(필터 전 전체 rows 에서 도출, LISTEN 선두 + 알파벳)만 체크박스로 나열한다 — 꺼둔 상태도 다시 켤 수 있다. 체크 = 표시. **모두 선택 / 모두 해제 / 초기화(LISTEN-only 복원) / 적용** 버튼을 제공한다.
- **Apply-on-confirm**: 드롭다운 편집은 적용 전 초안(egui 임시 메모리)에 쌓이고 **적용**을 눌러야 반영된다. 팝업이 열린 동안에는 초안을 팝업 인스턴스 데이터에도 적어 둔다. 드롭다운이 열려 있을 때 Escape 는 드롭다운만 닫고 팝업은 유지한다. 드롭다운을 연 채 창을 최소화했다 되돌리면 고르던 선택 그대로 다시 열린다.
- 표시 상태 집합은 `MainViewState.port_filter`에 두어 재오픈에도 유지된다(앱 종료 시 휘발 → LISTEN-only 복원).
- **적용 순서**: 상태 필터 → 검색 → 정렬. footer `total` 은 *상태 통과·검색 전* 개수, 헤더 `{} open` 은 상태 필터와 무관한 scope 전체 LISTEN 개수다.

### 빈 결과와 조회 상태

즐겨찾기가 없으면 입력란과 별 아이콘, 등록 방법을 보여 준다. 두 표 탭은 조회 중에는 로딩 표시, 실패하면 설명과 재시도 버튼, 범위에 행이 없으면 탭별 빈 안내를 본문 중앙에 표시한다. 범위에 행이 있어도 검색 결과가 없으면 검색 안내를, 검색어가 없고 상태 필터가 전부 가렸으면 상태 필터 안내를 표시한다.

### 레이아웃과 키보드

헤더, 탭, 본문, 하단 고정 푸터 순으로 배치한다. Tab과 Shift+Tab으로 이동하고 탭에 포커스가 있으면 Space 또는 Enter로 선택한다. Escape는 열린 드롭다운부터 닫는다.

- 헤더의 새로고침과 닫기는 모든 탭에서 보인다. 태그는 열린 즐겨찾기 수 또는 필터 전 범위의 LISTEN 수다. 조회 중에는 진행 문구를 쓰고 실패했거나 목록이 비면 개수를 감춘다.
- 검색 입력과 열 선택기는 표 탭의 헤더에만 있다. 상태 필터 버튼도 두 표 탭에만 탭 아래 줄 오른쪽에 둔다.
- 즐겨찾기 푸터에는 개수와 닫기가 있다. 표 푸터는 표시 행 수와 상태 필터 통과 행 수, 주소 복사, 닫기를 보여 준다. 조회 결과를 모르면 개수 자리에 `—`를 쓴다.

### 행 선택 / 주소 복사

- 행을 클릭하면 선택(강조)되고, 같은 행을 다시 클릭하면 해제된다(`selected_port`, `MainViewState.port_filter`). 셀 글자(주소·프로세스명 등) 위에서도 동일하게 행 선택이 잡힌다 — 대신 셀 텍스트를 드래그로 선택·복사할 수는 없다([`tasty-ui-widgets` — 본체·갤러리 공유 UI primitive](../../architecture/ui-widgets-crate.md), 대체는 아래 `Copy address`).
- footer `Copy address` 는 선택 행의 `host:port`(IPv6 는 `[..]` bracket)를 클립보드에 복사한다(egui 복사 출력 → [텍스트 복사의 공통 경로](../clipboard/index.md#텍스트-복사의-공통-경로)). 성공하면 창 범위 `toast.copied` 토스트가 뜬다.

## 인터페이스

- **사용자 트리거**: 사이드바 [도구 메뉴](../tools-menu/index.md) 의 `Ports…` → `port_scanner` popup (`PopupScope::Window`). 행 클릭으로 선택 후 footer `Copy address` 로 주소를 복사한다.
- **IPC/CLI**: 없음 — **의도된 설계.** 포트 목록은 agent 가 일반 셸 명령(`ss` / `lsof` / `netstat`)으로 직접 조회 가능하므로 tasty 가 중복 제공하지 않는다. 이 기능은 *사람이 UI 로 편하게 보는* 편의일 뿐이다.

## 비-목표

- UDP 포트 (TCP 전용).
- 포트/프로세스 종료(kill) — 보기 전용.
- IPC/CLI 제공 (셸로 충분하므로 중복하지 않음).

## Acceptance Criteria

- 닫기, Escape, 바깥 클릭 후 다시 열 때마다 즐겨찾기 하나만 보인다. 목록이 비어도 입력란을 쓸 수 있다.
- 서버를 시작하기 전에 번호를 저장할 수 있다. 중복 제출과 빈 값, 문자, 0, 65536은 목록을 바꾸지 않는다.
- Tasty에서 띄운 서버는 두 표에, 외부에서 띄운 서버는 전체 포트에만 나온다. 탭 전환 후 이전 행이 선택되어 있지 않다.
- 표는 LISTEN을 녹색 점으로, 그 밖의 상태를 노란 점으로 표시한다.
- 검색어 입력 시 모든 컬럼에 substring 매칭으로 행이 필터된다.
- 행이 0개일 때 scope/검색/상태필터 조합에 맞는 빈 메시지(search_zero / state_filtered / system_empty / tasty_empty)가 뜬다.
- 기본 열림 시 LISTEN 상태 행만 표시된다. 상태 필터로 ESTABLISHED 등을 켜면 해당 행이 나타나고 footer `{shown} of {total}` 이 갱신된다. 드롭다운 열림 중 Escape 는 드롭다운만 닫는다.
- 팝업이 좁거나 화면 가장자리에 있어 상태 필터/컬럼 chooser 드롭다운이 팝업 경계 밖으로 삐져나가도, 그 밖으로 나간 부분(체크박스 등)을 클릭하면 정상적으로 토글되고 드롭다운·팝업 모두 열린 상태를 유지한다(바깥 클릭으로 오판되어 닫히지 않는다).
- footer 는 팝업을 리사이즈해도 항상 하단에 고정되고, 행이 적을 때 빈 공간은 목록 영역 하단(footer 위)에 생긴다.
- 행 클릭 시 선택 강조되고 재클릭 시 해제된다. 클릭으로 브라우저가 열리지 않는다.
- footer `Copy address` 는 선택 시에만 활성화되고, 클릭 시 선택 행의 주소가 클립보드에 복사된다.
- 헤더 Refresh 버튼이 상시 노출되어 정상 상태에서도 재스캔할 수 있다.
- 보이는 컬럼 최소폭 합이 본문 폭을 넘으면 테이블이 가로 스크롤되고, footer `Close` / `Copy address` 와 헤더 구역은 잘리지 않고 popup 폭에 고정된다.
- 헤더 컬럼 chooser 로 컬럼을 숨기면 폭이 줄고, 팝업을 닫았다 열어도 표시 상태가 유지된다. Port 컬럼은 숨길 수 없다.
- 메인 테이블 행의 별 아이콘을 클릭하면 즉시 즐겨찾기가 토글되고(확인 절차 없음), 별을 클릭해도 행 선택 상태는 바뀌지 않는다.
- 두 윈도우가 저장한 항목은 양쪽에서 보이고 재시작 뒤에도 남는다. 같은 포트의 주소 항목만 삭제하면 번호 항목은 남는다.
- 번호를 저장하고 IPv4 또는 IPv6 서버를 시작했다가 종료하면 새로고침마다 같은 행이 닫힘 → 열림 → 닫힘으로 바뀐다.
- OS 조회가 늦거나 실패하면 닫힘으로 표시하지 않는다. 표에서 재시도를 누르면 다시 조회한다.
- 폭 400에서 주소와 상세가 함께 줄어들고 상태와 삭제 버튼이 보인다. 즐겨찾기 목록은 세로로만 스크롤한다.

## 구현

- crate `tasty-portscan` — `scan_all()` / `scan_for_pids(pids)` / `collect_descendant_pids(pid)`, 앞의 두 조회는 `io::Result`를 돌려주고 `src/app/remote/port_scans.rs`의 `run_scan`이 실패를 로그로 남긴 뒤 `PortScanState::Failed`로 올린다. OS 백엔드 분기(Linux `/proc/net/tcp`, macOS `lsof`, Windows `GetExtendedTcpTable`), 캐시 `cache.rs`.
- popup: `src/adapters/ui/popup/kinds/port_scanner.rs` — `draw_port_scanner_popup`(상태 연결) + `draw_port_scanner_view`(pure view).
- `src/adapters/ui/popup/kinds/port_scanner/tabs.rs`의 `PortScannerUi`는 팝업 인스턴스에, 두 조회 슬롯과 `port_filter`는 `MainViewState`에 둔다.
- 즐겨찾기 영속: `src/core/port_favorites.rs` 의 `PortFavorites`(`~/.tasty/port-favorites.toml`). `PortFavorite.addr`가 없는 항목이 번호만 지정한 항목이다. 프로세스 원본 `RuntimeRegistries::port_favorites`(`SharedList<PortFavorites>`)를 두고 engine 의 `EngineRuntime::port_favorites` 는 그리기용 사본이다. 별 토글은 `EngineAction::TogglePortFavorite` 가 원본 기준으로 `contains`/`add`/`remove` 하고, 주소 항목의 휴지통은 `RemovePortFavorite`로 지운다. 번호만 지정한 항목은 `EngineAction::AddPortNumberFavorite`(이미 있으면 그대로)·`RemovePortNumberFavorite`가 `add_port`/`remove_port` 한 뒤 원본 전체 snapshot을 file writer에 제출한다. 표시 revision과 저장 완료를 구분하고 실패하면 경고 알림을 남기며 목록은 유지한다. 동작 규칙은 [App·Engine·View 상태 소유권](../../dev-guide/app-state-ownership.md#윈도우가-함께-쓰는-영속-목록).
- gallery 데모: `crates/tasty-gallery/src/catalog/components/popups/port_scanner.rs`와 같은 폴더의 `ports_window.rs`.

## 화면

화면정의서 — **포트 팝업 (화면)**.

- **시각 소스**: tasty-page `vendor/ui_kits/terminal/overlays/port_scanner.jsx`

### 트리거

사이드바 하단 **Tools 메뉴** → `Ports…` 클릭. Window 스코프 팝업으로 열린다.

### UI 요소 인벤토리

- **팝업 프레임**: 660×520 (디자인 원본), headless.
- **헤더와 탭**은 포트 아이콘, 제목, 개수와 조작 버튼 아래에 즐겨찾기, Tasty에서 동작 중인 포트, 전체 포트를 한 줄에 둔다. 탭 높이 35와 아래 경계 1, 간격 2, 선택 밑줄 2다. 좁으면 이름을 말줄임한다.
- **즐겨찾기 입력**은 폭 160의 고정폭 글꼴 입력란과 추가 버튼이다. 안내, 오류, 중복 메시지는 같은 높이 22의 한 줄을 쓴다.
- **즐겨찾기 목록**은 높이 28인 행마다 번호, 주소, 상세, 상태, 휴지통을 둔다. 주소와 상세는 140부터 시작해 상세만 늘어나며 좁으면 함께 줄인다. 잘린 값에 포인터를 올리면 전체가 보인다.
- **표 탭**에는 헤더의 검색과 열 선택기, 탭 아래의 상태 필터가 있다.
- **컬럼 chooser 팝업**: 헤더 컬럼 아이콘 버튼 클릭 시 열린다. 컬럼별 체크박스로 표시/숨김 토글. Port 는 잠금(항상 표시). leading fav 컬럼은 chooser 대상이 아니다(항상 표시).
- **테이블 (leading fav 컬럼 + 최대 7컬럼)**: 별(28px, 헤더 라벨 없음, 클릭 시 즐겨찾기 토글) + Port / Proto / Address / Process / Workspace / Tab / State (chooser 로 숨긴 컬럼은 제외).
  - 각 컬럼 최소폭 보유 — 보이는 컬럼 최소폭 합 > 본문 폭이면 본문이 **가로 스크롤**(말줄임 대신). sticky 헤더는 본문과 수평 동기 이동.
  - 정렬 가능 헤더(Port/Address/Process/Workspace/Tab) 클릭 시 `▲`/`▼` 인디케이터. Proto/State 헤더는 비정렬.
  - State 셀: 상태 dot(색 + pulse) + 상태 텍스트.
  - 셀 글꼴: Port·Proto·Address 는 mono 열이라 고정폭 글꼴이고, Process 이름과 나머지 열은 UI 글꼴이다. 크기는 모두 font-size-body 다. Process 셀의 PID Tag 는 숫자만 보이고(이름과 spacing-sm 간격), 포인터를 올리면 `PID {pid}` 툴팁(`port_scanner.pid_tooltip`)으로 뜻을 알린다. 컬럼이 좁으면 프로세스 이름만 말줄임하고 PID Tag 는 그대로 보인다. 말줄임한 이름은 포인터를 올리면 전체가 보인다.
  - 셀 글자색: Port·Proto·Address(mono 열)와 Process 이름은 text-primary 다. Workspace·Tab 이름은 색을 두지 않아 공용 표의 행 글자색(쉬는 행 table-row-fg, hover 행 text-secondary-raised, 선택 행 table-row-fg-selected)을 따른다. 빈 값 대시는 text-muted, State 라벨은 StatusDot 의 글자색이다. 선택 행에서는 모든 칸의 글자가 table-row-fg-selected, 켜진 별이 port-star-on-active, 꺼진 별이 port-star-off-active, 상태 점이 status-dot-*-active 다. PID Tag는 자체 채움이라 그대로다.
  - 행 클릭: 선택 토글(선택 행 강조). 브라우저 오픈 없음. 별 클릭은 행 선택에 영향을 주지 않는다.
- **푸터**는 두 표에서만 주소 복사를 제공한다. 행을 선택하기 전에는 비활성이다.

### 상태별 시각

즐겨찾기는 상태 단어 옆에 열림은 녹색 점과 맥동, 닫힘은 유휴 점, 확인 실패는 오류 점, 확인 중은 회전 표시를 둔다. 동작 줄이기 설정을 따른다. 표 탭은 로딩, 빈 목록, 실패에 공용 `CenterState`를 쓴다.

### 시각 소스

tasty-page `vendor/ui_kits/terminal/overlays/port_scanner.jsx` — 팝업 치수·색·dot·레이아웃 수치의 단일 출처. 스크린샷: tasty-page `vendor/screens/port_scanner-*.png`.
