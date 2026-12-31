# 설정 (Settings)

- **Status**: Implemented
- **주체**: 로컬 사용자 (원격 접속 사용자는 mirror 로 봄)
- **설계**: 없음
- **코드**: `src/view/settings.rs`, `src/view/settings/ui/`
- **화면**: [screens/settings.md](screens/settings.md)

## 목적

[사이드바](../sidebar/index.md) 설정 버튼이 여는 **설정 창**. tasty 의 환경설정을 2단계 메뉴(상단 L1 탭 + 좌측 L2 섹션)로 편집한다. `SettingsView`(모달 계열 View, [구조 계층](../../concepts/hierarchy.md))이다.

## 첫 실행 설정

환경 설정 파일이 없는 첫 GUI 실행에서는 메인 창 없이 마법사 창 하나만 열린다. 크기는 고정이며 UI 배율을 따른다. 마지막 단계를 끝내면 이 창이 닫히고 메인 창이 열린다. 창을 닫으면 종료를 누른 것과 같이 저장하지 않고 Tasty를 끝낸다. 마법사의 버튼이 모두 꺼지는 동안, 곧 설정을 저장하거나, 플러그인 버전 경고에 답을 기다리거나, 플러그인을 확인하거나 내려받거나 OS 승인을 기다리거나 설치하는 동안에는 닫히지 않는다. Linux에서 Tasty가 그리는 제목 줄의 닫기 버튼은 그동안 꺼진 모양이고, OS가 그리는 닫기 버튼은 모양이 그대로이며 눌러도 아무 일도 하지 않는다. 창 이름은 첫 단계에서 고른 언어를 바로 따른다.

언어, 외관, 단축키, 셸, 명령줄, 플러그인, 완료 순으로 진행한다. 내장 언어는 선택한 즉시 미리 볼 수 있다. 외관 단계에서 테마를 고르면 마법사만(Linux의 제목 줄까지) 바로 그 테마로 바뀐다. 테마 카드는 그 테마를 골랐을 때의 마법사와 같은 색이며, 마법사를 연 때의 테마에는 사용자가 고친 색도 보인다. 일부 색만 정한 테마는 완료할 때와 같이 나머지 색과 밝기에 지금 값을 쓴다. 다른 창과 저장된 설정은 완료할 때 바뀌고, 취소하면 바뀌지 않는다. 완료하면 마법사에 보인 테마의 id와 색·밝기를 함께 저장한다. 앞선 저장이 실패한 뒤 테마를 바꿔 다시 완료해도 같다. 설치한 플러그인의 설정을 확인하는 화면은 앱의 현재 테마로 보인다. 셸은 설정 창과 같은 기준으로 판정한다. 첫 실행에서는 완료할 때 설정을 저장하며 실패한 경우 그 화면에서 다시 시도할 수 있다. 중간에 종료하고 설정 파일이 남지 않으면 다음 시작 때 마법사가 다시 열린다.

마법사는 **도구 › 설정 마법사…**에서만 다시 연다. 처음 실행과 같은 고정 크기 전용 창이 열리며 설정 창을 비롯한 다른 모달과 동시에 열 수 없다. 취소, Esc, 창 닫기는 초안을 버리고 언어를 원래대로 되돌린다. 명령줄 등록과 플러그인 설치는 취소한 뒤에도 남는다. 처음 실행과 같이 버튼이 모두 꺼진 동안에는 창 닫기와 종료 요청을 무시한다. 이때 Esc는 플러그인 버전 경고만 취소할 수 있다.

마법사를 연 때의 테마를 그대로 두면 기본색과 사용자가 고친 색을 그대로 저장한다. 마법사를 연 동안 그 테마의 업데이트가 끝났으면 새 기본색을 쓴다. 다른 테마로 완료하면 그 테마의 색으로 바뀐다.

다시 연 마법사에서 완료를 누르면 설정 창의 저장과 같은 병합과 관계 규칙 판정을 거친다. 저장을 막는 문제가 있으면 완료 단계 하단에 이유를 표시한다. 마법사에서 다시 시도하거나 취소할 수 있다. 판정을 통과하면 창이 닫히고, 이후 디스크 저장에 실패하면 메인 창 토스트로 알린다. 설정 저장에 성공한 뒤에만 이번에 설치한 파일과 승인 기록을 대조해 앱에 등록한다. 비활성화된 항목은 실행하지 않는다.

- macOS와 Linux에서 링크 생성과 셸 초기화 파일에 줄 추가는 각각 별도로 선택한다. 기존 파일과 다른 대상의 링크는 덮어쓰지 않는다. Windows에서는 ZIP 설치임을 확인한 경우에만 동의 후 사용자 Path에 설치 폴더를 추가한다. 셸 초기화 파일이나 사용자 Path에 경로가 등록됐지만 현재 앱에서 아직 명령을 찾을 수 없으면 완료 화면에 ‘PATH 등록됨’으로 표시한다. 새 터미널에서 `tasty --version`으로 확인할 수 있다.
- 플러그인 단계에 들어서면 동봉 플러그인만 확인한다. **Tasty Hub 플러그인 보기**를 누르면 [Tasty Hub](../plugin-system/index.md#tasty-hub의-공식-플러그인)의 공식 플러그인 목록을 불러온다. 설치를 누르면 고른 것을 하나씩 받아 Hub의 해시와 대조한다.
- **공식 플러그인 모두 설치**를 누르면 Hub를 거치지 않고 공식 플러그인 저장소의 GitHub 최신 릴리스에서 현재 플랫폼의 목록과 파일을 받는다. Tasty가 아는 공식 id만 받으며 동봉 설치 후보와 이미 설치한 것은 뺀다. 받을 때 해시를 대조하지 않는다. 버튼 위에는 GitHub에서 다운로드한다는 안내가 나온다. 동봉 확인이 끝나기 전이나 지원하지 않는 플랫폼에서는 버튼과 안내가 모두 보이지 않는다. 공식 플러그인이 모두 동봉되거나 설치돼 있어도 마찬가지다.
- 목록을 읽는 중에도 다음 단계로 갈 수 있다. 목록을 읽지 못하면 다시 시도하거나 다음 단계로 넘어갈 수 있다. **공식 플러그인 모두 설치**에서는 GitHub 연결 실패, 시간 초과, 서버 오류를 구분해 표시한다. 릴리스 태그나 목록을 해석할 수 없는 경우도 서버 오류로 표시한다. 실패한 뒤 이전 단계에 갔다 오면 두 경로 중 다시 고를 수 있다.
- 최신 릴리스에 받을 항목이 없으면 **Tasty Hub 플러그인 보기**와 **다음**이 나온다. 이전 단계에 갔다 와도 이 상태가 유지된다.
- 받지 못한 항목은 이유와 함께 뺀다. 행에는 동봉본·설치본·받은 파일의 버전을 표시하며 받기 전에는 목록의 버전을 쓴다. 모두 설치에서 파일을 받기 전이나 받지 못한 행에는 id를 고정폭 글꼴로 표시하고 설명을 생략한다. 받지 못한 행에는 설명 자리에 실패 이유가 나온다. 대상 Tasty의 주·부 버전이 다른 플러그인이 있으면 이름을 모아 한 번 묻고, 계속하면 동봉 항목과 받은 항목을 묶어 [설치 승인](../plugin-system/index.md#설치-승인과-실행-전-대조)을 한 번 요청한다. 설치할 것이 없으면 승인 없이 넘어갈 수 있다. 받지 못한 것만 다시 시도할 수 있고 완료 화면에 설치되지 않은 플러그인의 이름 또는 id와 이유가 나온다.
- 아직 설치하지 않은 동봉 플러그인은 고른 채로 고정되어 있고, 목록을 불러오지 못하거나 아무것도 고르지 않고 지나가도 설치 승인을 요청한다. 이미 설치된 플러그인은 설치됨으로 보이고 고를 수 없다. OS 인증을 기다리는 동안과 인증이 끝나 파일을 설치하는 동안의 안내 문구가 다르다. 개발 빌드는 앱 창의 설치와 같이 OS 인증 없이 바로 설치하며, 기준은 [설치 승인](../plugin-system/index.md#설치-승인과-실행-전-대조)에 있다. 설치한 플러그인에 설정 페이지가 있으면 완료 전에 해당 항목을 검토한다.
- 외관 단계에서 [Tasty Hub의 테마](../themes/index.md#tasty-hub에서-받기)를 받을 수 있다. 받은 테마는 바로 고른 상태가 되고 취소해도 파일은 남는다.
- 묶음 설치 도중 파일 복사나 승인 기록 저장에 실패하면 이번에 만든 폴더와 새 기록을 지우고 기존 기록을 복원한다. 설정 검토에서는 저장된 값과 새 편집을 함께 판정한다. 이전 단계로 돌아갔다가 다시 진행해도 이미 설치한 항목은 설치를 반복하지 않고 설정 검토를 다시 연다.
- OS 인증에 성공한 뒤 설치가 실패하면 다시 시도할 때 파일을 다시 검토하고, 검토를 통과해 설치를 진행할 때 OS 인증을 다시 요청한다. 인증을 기다리는 사이 동봉 파일이 바뀌어 실패했으면 다시 시도해도 OS 인증 전에 실패할 수 있다. 마법사를 취소하고 다시 열어도 앞선 인증을 쓰지 않는다.

## 내부 동작

### 2-level IA — L1 7탭 × L2 섹션

상단 L1 7탭, 각 탭은 좌측에 L2 섹션 목록을 가진다 (이 순서):

- **General**
  - General(위에서부터 레이아웃 복원 · 화면 내용 복원 · 카테고리 · 워크스페이스 전환의 카테고리 넘기 · 탐색기 파일 상세 새로고침 · 휠 이동 거리(10~200) · 닫기 동작 · 언어 · 속성 시각 형식 · 스크린샷 기록 개수(0~100) · 웹훅 외부 수신 허용(다음 시작부터 적용). **언어** — 내장 `en`/`ko`/`ja`/`zh-Hans` + `~/.tasty/lang/<code>/pack.toml` 언어팩을 한 콤보에 노출, 라벨은 `[meta] name` 없으면 코드, 설정값이 목록에 없으면 `<code> (not found)` 행으로 유지하고 덮어쓰지 않음, 변경은 재시작 후 반영 → [language-packs](../language-packs/index.md))
  - Notifications
  - Accessibility
  - Overlay(오버레이류 표시 설정 — 현재는 토스트 자동 소멸 시간 `Toast duration` 1~10s 1행 → [toast](../../design/systems/toast.md))
  - Remote transfer(원격 mirror 파일 전송 수신측 저장 정책 — `Save folder`(mono 경로 Input + Browse… Tasty 폴더 피커, 기본 `~/.tasty/transfers/`) + `Maximum size`(정수 mono Input + 정적 `MiB` suffix, 기본 500 MiB) 2행, `RemoteTransferSettings{dir, max_mb}` 편집 → [remote-attach](../remote-attach/index.md))
  - Remote attach(원격 attach 연결 — `Attach connections` 헤딩 아래 `Disconnect after`(정수 mono Input 오른쪽 정렬 + 정적 mono `s` suffix, 10~600, 기본 30)와 `Keep reconnecting for`(같은 칸, 0~3600, 기본 300) 2행, 범위 밖 입력은 공용 danger 문장. 그 아래 스위치 `Yield to other devices`(기본 꺼짐)와 `Allow layout changes while attached`(기본 꺼짐, 경고 도움말) 2행. `RemoteAttachSettings{heartbeat_timeout_secs, reconnect_timeout_secs, yield_first, allow_local_layout}` 편집. 양보는 다음 연결부터 → [remote-attach](../remote-attach/index.md#양보-우선), 레이아웃 허용은 다음 점유부터 → [remote-attach](../remote-attach/index.md#서버피점유측-비-holder-구조-변경-차단). 두 값은 설정 공유로 옮기지 않는다. 무응답 끊김 시간은 재시작 없이 새 연결부터 적용 → [remote-attach](../remote-attach/index.md#무응답-끊김-시간), 재연결 시간 창 → [remote-attach](../remote-attach/index.md#저장된-원격-행의-연결과-재연결))
  - Display(macOS 전용 — Alt/Option/Shift 단축키 표시 스타일 드롭다운 3개. 텍스트("Alt"/"Option"/"Shift", 기본값)와 macOS 심볼("⌘"/"⌥"/"⇧") 중 독립 선택, `alt` 는 "Cmd" 텍스트도 선택 가능. 저장 포맷에는 영향 없음 → [key-mapping](../../design/policies/key-mapping.md))
  - Permissions(macOS 전용 — 권한 상태 표시, [모든 권한 요청하기](파일 폴더와 화면 기록을 한 번에 요청하며 요청 중에는 비활성), 전체 디스크 접근 권한 패널 바로가기. 권한 요청이 시작되는 유일한 화면이다 → [macos-permissions](../macos-permissions/index.md)).
  - Import / Export(설정 파일 내보내기와 가져오기 → [가져오기 / 내보내기](#가져오기--내보내기))
  - Tasty Hub(로그인, 저장 칸, Hub 암호 → [Tasty Hub](#tasty-hub))
- **Terminal** — L2: General(터미널 동작 설정 — 셸/스타트업/스크롤백/작업 폴더 상속/닫기 확인/벨 소리/reverse screen/링크 수식키, macOS 빌드는 "Use Option as Meta" 토글 추가 → [terminal](../../surfaces/terminal/index.md) 키보드 입력) / Input(앱 실행 파일명별 Shift+Enter LF 전송 토글·추가·삭제, 저장 시 적용) / Mouse Capture(마우스 캡처 안내 배너 토글(Shift 우회 설명은 라벨 뒤 도움말) + 캡처 비활성화 블랙리스트 + 안내 배너만 끄는 블랙리스트 에디터. 두 목록의 일치 규칙은 각 머리글 아래 정보 안내 줄) / TUI(OSC 52 클립보드 읽기 허용 토글 + 라벨 뒤 경고 도움말(`HelpHintTone::Warning`) → [clipboard](../clipboard/index.md)) / Performance / Frame rate(아래 [Frame rate](#frame-rate)).
- **Appearance** — L2: Theme / Colors / General / Display / Bars / Toolbars / Tasty / Terminal / Explorer + 플러그인 기여 페이지(동적). Display = UI 스케일(sm/md/lg) 전용. 배율은 고르는 즉시 적용된다([draft / save 모델](#draft--save-모델)). `UI SCALE` 머리글 아래 안내가 배율이 키우는 것(모든 바 안의 글자·아이콘·간격, 사이드바는 Bars 의 폭 단계를 지키고 상·하 바는 높아짐, 제목 표시줄·탭·페인은 그대로, 설정 창·종료 확인 창은 크기 그대로, 앱 안 팝업·대화 상자는 크기도 바뀜, 크기가 정해진 팝업은 그대로, 터미널 글자 크기는 따로, 단축키 없음)을 말하고 그 아래 배율 카드 셋이 선다. Bars = 메인 창 바 배치, Toolbars = 놓인 도구 모음의 항목(아래 ‘바 배치’). Tasty = 앱 크롬 색상(accent / sidebar bg / active tab indicator). Explorer는 내장 파일 관리자 전용 폰트 override 섹션이다. surface 폰트 override 섹션(Terminal · Explorer · plugin `font_override`)은 행마다 라벨 · 자기 필드 폭의 컨트롤 · 뒤따르는 **Use default** 체크박스를 두는 색 override 행과 같은 형태다. 체크박스가 남은 폭에 들어가지 않으면 컨트롤 아래 줄로 내려간다. 미리보기는 창 폭과 관계없이 격자 아래에 있다. Focused · Unfocused 칸을 나란히 두되 한 칸이 200 보다 좁아지면 위아래로 쌓고, 칸마다 그 surface 의 실제 배경과 효과 글꼴로 표본 네 줄(라틴·한글·숫자·가나)을 그린다. 그 아래 글꼴 요약 한 줄을 둔다. General 의 기본 글꼴도 같은 미리보기를 글꼴 행 아래 콘텐츠 전폭에 두고, 그 뒤 구분선 아래에 합자·배경 투명도 행이 온다. HTML viewer 설정은 호스트 고정 탭이 아니라 `com.tasty.html` 플러그인이 기여하는 동적 페이지다.
- **Keybindings** — L2: General / Workspace / Pane / Tab / Surface / Clipboard / Zoom / Explorer / Scripts / Preset / Plugins / Sub events / Alt key(macOS 전용) / Import / Export. 구분선은 macOS에서 Alt key 위에, 다른 OS에서는 Import / Export 위에 둔다. 단축키 편집 (아래).
- **FileHandler**(표시 라벨 **Handler** — 내부 enum 키는 `FileHandler` 유지) — L2: File Extension Mapping / File Detectors / File Handlers / Hook Handlers. File Extension Mapping 은 확장자마다 머리줄과 detector 순서 목록을 그린다. 머리줄 오른쪽 끝에는 사용자 순서가 있는 확장자에 **Reset**(설치 순서로 되돌림, 툴팁 유지), 켜진 detector 가 없는 확장자에 **Remove** 가 ghost Button sm 으로 온다. 미설치 확장자는 머리줄만 남고(`.ext` 흐린 글자 + disabled Tag "not installed" + 아래 구분선) detector 행이 없다. 머리줄 높이는 버튼 높이 이상이라 Reset 이 나타나도 행이 움직이지 않는다. 두 버튼 모두 초안만 바꾸며 확인 창이 없다. 누른 뒤 Save 전까지 머리줄은 남고, 누른 버튼은 같은 자리의 **Undo** 가 되며 disabled Tag 가 Save 때 할 일("reset on save" · "removed on save")을 적는다. Remove 대기 중인 `.ext` 에는 취소선이 그어진다. Reset 대기 중에도 행은 이미 설치 순서로 보이고, 그 상태에서 순서를 다시 바꾸면 대기가 끝나 새 사용자 순서가 된다. Undo 는 그 확장자 하나의 초안을 누르기 전 값으로 되돌리고, Save 는 둘을 적용하며(미설치 묶음과 Reset 버튼이 사라진다) Cancel 은 대기 전부를 되돌린다. File Detectors · File Handlers 는 표 대신 두 줄 행 목록이다. detector 행은 판정과 같은 설치 순서(같으면 id 순)로 놓이고, 추가 대기 중인 새 id 는 맨 뒤에 온다. handler 행은 실행 순서(priority 오름차순 → owner `user > plugin > host` → id)로 놓여 한 detector 의 행을 위에서부터 읽으면 실행 순서이고, 추가 · 교체 · 삭제 대기 행도 저장 뒤 실행될 자리에 선다. 설명 문구도 이 규칙을 적는다. 첫 줄은 id · 출처 Tag · (handler 는 `prio N`) · Save 대기 Tag · Switch · 끝 칸이고, 둘째 줄은 mono 한 줄 요약(detector 는 출처별 규칙을 병합 순서 Host → Plugin → User 로 `  ·  ` 로 잇고, handler 는 `<detector>  →  <action>`)이며 잘리면 툴팁에 전체 값을 둔다. detector 는 출처마다 Tag 를 달고(규칙 없이 켜기만 바꾼 사용자 기여는 "user override") 있다. 첫 줄이 좁아 id 가 말줄임될 때는 정해진 순서로 자리를 내준다 — 여러 출처 Tag 를 "N sources" Tag 하나로 접고, 그래도 넘치면 Save 대기 Tag 를 첫 줄 아래 자기 줄로 내리며(그 줄도 좁으면 말줄임 + 툴팁), 그 뒤에야 id 를 96px(id 가 더 짧으면 그 폭) 하한까지 말줄임한다. 단계마다 밟을 때의 폭을 기억했다가 열이 그 폭으로 넓어져야 되돌려 폭 경계에서 흔들리지 않는다. Switch · 끝 칸 · `prio N` 은 줄지 않는다. 끝 칸은 사용자 기여가 있으면 Remove, Save 대기 중이면 같은 자리의 Undo, 사용자 기여가 없으면 자물쇠 글리프(툴팁에 제공 출처)다. detector 의 Remove 는 **사용자 기여만** 지운다 — 다른 출처가 남는 행은 사용자 Tag 와 사용자 규칙 조각에만 취소선을 긋고 Switch 는 Save 뒤 상태로 비활성이며, 사용자 기여뿐인 행은 id 전체에 취소선을 긋는다. 머리의 "Add detector" · "Add handler" 는 설명과 목록 사이에 추가 카드를 연다(카드가 열린 동안 버튼은 비활성). 카드는 surface-raised 라 그 위의 Input · Select 는 raised 바탕 상자(bg-panel · border-strong)이고 Cancel 은 raised ghost 글자, 오류 줄은 raised 위 오류 색이다. 카드의 필드 행은 라벨 열 `settings-label-width` 와 컨트롤 열이며, 컨트롤 아래 한 줄은 오류 > 안내 > caption 순으로 하나만 보인다. Add 는 필수 값(detector: Id, handler: Short name · Detector · 동작별 필수 값)이 차면 눌리고 형식 오류는 누른 뒤에 보인다. detector Id 는 입력 그대로 저장되며(`[a-z0-9-]`, 64자 이하) 이미 등록된 id 를 적으면 오류가 아니라 사용자 기여를 더하거나 바꾸는 patch 다 — 입력하는 동안 안내 줄이 뜨고 버튼이 "Update detector" 가 된다. patch 는 사용자 기여를 통째로 바꾸므로, 행의 켜짐 상태가 다른 출처의 병합 결과와 다르면 그 상태를 새 기여에 적어 유지한다(plugin 이 끈 detector 를 사용자가 켜 둔 경우 포함). host·plugin 기여는 끄기만 적을 수 있어(켜기는 설치 때 버린다) 하나라도 끄면 기본은 꺼짐이고, 이를 다시 켜는 것은 사용자 기여뿐이다. 등록되지 않은 새 `$` id 는 예약 오류다. handler 는 `user/<short>` 로 저장되고(`[a-z0-9-]`, 32자 이하, "Saved as" caption 이 입력 중 보인다) 같은 short name 은 앞선 사용자 handler 를 교체한다. 카드가 열린 동안 고른 detector 가 목록에서 사라지면 선택을 비우고 Add 를 막는다. Add 는 카드를 닫고 행을 정렬 위치에 "added on save" · "your rules added on save" 등의 대기 Tag 와 함께 넣으며, Undo 가 그 한 변경을 되돌리고 Save 가 추가 → 켜기 → 삭제 순서로 적용한다. Hook Handlers 는 공유 훅 핸들러 레지스트리(host 기본 + plugin 기여 + user 매핑) 편집 — 행별 enabled 토글(전 출처), ShellCommand 행 인라인 명령 편집, **user 행만** 제거, 인라인 추가 폼(신규 행 origin=user·max+10 priority·enabled). **출처가 지울 수 있는지를 정한다** — 레지스트리가 시작마다 host/plugin 기본값을 다시 심으므로 그 행에는 휴지통 대신 자물쇠 글리프가 온다(disabled 버튼이 아니다 — 보류된 것이 없다). 출처 Tag 는 모든 행이 달고 `host` · `you` · 그 plugin 의 id 를 찍는다. `IpcSequence` 행은 mono 한 줄 요약(스텝을 `→` 로 이음)과 오른쪽 끝 **Edit** 이다. Edit 은 그 행 둘째 줄을 인라인 편집기(공용 `CodeArea` — 줄 번호 거터, 한 줄에 호출 하나: method 뒤에 선택적 한 줄 JSON params, `#` 줄은 건너뛰고 보존하지 않는다)로 바꾸며 한 번에 한 행만 연다. 입력할 때마다 해석해 첫 오류 하나를 입력 아래 한 줄(번역 문장 + serde 원문 이유)과 거터 표시로 보이고, 오류가 있으면 Apply 가 비활성이다. 빈 시퀀스는 허용하고 "No calls" 안내를 붙인다. Apply(또는 단축키 `code_area_apply`, 기본 Mod+Enter)는 탭 초안에 넣고 창의 Save 가 저장하며, Cancel(또는 `code_area_cancel`, 기본 Esc)은 편집기를 닫는다([입력칸 바인딩](../keybindings/index.md#입력칸-바인딩--text_field_binding_fields)). host/plugin 행을 고치면 같은 id 의 user override 로 저장하되 source·priority·enabled 는 건드리지 않는다. 그 override 는 기본값보다 우선하므로 이후 host·plugin 이 기본 시퀀스를 바꿔도 **따라가지 않는다**. user 부분이 있는 host/plugin 행은 출처 Tag·자물쇠를 그대로 두고 출처 Tag 뒤에 "edited" Tag 를, 둘째 줄에 ghost **Revert** 를 단다(Switch 만 바꿔 저장한 행도 같다). Revert 는 그 행의 초안 편집을 버리고 Save 때 user 부분 전체를 지워 기본값으로 되돌린다(`tasty hook-handler remove --id <id>` 와 같은 효과). Save 전에는 행이 기본값을 보이고 Tag 는 "reverts on save", 버튼은 같은 자리의 **Undo** 가 되며, Switch 와 Edit 이 잠긴다. 한 줄 형식으로 쓸 수 없는 method 가 든 시퀀스는 Edit 대신 "Edit with CLI"(툴팁 = 명령)와 `tasty hook-handler get --id <id>` 복사 버튼이고, 그 시퀀스는 [`tasty hook-handler get`/`upsert`](../hooks/index.md#핸들러-레지스트리-hook_handler) 로 고친다(`~/.tasty/hook-handlers.toml` 손편집 + `tasty hook-handler reload` 도 그대로 된다). Add handler 카드는 ShellCommand 만 만든다. 이 카드도 surface-raised 라 라벨은 text-secondary-raised, Input 은 raised 바탕, Cancel 은 raised ghost 글자다. 웹훅 리스너(bind/port/secret) 설정은 여기 노출하지 않는다(CLI 전용).
  - File Handlers의 OpenSurface 행과 추가 카드에는 **열기 위치** 선택 칸이 있다. 기본값은 새 탭이다. 새 탭, 새 워크스페이스, 화면 분할 또는 페인 분할의 위·아래·왼쪽·오른쪽을 고른다. 원격에서는 새 워크스페이스를 선택해도 현재 원격 워크스페이스의 새 탭에서 연다. IPC와 시스템 열기에는 이 칸이 없다.
  - 변경한 행에는 **위치 변경**과 Undo가 표시된다. Undo는 해당 행의 위치 변경을 취소한다. Save로 저장하고 Cancel로 초안을 버린다. 기본값을 다시 고르면 켜기 상태와 동작을 유지하며 위치 덮어쓰기만 지운다. 위치만 저장한 플러그인 행은 플러그인 출처와 자물쇠를 유지한다.
- **Misc** — L2: Scripts (최상단 — Lua 스크립트 관리, [lua-hooks](../lua-hooks/index.md)) / Task pipeline / Anomaly detection / Child graph / Resource budget(아래 [장비 예산](#장비-예산--misc--resource-budget)).
- **Plugins** — 플러그인 기여 설정 페이지 (동적).

L2 섹션은 좌측에 목록으로 뜨고 **필터 텍스트로 검색** 가능 (L1 전환 시 클리어).

### 설명 자리

설명은 덮는 범위에 따라 자리가 정해진다. 같은 글을 두 자리에 쓰지 않는다.

| 설명 | 자리 |
|---|---|
| 한 행이나 폼 칸의 고정 설명(주의 포함) | 라벨 바로 뒤 도움말(`HelpHint`, 아래쪽 말풍선). 말풍선은 240 폭 안에서 줄을 바꾸고 자르지 않는다 |
| 켜면 위험이 따르는 설정(General 의 웹훅 외부 수신, General › Remote attach 의 로컬 레이아웃 조작 허용, Terminal › TUI 의 OSC 52 읽기) | 같은 도움말의 경고 삼각형(`HelpHintTone::Warning`). 오류에는 쓰지 않는다 |
| 페이지나 섹션 전체에 공통인 설명 | 그것이 덮는 행들 앞, 곧 페이지 맨 위나 섹션 머리글 바로 아래의 정보 안내 줄(`settings_info_note`) |
| 범위·입력 오류, 저장 실패, 잰 값, 값 예시, 고른 값에 따르는 줄, 빈 상태, 진행과 결과, 조건이 맞을 때만 나오는 경고 | 그 자리에 그대로 보인다 |

동작 행(제목과 설명, 버튼), 목록 항목의 둘째 줄, 선택 카드, 팝업의 본문은 이 규칙의 대상이 아니다. 플러그인이 선언한 설정 항목에는 설명 필드가 없다.

### 좁은 창의 행 쌓기

설정 행은 라벨 열(서브탭 최장 라벨을 150 … 240 으로 clamp) · `settings-label-gap` · 컨트롤로 나란히 놓인다. 지원 최소 창(1100 × 700)보다 좁아 컨트롤이 라벨 옆 남은 폭에 들어가지 않으면 그 행만 쌓는다 — 라벨은 행 전체 폭에서 줄을 바꾸고, 컨트롤은 그 아래 행 시작 x 에 `settings-row-stack-gap`(4) 띄워 둔다. 쌓인 행은 컨트롤이 `settings-row-stack-hysteresis`(16) 만큼 여유를 두고 들어갈 때만 다시 나란히 둔다. 한 서브탭 안에서 나란한 행과 쌓인 행이 섞일 수 있다.

- 판단은 행마다 지난 프레임에 잰 컨트롤 자연 폭으로 하고, 판단이 바뀐 프레임은 다시 그린다(`tasty_ui_widgets::settings_stack_row`).
- 컨트롤 안의 기존 줄바꿈(여러 단축키 버튼, 숫자 칸의 단위)은 그대로다. 줄을 바꾸는 컨트롤은 첫 조각이 남은 폭보다 넓을 때만 쌓인다.
- 적용 범위는 `SettingsRow::show` 로 그리는 모든 행과 단축키 서브탭의 엔트리 · 빠른 전환(수식키·슬롯) · 스크립트 행이다. 글꼴 override 격자처럼 컨트롤 줄을 직접 짜는 행(`SettingsRow::show_label`)은 쌓지 않는다.

### 고정 선택지 드롭다운

General 의 닫기 동작(`close_behavior`: ask · minimize · quit), Terminal 의 링크 수식키(`link_click_modifier`: ctrl · alt · macOS 전용 super · none)는 공용 Select 로 그린다. 트리거 높이는 `select-height`이고 폭은 닫기 동작이 `field-width-lg`, 링크 수식키가 `field-width-md`다. 고른 옵션은 위 문자열 그대로 저장한다.

- 저장 값이 목록에 없으면(설정 파일 손편집 등) 목록 끝에 `<값> (unknown)` 행을 붙여 선택해 두고 값을 덮어쓰지 않는다. 이 행을 다시 골라도 값은 그대로이며, 목록의 옵션을 고르면 첫 옵션이라도 바로 그 값이 된다.
- `close_behavior`·`link_click_modifier` 는 시작할 때 설정을 읽으면서 목록 밖 값을 기본값으로 정규화하므로, 이 두 설정에서 이 행은 정규화를 거치지 않은 값에서만 보인다.
- 예외: Terminal › Frame rate 는 모니터보다 높은 저장 값을 `(unknown)` 이 아니라 숫자 순서 자리의 "above monitor" 행으로 보인다([Frame rate](#frame-rate)).
- 시험: `src/view/settings/ui/tabs/choice.rs`, 탭별 `general.rs`·`terminal.rs` 의 시험이 트리거 상자(높이·폭), 저장 문자열, 목록 밖 값 보존과 첫 옵션 교정을 헤드리스 egui 클릭으로 확인한다. 플러그인 `select` 항목은 `appearance.rs` 의 `plugin_select_tests` 가 같은 방식으로 확인한다([플러그인 기여 설정](#플러그인-기여-설정-generic-컨트롤)).

### 숫자 칸

일반 탭의 스크린샷 히스토리 보관 개수(`general.screenshot_history`)는 기본 10개, 범위 0~100개다. 저장한 한도를 줄이면 앱 전체의 히스토리에서 오래된 항목부터 원본 파일과 함께 지운다. 0은 히스토리를 끈다. 붙여넣기 대기 중인 파일은 그대로 둔다. 앱을 종료하면 히스토리는 사라진다.

설정의 숫자는 `src/view/settings/ui/tabs/number.rs` 의 공용 칸으로 입력한다. 입력 중에는 보정하지 않고, 포커스를 잃거나 `↵` 를 누를 때 눈금과 범위를 적용한다.

- 설정 파일에서 읽은 값은 범위 밖이어도 보정하지 않고 그대로 보인다. 사용자가 칸의 글자를 바꾸기 전에는 경고하지 않고 확정하지도 않는다. 이 규칙은 정수 칸과 소수 칸(토스트 표시 시간·휠 거리 등) 모두에 적용된다.
- 소수 자리가 없는 칸은 값 전체를 담도록 폭이 자란다. 폭은 max(`number-field-min-width` 90, (글자 수 + 1) × 칸 mono 글꼴의 `0` 너비 + 상자 padding·테두리)이고 상한은 컨트롤 칸의 남은 폭이다. 편집 중에는 친 글자 수로 다시 재므로 안쪽 스크롤 없이 커서가 움직인다. 소수 칸은 `field-width-xs` 고정이다. File Handlers priority 칸은 이 공용 칸이 아니며 90 고정이다.
- 정수로 저장하는 값(i64·u64·usize)은 `integer_field` 가 `i128` 로 다룬다. 그래서 f64 로는 자릿수를 잃는 큰 값도 그대로 보인다(예: 디스크 보관 줄 수의 9223372036854775807).
- 디스크 보관 줄 수는 단위를 칸 뒤에 두고, 칸의 값이 -1 이면 단위 대신 "no limit" 을 적는다. 범위 밖 값을 치면 칸이 invalid 테두리가 되고 칸 아래에 `settings.performance.disk_lines_range` 문장이 나온다. 다른 칸의 범위 줄은 범위와 확정될 값을 적는다.
- 칸이 남은 폭 상한에 닿을 만큼 좁은 컨트롤 칸에서는 값 전체가 보인다고 보장하지 않는다. 지원하는 설정 창 폭에서 가장 긴 i64 값(20자)은 상한에 닿지 않는다.

### 플러그인 기여 설정 (generic 컨트롤)

플러그인이 `[[contributes.settings_pages]]` 로 기여한 페이지를 host 가 `draw_plugin_settings_page` 로 렌더한다. manifest item `kind` 별로 generic 컨트롤을 그린다 — `toggle` → Switch, `select` → Select(드롭다운), `number` → text Input(mono, + `suffix_key` 단위), `font_override` → surface 폰트 섹션. `toggle`/`select`/`number` 값은 `plugin_settings.<plugin_id>.<storage_key>` 슬롯(`PluginSettingValue` = Bool/Integer/Number/Text, 설정 파일의 TOML 정수는 Integer, TOML 실수는 Number)에 저장·영속된다(`font_override` 의 전역 `plugin_font_overrides` 와 별개 네임스페이스). 이 값도 설정 창의 다른 값처럼 창의 draft 에 쌓였다가 Save 로 적용을 요청하며, 적용된 값은 비동기로 저장한다(Save / Cancel 은 [설정 창](screens/settings.md)). 첫 소비자는 `com.tasty.html` — Appearance 에 HTML viewer 설정(zoom / color scheme / allow remote content / sandbox scripts)을 이 방식으로 노출한다.

- `select` 의 저장 값이 그 항목의 `options` 에 없으면 [고정 선택지 드롭다운](#고정-선택지-드롭다운)의 `<값> (unknown)` 행 규칙으로 보인다.
- 페이지가 [관계 규칙](../../dev-guide/plugin-development.md#설정-페이지)을 선언하면, 규칙을 어긴 `require` 항목의 행 아래에 플러그인의 문장이 한 줄씩(선언 순서, caption · `accent-danger-raised`) 나온다. Select·Switch 자체는 바뀌지 않고, 조건 항목에는 표시가 없다. 판정 값은 창의 값이고, 저장 값이 없거나 형이 다르면 선언의 기본값이다. 어긋남이 있는 동안 Appearance·Plugins L1 탭과 그 L2 항목에 표지(alertCircle, 도움말 `settings.relation.tab_mark`)가 있다.
- Save 는 창이 보이는 플러그인 페이지 전부를 Save 가 합칠 후보 값으로 판정한다. 어긋남이 있으면 아무것도 저장하지 않고 창과 모든 탭의 편집을 그대로 두며, 푸터 Cancel 왼쪽에 개수 문장과 Show 를 보인다(토스트·알림 없음). Show 는 창 순서(L1, L2, 행)로 다음 어긋난 항목의 탭과 페이지를 열고 그 컨트롤로 스크롤해 포커스를 넣으며(그 페이지를 떠나면 포커스 요청은 사라진다), 끝 다음은 처음이다. 막힌 직후 알림의 개수와 Show 대상은 그 Save 의 판정이다(Save 를 누른 패스에 본문에서 고친 값은 그 판정에 들지 않는다). 그 뒤 창의 플러그인 값이 바뀌면 개수는 편집을 따라가고 0 이면 알림이 사라진다. 창이 열린 동안 창 밖에서 바뀌었고 창이 건드리지 않은 값은 Save 가 찾는다. 막힌 뒤 창은 그 값으로 판정하므로 개수·행·표지·Show 가 Save 가 합친 후보를 따르고, 창 밖에서 풀린 규칙은 세지 않는다. 그 값이 어긋난 규칙에 들면 그 행에 둘째 줄(`settings.relation.changed_outside`)을, 알림에 둘째 문장(`settings.relation.save_blocked_outside`)을 더한다. L2 항목 제목이 길면 표지 앞에서 말줄임한다.
- 플러그인 값은 설정을 읽을 때 정규화하지 않는다. 그 플러그인을 실행하는 시점에 host 가 선언에 맞춰 고쳐 쓴다([실행 시점 맞춤](../../dev-guide/plugin-development.md#실행-시점-맞춤)). 설정 창은 열릴 때 플러그인 페이지 선언을 읽으므로, 이 행은 그 창이 읽은 선언의 `options` 에 없는 저장 값에서 보인다. 새 선언으로 plugin 을 실행하면 그 전에 맞춤이 돌므로, 그 뒤 연 창에는 빠진 선택지의 저장 값이 남아 있지 않다. 이 행이 보이는 것은 맞춤 뒤에 선택지 밖 값이 들어온 경우다. 예: debug 빌드에서 `debug.settings.apply` 로 선택지 밖 값을 넣은 뒤 연 창, 선택지를 빼기 전 선언으로 열어 둔 창에서 빠진 선택지를 골라 저장한 뒤 연 창. 이미 열려 있던 창은 연 시점의 목록으로 그린다.

> **surface 폰트 override 저장소**: surface-kind 폰트 override 는 전부 `appearance.plugin_font_overrides.<kind>`(generic per-kind, host 는 live 경로에서 특정 kind 이름을 모른다)로 수렴한다. 단 레거시 top-level `[markdown_font]`/`[explorer_font]` 섹션은 **전환기 back-compat 로 유지**한다(`migrate_legacy_font_overrides` 가 load 시 `plugin_font_overrides` 로 일회성 승계 — 읽기 전용, write-back 없음). 이전 버전 사용자의 설정을 옮길 수 있도록 유지하는 호환 경로다.

**쓸 수 없는 글꼴**: 글꼴 값은 저장을 막지 않고 사용할 때 건너뛴다. 그 글꼴을 뺀 다음 글꼴로 동작하고(이름으로 찾은 글꼴이 유효하면 그것을 쓴다) 설정값은 고치지 않는다. 그래서 파일을 정상 글꼴로 바꾸면 설정을 건드리지 않아도 재시작 뒤 그 글꼴을 쓴다. 터미널 렌더러는 창을 만들 때와 설정을 적용할 때 같은 값 묶음(크기·family·custom 파일·줄 높이)을 같은 함수(`tasty_font::FontConfig`의 `from_request`·`reconfigure`)로 적용하므로, 저장한 값은 재시작 뒤와 새 창에서도 적용 직후와 같다. 변경 감지 서명은 렌더러가 실제로 적용한 값으로 계산한다. `debug.info`의 `terminal_font_updates`는 그 창의 렌더러가 생성 뒤 글꼴을 다시 적용한 횟수다. 판정은 값을 쓰는 경로마다 다르고 `judge_font`(`src/adapters/ui/fonts/font_judge.rs`) 한 곳에 있다.

| 행 | 판정 | 오류 |
|---|---|---|
| 기본·플러그인 custom 파일 | 읽기와 언어팩 글꼴과 같은 판정(`tasty_i18n::font::validate`) | 읽기 실패, 파싱 실패, 줄 높이 0 이하 |
| 터미널 custom 파일 | 읽기, fontdb, 그 파일만 든 cosmic-text에서 터미널이 쓸 face의 cmap 글자를 그려 보기(`tasty_font::judge_terminal_file`) | 읽기 실패, face 없음, 그 face가 글자를 그리지 못함 |
| 기본·플러그인 family | 이름 조회와 위 egui 판정 | 거절, 이름 없음 |
| 터미널 family | 이름 조회와 위 그려 보기 | 이름 없음, 그리지 못함 |

두 경로가 갈리는 값이 있다. 줄 높이가 음수인 파일은 터미널이 그리므로 터미널 행에서 오류가 아니고, 앞부분만 남은 파일이나 cmap 없는 파일은 egui만 받으므로 터미널 행에서만 오류다. 일부 글리프만 손상된 파일은 그릴 수 있는 글자가 있어 어느 경로에서도 잡지 못한다. 값이 비었거나 family가 `monospace`면 판정하지 않고, Use default가 켜진 행은 오류를 표시하지 않는다. family 이름은 그 행의 custom 파일이 제공해도 찾은 것으로 친다. 저장된 family 이름이 없어진 경우의 답은 `is_error` 한 함수로 정한다.

**터미널이 쓰는 글꼴**: 터미널 렌더러는 설정 행과 같은 판정(`tasty_font::judge_terminal_bytes`)으로 custom 파일을 고른다. 판정을 통과한 파일은 family와 관계없이 맨 앞에 쓰므로 미리보기(custom → family → 기본 monospace 순서)와 같은 파일로 그린다.

| 값 | 터미널이 쓰는 글꼴 |
|---|---|
| 파일 통과, family 비움·`monospace`·다른 이름 | 그 파일의 첫 face |
| 파일 통과, family가 파일의 face를 가리킴 | 그 face |
| 파일 거절 또는 파일 없음 | family, 비었거나 `monospace`면 묶음 D2Coding |

- 고른 face와 같은 family의 face(굵기·기울임 변형)를 고유한 이름으로 등록한다. 같은 이름의 설치 글꼴이 먼저 골리지 않고, 다시 적용하면 앞 파일의 face를 지운다.
- 파일에 없는 굵기·기울임은 고른 face의 원래 이름과 같은 설치·묶음 글꼴의 face로 그린다. 기울임 face가 그래도 없으면 cosmic-text가 굵기가 맞는 face를 기울여 그린다. 굵기가 맞는 face가 없으면 cosmic-text가 대체 글꼴로 그리며 비례폭일 수 있다.
- 파일에 없는 글자는 미리보기와 같은 순서로 설정 family, 묶음 D2Coding, cosmic-text의 대체 순서(로케일에 따른 한자 자형 선택 포함)로 그린다. 앞의 두 단계는 지정 파일을 쓸 때만 더한다(`tasty_font`의 `fallback` 모듈). 설정 family 단계는 미리보기가 쓰는 그 family의 면을 굵기와 관계없이 보통 굵기 글자에 쓰므로, 굵은 면만 있는 family도 건너뛰지 않는다.

오류가 있는 입력에는 빨간 테두리와 아래 한 줄을 표시한다. family 콤보에는 줄만 표시한다. 입력에 포커스가 있거나 목록이 열린 동안, 판정을 기다리는 동안에는 글자를 지우고 보이던 줄의 칸을 유지한다. 줄의 칸은 입력이 활성이 아니고 포인터 버튼이 눌려 있지 않은 프레임에만 판정을 따라 애니메이션 없이 열리거나 닫힌다. 눌린 동안은 어느 버튼이든 누른 프레임부터 뗌을 처리하는 프레임까지이고, 창이 포커스를 잃으면 눌리지 않은 것으로 본다. 그래서 값을 고치다 아래 행을 눌러도 뗄 때까지 그 행이 움직이지 않아 클릭이 성립한다. 빨간 테두리는 눌림을 기다리지 않고, 칸이 아직 없으면 줄은 뗀 다음 프레임에 칸과 함께 나타난다. Use default를 켠 행도 같은 규칙으로 칸을 닫는다. Save는 항상 할 수 있고 값을 지우지 않는다. 미리보기는 거절된 글꼴을 뺀 적용 글꼴로 그린다. 입력 중에 UI 행의 판정은 미리보기 등록이 키마다 돌지만 터미널 판정은 포커스가 빠진 뒤 값이 바뀌었을 때만 돈다. 저장된 값이 거절되면 부팅 뒤 한 번과 사용자 저장 직후 메인 창에 값마다 Warning 토스트 한 장을 띄운다. 판정 대상은 기본 글꼴, 플러그인 종류별 적용값, 터미널 적용값이다. 등록과 별개로 판정하므로 override 키가 없는 기본 글꼴도 대상이고, 터미널이 상속해 쓰지 못하는 기본 글꼴 값은 행에 오류가 없어도 토스트가 뜬다. 트리거 정책은 [토스트](../../design/systems/toast.md)에 있다. 글리프가 글꼴 atlas보다 크면(atlas 폭 2048에서 폭 2048px 또는 높이 1024px 초과) 판정과 관계없이 그 글자만 빈 칸으로 그린다. 글꼴은 계속 쓰이고 입력란 오류나 토스트는 없다. 본체는 경고 로그를 남기고, `-p`로 빌드한 번들 플러그인은 경고도 남기지 않는다. 빈 칸의 폭은 1em 이하다. 큰 글자 크기와 배율에서는 정상 글꼴에도 해당할 수 있다.

**글꼴 묶음 안의 이름**: 이름으로 찾은 글꼴이 묶음 파일(`.ttc`) 안에 있으면 그 이름의 글꼴 번호를 읽는다. `custom_font_path` 가 묶음 파일이면 미리보기와 터미널이 모두 family가 가리키는 face를, 가리키지 않으면 0번을 읽는다(`tasty_font::terminal_face_index`).

> **설정 적용**: host 가 `resolve_webview_settings` 로 `plugin_settings."com.tasty.html"` 을 읽어 네이티브 webview 에 직접 적용한다(별도 host→plugin IPC 없음 — `font_override` 호스트 적용과 같은 선례). 적용 현황:
> - **zoom**: 3 OS 모두 실효.
> - **sandbox scripts**: 켜 두면 main frame 문서마다 JS를 끄고, 사용자가 허용한 문서에서만 켠다. `resolve_webview_settings`는 전역 값만 넘기고 문서별 판정은 navigation 콜백이 한다([HTML Viewer (`com.tasty.html`)](../../surfaces/html/index.md)). 끄면 모든 문서에서 JS를 켠다. 문서별 적용 시점은 Linux에서만 측정했다.
> - **color_scheme**(`prefers-color-scheme` 강제): macOS 실효(NSAppearance). Windows/Linux 는 no-op(후속).
> - **allow remote content**(원격 http/https 서브리소스 차단): 3 OS 모두 실효 — macOS 는 `WKContentRuleList`, Windows 는 `WebResourceRequested` 403, Linux 는 같은 스키마의 content filter 를 `WebKitUserContentFilterStore` 로 컴파일해 user content manager 에 붙인다(네비게이션은 decide-policy 가 따로 막는다). 근거·대안은 [WebView 호스트 계약](../../design/systems/webview.md). 플랫폼별 백엔드는 해당 OS에서 검증해야 한다.

### draft / save 모델

편집은 **작업 사본(`draft`)** 에 쌓이고, Save 시 영속 `Settings` 로 커밋, Cancel 시 폐기.

**UI 배율(Appearance › Display)만 예외다.** 카드를 누르면 Save 를 기다리지 않고 열린 창 전부에 적용하고 `config.toml` 에 저장한다. Cancel 이나 창 닫기로 되돌아가지 않는다. 이때 적용하는 것은 지금 설정에서 배율만 바꾼 값이라 창의 다른 편집은 초안에 남는다. 렌더 중에는 전역 Theme 를 설치할 수 없으므로 App 이 프레임 뒤에 초안에서 고른 값을 읽어 적용한다(`src/app/modal/settings.rs` `apply_picked_ui_scale`). 적용한 배율은 창의 열 때 값과 초안에도 적어, 나중의 Save 가 배율을 창의 편집으로 보지 않게 한다(`src/view/settings/live_scale.rs`). 적용이 거절되면 카드는 이전 배율로 돌아간다. 카테고리 끄기를 Save 한 설정이 구조 변경을 기다리는 동안 배율을 골라도 그 Save 는 대체되지 않는다. 배율을 바로 적용·저장하고 기다리는 설정에도 넣으므로, 구조 변경이 끝나면 Save 한 값과 고른 배율이 함께 남는다.

**Save 는 필드 단위 3-way 병합으로 커밋한다**(`tasty_settings::merge::merge_settings_edit`, 호출은 `src/app/modal.rs` `close_active_modal`). 창은 열 때의 설정(`SettingsView::opened_settings`)을 들고 있다가, Save 때 그것·창의 결과·저장 시점의 현재 설정을 비교한다. 창이 열린 동안 agent IPC(입력 규칙·원격 전송·웹훅 외부 허용 등)나 스크립트 승인이 현재 설정을 바꿀 수 있기 때문이다.

- 창이 바꾸지 않은 필드는 현재 값, 바꾼 필드는 창의 값을 쓴다. 표·맵은 키마다 내려가 비교한다.
- 양쪽이 같은 필드를 다른 값으로 바꿨으면 창(사용자) 값을 쓰고, 그 경로들을 `settings save: settings changed elsewhere while the window was open; …` warn 로그로 남긴다.
- 테마 id와 거기에 딸린 값(`appearance` 의 `theme`·`theme_base`·`theme_overrides`·`theme_is_light`)은 창과 현재의 테마가 같으면 다른 필드처럼 병합한다. 다만 창이 연 때와 다른 테마를 골랐으면 `theme_base`·`theme_is_light` 와 테마 파일의 surface 색은 창의 것을 통째로 쓴다. `theme_base`·`theme_is_light` 가 현재와 다르면 그 경로를 같은 warn 로그에 남기고, surface 색의 차이는 남기지 않는다. 테마가 다르면 나누지 않고 id를 준 쪽(창이 테마를 바꿨으면 창, 아니면 현재)의 값을 모두 쓴다. 이때 버린 색 편집의 경로도 같은 warn 로그에 남는다. 그 밖의 외관 설정은 필드마다 병합한다.
- 목록은 기본적으로 값 하나로 비교한다. 아래 목록은 항목 단위로 맞춘다. 순서는 창의 결과를 따르고, 창을 연 뒤 다른 경로가 더한 항목은 뒤에 붙는다. 창이 지운 항목을 다른 경로가 바꿨으면 창의 삭제를 따르고 충돌로 남긴다.

| 목록 | 항목 키 |
|---|---|
| `terminal_input.rules` | `app` |
| `scripts.scripts` | `id` (승인 해시 `sha256` 등 필드는 항목 안에서 다시 3-way) |
| `scripts.scripts[].triggers` | 항목 값 |
| `keybindings.script_bindings` | 항목 값 |

- 직렬화·역직렬화에 실패하면 창의 결과를 그대로 쓰고 사유를 같은 warn 로그로 남긴다. 직렬화하지 않는 필드(`serde` skip — 저장 정책 `origin`, 읽은 파일의 관측값 `file_observation`, 레거시 `appearance.markdown_font`·`explorer_font`, 테마 파일의 surface 색 `appearance.theme_file_surfaces`)는 비교에 나타나지 않으므로 `carry_unserialized` 가 잇는다. `theme_file_surfaces` 밖의 필드는 창의 결과를 쓴다. `theme_file_surfaces` 는 창이 연 때와 다른 테마를 골랐으면 창의 값을, 창은 그대로인데 현재의 테마가 바뀌었으면 현재의 값을 쓴다. 테마가 셋 다 같으면 창이 이 값을 바꿨을 때만 창의 값을, 아니면 현재의 값을 쓴다. `tasty-settings` 소스의 skip 사용이 이 목록과 다르면 `serde_skipped_fields_match_the_carried_list` 시험이 실패하므로, 새 skip 필드를 더할 때 목록과 잇는 함수를 함께 고친다.
- 사용자 입력으로 바꾸는 설정(테마 토글·줌·힌트 위치·마우스 캡처 메뉴 등)은 modal 이 열린 동안 메인 윈도우 입력이 막혀 이 병합에 들어오지 않는다(`src/view/main.rs` `handle_engine_event`). 일부 항목(FileHandler 의 파일 서브탭 → `~/.tasty/file-handlers.toml`, Hook Handlers → `~/.tasty/hook-handlers.toml`)은 Save 시 각 registry commit 후 user TOML 에 직접 atomic write.

**설정 적용 결과도 기존 토스트로 알린다.** Save 한 설정이 검사·admission 에서 거절되면 Error 토스트(`toast.settings_not_applied`), 메모리에는 적용됐지만 `config.toml` 에 저장하지 못하면 Warning 토스트(`toast.settings_not_saved` — 적용됐고, 아직 저장하지 못했으며, 종료할 때 저장을 다시 시도한다고 말한다. 그 저장도 실패하면 로그에만 남는다. 같은 실행에서 새로 여는 창은 마지막으로 제출한 설정으로 시작한다)를 포커스된 main window(없으면 첫 main window)에 띄운다. 플러그인 단축키를 `plugins.toml`에 저장하지 못했을 때와, 창을 닫지 않는 저장이 창이 닫힌 뒤 파일 규칙이나 훅을 저장하지 못했을 때도 같은 Warning 토스트다. 다시 저장할 내용이 없는 파일 규칙과 훅은 파일 저장 실패 알림으로 알린다. 그 편집도 이번 실행에 적용된다. 두 경우를 다른 종류·문구로 구분한다. 사유는 `t_fmt_fit` 으로 가운데를 줄인다. category 초기화(`workspace_categories_enabled` 끄기)의 journal 실패는 공통 적용 오류 보고가 맡는다. 에이전트·plugin 요청의 같은 결과는 토스트 대신 응답으로 돌려준다 → [완료 의미](../../architecture/data-flows.md#에이전트plugin-설정-변경-요청의-완료-의미)

### 단축키 탭 (Keybindings)

메인 윈도우 전환 키는 General 서브탭에 있다. 창마다 지정한 번호는 설정이 아니며 이 탭에 나오지 않는다.

키 조합을 직접 녹화해 바인딩 할당. 충돌 시 확인 팝업으로 수락/거부. (모든 단축키는 `KeybindingSettings` 경유 — 코드 하드코딩 금지.)

### 가져오기 / 내보내기

General의 **Import / Export**는 이 컴퓨터의 설정을 파일 하나(기본 이름 `tasty-settings-<YYYY-MM-DD>.toml`)로 내보내고, 다른 컴퓨터에서 내보낸 파일을 가져온다. 같은 파일을 CLI `tasty settings export`·`import`와 IPC로도 다룬다([API 참조](../../reference/api.md)의 설정 문서 파일).

- 두 동작은 **지금 적용된 설정**을 쓰고 창의 Save를 기다리지 않는다. 파일은 뒤에서 읽고 쓰며, 오래 걸리면 진행 문구가 나온다. 내보내거나 가져오는 동안 그 화면의 버튼은 비활성이다. 미리보기를 만들려고 파일을 읽는 동안에는 버튼이 활성이고, 다른 파일을 고르면 마지막에 고른 파일만 보인다. 저장에 실패해 이번 실행에만 적용된 값도 내보낸다. 저장하지 않은 편집이 있으면 파일을 고르거나 쓰거나 가져오기 전에 저장·버리기·취소를 묻는다. 저장을 고르면 설정이 디스크에 쓰인 뒤에 하던 일을 이어 간다. 저장하지 못하면 질문이 이유를 보이고 하던 일은 멈춘다. 일부만 저장했으면 저장하지 못한 편집(카테고리 끄기, 플러그인 단축키, 확장자 매핑, 파일 감지기, 파일 핸들러, 훅 핸들러) 가운데 실제로 고친 것의 이름을 말한다.
- 파일은 섹션 17개로 나뉜다. 셸 경로와 시작 명령, 클립보드 읽기 허용, 스크립트와 그 단축키, 파일·훅 핸들러, 프리셋, 원격 프로필과 Passkey는 넣지 않는다. 파일은 암호화하지 않는다.
- **내보내기**: 넣을 섹션을 고른 뒤 저장할 자리를 정한다. 처음에는 모두 골라져 있고, [단축키 탭](../keybindings/index.md#가져오기--내보내기)에서 오면 단축키만 골라져 있다. 이미 있는 파일은 파일 선택 창이 덮어쓴다고 알린 뒤에만 바꾼다. 내보낼 수 없는 값이 있는 섹션은 빼고, 형식에 맞지 않는 값은 고쳐 쓴 뒤 그 섹션을 알린다.
- **가져오기**: 파일을 고르면 아무것도 바꾸지 않고 미리보기를 보인다. 섹션을 가져올 수 있는 것, 읽을 수 없는 것, 이 플랫폼에서 쓰지 않는 것으로 나누고 섹션마다 바뀌는 값의 수를 적는다. 고른 섹션은 이 컴퓨터의 값을 대신한다. 그사이 설정이나 파일이 바뀌어 미리보기와 다르면 쓰지 않고 새 미리보기를 보인다. 일부라도 쓰지 못하면 이미 바꾼 파일을 되돌린다. 되돌리지 못하면 결과를 알 수 없다고 경고하고, 남은 복구 기록으로 다음 가져오기나 다음 시작 때 다시 되돌린다([저장 계약](../../design/systems/storage-contract.md#설정-문서-가져오기)).
- **결과**: 끝난 뒤 알릴 것이 있으면 이 페이지의 첫 화면에 알림으로 남는다. 다른 페이지를 보고 있으면 토스트로도 알린다. 설정 창이 닫혀 있으면 메인 창에 토스트를 띄우고 알림은 창을 다시 열 때 보인다. 알림은 끝난 일마다 하나씩이고 내보내기, 가져오기 순서로 최신이 위에 온다. 닫을 때까지 남고, 본 알림은 같은 방향의 새 일을 시작하거나 설정 창을 닫을 때도 사라진다. 포커스를 가진 설정 창에서 팝업이나 파일 선택 창이 덮지 않은 채 제목이 화면에 그려졌으면 본 것이다. 보지 않은 알림은 다음 일의 결과와 관계없이 남고, Tasty를 끄면 모두 버린다. 끝나지 않은 가져오기는 다시 시작할 때 되돌리므로 그 경고도 사라진다. 시작할 때 되돌리지 못했거나 복구 기록이 손상돼 있었으면 경고가 다시 나온다. 손상된 기록은 옮겨 두므로 그다음 시작에는 나오지 않는다.

화면은 공용 `tasty_ui_widgets::share_*`가 그리고, 상태는 `src/view/settings/ui/settings_share.rs`, 접수와 결과 전달은 `src/app/settings/settings_share.rs`가 맡는다.

### Tasty Hub

General의 **Tasty Hub**는 계정마다 있는 저장 칸 세 개에 이 컴퓨터의 설정을 저장하고 다른 기기에서 가져온다. 저장과 가져오기는 버튼을 누를 때만 하고 자동으로 동기화하지 않는다. 담는 내용과 섹션은 [설정 파일](#가져오기--내보내기)과 같고, 저장하지 않은 편집이 있으면 같은 질문을 먼저 한다.

- **로그인**: 브라우저에서 Tasty Hub를 열어 이 앱을 승인하면 설정 창이 이어서 진행한다. 최대 5분 기다리고, 설정 창을 닫으면 취소한다. 브라우저를 열지 못하면 주소를 복사해 이 컴퓨터의 브라우저에서 연다. 로그인 정보는 OS의 키 저장소에 둔다. 저장하지 못했으면 Tasty를 끌 때까지만 기억하므로 다음 실행에서 다시 로그인한다([저장 방식](../../design/systems/storage.md#tasty-hub-로그인)). macOS가 키체인 접근을 묻는 경우는 [설치 안내](../../installation.md#macos-키체인-접근)에 있다.
- **로그아웃**: 이 컴퓨터의 로그인 정보와 저장 칸의 키를 지운다. 저장 칸은 Tasty Hub에 남는다.
- **기기 이름**: 64자까지이고 비워 둘 수 있다. 저장할 때 설정과 함께 저장하고, 로그인할 때 Tasty Hub의 연결된 앱 목록에도 보낸다. 목록의 이름은 Hub 암호를 켜도 관리자가 볼 수 있다.
- **저장**: 넣을 섹션을 고르고 저장 방식을 정한다. `선택한 섹션 덮어쓰기`는 칸의 나머지 섹션을 그대로 두고, `새로 저장`은 고른 섹션만 남긴다. 저장 칸 이름은 32자까지이고 칸 하나에 4 MiB까지 들어간다. 이 컴퓨터가 읽지 못하는 칸(손상된 칸, 더 새 형식의 칸)에는 `새로 저장`만 할 수 있고, 내용을 보일 수 없는 칸을 바꾸기 전에는 확인을 받는다. 다른 플랫폼에서 저장한 섹션을 바꿀 때는 없어지는 값을 먼저 보인다.
- **가져오기**: 칸의 내용을 내려받아 설정 파일과 같은 미리보기를 보인다. 가져오기를 누르기 전에는 이 컴퓨터의 설정이 바뀌지 않는다.
- **비우기**: 칸 하나의 내용을 Tasty Hub에서 지운다. 되살릴 수 없다.
- 저장·비우기를 하는 사이 다른 기기가 그 칸을 바꿨으면 덮어쓰지 않고 바뀐 것을 알린다. 답을 받지 못해 결과를 모르면 저장됐다거나 실패했다고 하지 않고 확인하지 못했다고 알린다.
- Tasty Hub가 이 컴퓨터가 본 것보다 오래된 상태를 주면 저장 칸을 불러오지 않는다. 백업 복원처럼 까닭을 아는 경우에만 이 컴퓨터의 기록을 지우고 계속한다.

#### 가져올 때 알리는 값

미리보기는 섹션마다 바뀌는 값의 수와, 그 가운데 기본값으로 돌아가는 값의 수를 적는다. 파일에서 가져올 때도 같다.

- 가져온 섹션에 없는 값은 기본값으로 돌아간다. 이 컴퓨터의 값이 기본값과 다를 때만 센다.
- 플러그인의 설정과 명령 단축키는 이 컴퓨터에 설치한 플러그인이 선언한 기본값과 견준다. 꺼 둔 플러그인도 같다. 플러그인이 더는 선언하지 않는 값이 없어지면 바뀌는 값으로 세고 기본값으로 돌아가는 값으로는 세지 않는다.
- 언어 섹션에 언어 코드가 없으면 이 컴퓨터의 언어를 그대로 둔다.
- 숫자는 값으로 견준다. `3`과 `3.0`은 같다.

#### Hub 암호와 복구 키

Hub 암호를 켜면 저장 칸 세 개를 모두 암호화한다. 꺼져 있으면 Tasty Hub 관리자가 저장 칸의 내용을 읽을 수 있다. 암호는 10자 이상이고 기기마다 한 번 입력하면 그 컴퓨터가 저장 칸의 키를 기억한다.

- 저장 칸의 키는 로그인 정보와 따로 OS의 키 저장소에 저장한다. 한쪽만 저장될 수도 있다. 키를 저장하지 못했으면 Tasty를 끌 때까지만 기억하므로, 다음 실행에서 지금 쓰는 Hub 암호를 다시 입력해야 저장 칸이 열린다.
- 켜기, 암호 변경, 새 복구 키 만들기, 복구는 새 복구 키를 한 번 보인다. 복사하거나 파일로 저장할 수 있고, 안전한 곳에 보관했다고 표시해야 끝낼 수 있다. Tasty는 복구 키를 보관하지 않으며 앞의 복구 키는 더 이상 쓸 수 없다.
- 암호 변경과 새 복구 키 만들기 뒤에는 다른 기기에서 암호를 한 번 다시 입력한다.
- **암호를 잊었을 때**: 암호 입력 팝업의 `암호를 잊으셨습니까?`에서 가장 최근의 복구 키를 넣고 새 암호를 정한다. 저장 칸의 내용은 남는다. 복구 키는 대소문자와 하이픈을 가리지 않는다. 오타가 있는 키와, 형식은 맞지만 저장 칸을 열 수 없는 키를 따로 알린다. 적는 동안 다른 기기가 저장 칸만 바꿨으면 적은 것을 두고 이어 가며, 바뀐 저장 칸도 남는다. 암호를 바꿨으면 팝업을 닫고 바뀌었다고 알린다.
- **복구 키도 없을 때**: `저장 칸 모두 비우기`로 세 칸의 내용을 모두 지우고 Hub 암호를 끈다. 되살릴 수 없으므로 확인란을 표시해야 진행한다. 계정의 키 정보가 손상돼 읽을 수 없을 때도 페이지에서 같은 질문을 연다. 질문을 연 뒤 저장 칸 하나나 암호라도 바뀌었으면 비우지 않고 질문을 닫으며 바뀌었다고 알린다.
- **손상된 저장 칸**: 암호 작업은 세 칸을 모두 다시 저장하므로, 열 수 없는 칸이 있으면 그 칸을 먼저 비울지 묻는다. 물어본 칸의 그 내용만 비우며, 그사이 다른 기기가 새로 저장한 칸은 비우지 않는다. 비우다 멈추면 같은 팝업에 까닭과 남은 칸을 보이고 이어서 할 수 있다. OS 키 저장소를 읽지 못하면 팝업을 닫고 페이지에 그 까닭을 보인다. 이미 비운 칸이 있는데 나머지 작업이 되지 않았으면 결과 문구가 비운 칸이 있음을 말한다.
- **더 새 버전의 Tasty가 저장한 칸**: 저장 칸의 형식이 이 버전이 모르는 것이라 열 수 없으면 비우지 않고 암호 작업을 멈춘다. Tasty를 업데이트한 뒤 다시 한다. 칸은 열리지만 안의 설정이 더 새 형식이면 그 내용을 바꾸지 않고 다시 저장하므로 작업을 할 수 있다.

#### 변경 여부를 확인하지 못했을 때

암호 작업의 답을 받지 못하면 결과를 정하지 않고 `변경 완료 여부를 확인할 수 없음` 팝업을 보인다. `다시 확인`은 Tasty Hub의 상태를 읽기만 하고 변경을 다시 보내지 않는다. 확인되면 그에 맞는 화면으로 이어 간다.

- 새 복구 키를 만든 변경이면 확인될 때까지 Tasty가 그 키를 메모리에 두고, 변경이 확인된 뒤에만 보인다. 그동안 팝업을 닫을 수 없다. Tasty를 끄면 그 키는 사라진다.
- 설정 창을 닫거나 다른 페이지로 가도 남고, 이 페이지를 다시 열면 확인부터 한다. 그동안 로그아웃과 다른 저장 칸 작업은 할 수 없다.
- 로그인이 만료됐으면 같은 계정으로 다시 로그인한 뒤 자동으로 확인한다. 다른 계정으로 승인하면 그 로그인을 쓰지 않는다.

화면은 공용 `tasty_ui_widgets`의 `settings::settings_hub`가 그리고, 창의 상태는 `src/view/settings/ui/settings_hub.rs`, 로그인과 진행 중인 작업은 `src/app/hub_account.rs`, 요청과 암호화는 `tasty-hub-account`가 맡는다.

### 플러그인 기여 페이지

플러그인이 설정 페이지를 contribute 하면 Appearance 의 sub-tab + Plugins 탭에 `(plugin_id, page_id)` 복합키로 나타난다. 등록된 plugin page 가 없으면 Plugins 탭/해당 sub-tab 이 비거나 사라진다.

### Frame rate

Terminal › Frame rate 는 다시 그리기 빈도 상한 두 행이다. 행마다 공용 Select(`field-width-lg`)이고 두 행 앞에 공통 설명을 담은 정보 안내 줄이 있다. 저장한 값이 언제 적용되는지는 안내하지 않는다.

| 행 | 키 | 기본값 | 동작 |
|---|---|---|---|
| Output frame rate | `performance.output_redraw_fps` | 30 | 터미널 출력이 일으키는 다시 그리기의 초당 상한 |
| Input frame rate | `performance.input_redraw_fps` | 60 | 사용자 입력(입력 에코 포함)이 일으키는 다시 그리기의 초당 상한 |

- 선택지는 15 · 30 · 60 · 120 · 144 · 240 fps 중 연결된 모니터의 가장 높은 주사율(반올림 Hz, 주사율을 보고하지 않는 모니터는 60으로 센다) 이하의 값과, 맨 끝 Match monitor(`-1`, 모니터 주사율까지)다. 섹션을 그릴 때마다 모니터 목록을 다시 읽으므로 목록을 열 때 그때 연결된 모니터를 따른다.
- 저장 값이 가장 빠른 모니터보다 높으면 공용 `(unknown)` 행 대신 Match monitor 앞 숫자 순서 자리에 `<값> fps (above monitor)` 행으로 선택해 둔다. 트리거도 같은 문구다. 이 행을 다시 골라도 값은 그대로이고 다른 값을 고를 때만 바뀐다.
- 설정 창 Save 는 열린 창 전부에 바로 적용된다(다음 다시 그리기 요청부터). `config.toml` 을 직접 고치면 실행 중인 Tasty 는 파일을 다시 읽지 않으므로 재시작해야 적용된다.
- 적용값은 창이 있는 모니터의 주사율을 넘지 않는다. 파일의 목록 밖 값은 읽을 때 기본값으로 바뀐다.
- 동작 규칙: [GPU 렌더링 — 상한값](../../dev-guide/gpu-rendering.md#상한값). 시험: `src/view/settings/ui/tabs/frame_rate.rs`(트리거 문구, 고른 값 저장, 범위 밖 저장 값 보존), `crates/tasty-settings/src/redraw_cap.rs`(선택지 계산).

### 바 배치 — Appearance › Bars

메인 창의 바 배치(최상위 표 `[bars]`)는 Appearance › Bars 에서, 도구 모음의 항목은 Appearance › Toolbars 에서 고친다. 네 변의 바 `[bars.left]`·`[bars.right]`(`on`·`width`·`widgets`, 기본 왼쪽만 켜짐)·`[bars.top]`·`[bars.bottom]`(`on`·`widgets`), 모서리 `[bars.corners]`, 도구 모음 번호마다의 항목 `[bars.toolbars]`(기본 `"1" = ["tools", "plugins", "accounts", "settings"]`), 다음 도구 모음 번호 `[bars] next_toolbar`(기본 2)가 여기에 든다. 위젯 항목은 `{ kind, length, n }`이고 폭 단계는 `narrow`·`medium`·`wide`(기본 `medium`)다. 예전 `[bars] sidebar`는 은퇴한 키다(경고 로그, 값을 옮기지 않음, 다음 저장에서 빠짐). `config.toml` 을 고친 뒤 다시 시작하거나(실행 중인 Tasty 는 파일을 다시 읽지 않는다) debug 빌드의 `tasty debug settings apply` 로도 바꾼다.

- 위에 메인 창 그림이 있다. 켜진 바는 위젯 칩과 함께, 꺼진 바는 점선 자리(`+`, 도움말 `{변}: Off`)로 그리고, 모서리는 그 모서리를 가진 바가 차지한다. 변을 누르면 그 바를 고르고(처음은 왼쪽 사이드바), 모서리 버튼(도움말 `모서리 이름` + `Taken by {바}`)은 그 모서리를 만나는 다른 바에 준다.
- 고른 바의 이름 아래에 `Use this bar` 스위치, 사이드바면 `Width`(Narrow·Medium·Wide) 가 선다.
- `Widgets` 는 놓인 순서대로 한 줄씩이다: 번호, 이름(플러그인 위젯은 점), 길이 선택(워크스페이스만 사이드바에서 Fill, 그 밖은 Fixed), px 입력(1 ~ 8192, 범위 밖은 맞추고 숫자가 아니면 버린다), 위·아래 이동, Move to 메뉴, 지우기. 바가 꺼져 있으면 목록 위에 `This bar is off…` 가 서고 놓인 위젯 행은 비활성으로 남는다. 위젯이 없으면 `No widgets on this bar.` 가 목록 대신 선다.
- `Add widget` 메뉴와 Move to 메뉴는 놓을 수 없는 항목을 흐리게 두고 이유(`Sidebars only`·`This bar is off`·`Already placed`)를 도움말로 보인다. 메뉴는 포인터로 열어도 연 버튼에 포커스가 가고, ↑·↓·Enter·Space 로 고르며 Esc 로 닫는다(버튼에 포커스가 돌아온다). Tab·Shift+Tab 은 메뉴를 닫고 버튼 옆 컨트롤로 간다. 도구 모음 번호가 소진되면 새 도구 모음 항목은 나오지 않는다. 새 도구 모음은 `next_toolbar` 번호를 받고 `[bars.toolbars]` 에 빈 목록으로 생기며, 도구 모음을 지우면 그 목록도 지운다.
- 새 위젯의 길이: 사이드바에서는 표의 시작 길이(워크스페이스는 Fill), 위·아래 바에서는 표의 시작 길이와 UI 배율 1 에서 잰 내용 길이(4 의 배수로 올림) 중 큰 값이다. 워크스페이스는 사이드바에만 놓이고, 그 길이를 Fixed 로 바꾸면 240 에서 시작한다.
- 다른 변으로 옮긴 위젯의 길이: 위·아래 바로 옮기면 어느 바에서 왔든(위에서 아래로도) 새 위젯과 같은 가로 시작 길이에서 다시 시작한다. 사이드바로 옮기면 Fill 은 Fill 로, 다른 사이드바에서 온 고정 길이는 그대로 남고, 위·아래 바에서 왔으면 표의 세로 시작 길이다.
- Toolbars 는 위에 `Toolbar` 선택(놓인 도구 모음을 번호 순서로 `Toolbar N · 바 이름`, 꺼진 바에 놓인 것 포함)을 두고, 그 아래 미리보기(그 바가 그리는 모양: 사이드바면 그 폭 단계로 세로, 상·하 바면 가로, UI 배율 1, 누름·키·포커스를 받지 않고 앱이 모르는 항목만 포인터를 올리면 id 툴팁을 보임)와 항목 목록(번호, 아이콘, 이름, 메뉴를 여는 항목이면 `Menu` 태그, 위·아래 이동, 지우기)을 둔다. `Add item` 메뉴는 앱 항목(Tools·Plugins·Accounts·Settings·Collapse)만 갖고, 이 도구 모음에 이미 있는 항목은 `Already in this toolbar` 이유와 함께 흐리게 둔다. Collapse 글리프는 도구 모음이 선 변을 따른다. 앱이 모르는 id 는 미리보기에 `unknownItem` 아이콘으로, 행에 그 글리프와 적힌 그대로의 id(mono, 한 줄, 말줄임, 툴팁은 id 전체)로 서고 위·아래·지우기는 저장 목록 위치로 한다. 항목이 없으면 `No items in this toolbar.`, 놓인 도구 모음이 없으면 `No toolbar is placed. Add one to a bar in Bars.` 가 선다. 고른 번호가 사라지면 첫 번호를 보인다. Bars 와 같은 초안을 읽어 Bars 에서 더한 도구 모음이 바로 보인다.
- 그리기만 해서는 `[bars]` 를 바꾸지 않는다. 편집(바 켬·폭·모서리 포함)은 성공하면 `[bars]` 를 정규화한 꼴로 쓴다. 고른 변은 창이 열린 동안 남고(Save 가 거절돼도 남는다), 다른 L1·L2 항목으로 가면 열린 메뉴와 입력 중인 길이를 버린다(고른 도구 모음은 남는다).

설정 창 Save 는 `[bars]` 를 한 값으로 병합한다: 창이 `[bars]` 를 건드리지 않았으면 현재 값이 그대로 남고, 창과 현재가 다르게 바꿨으면 창의 `[bars]` 전체를 쓰고 충돌 `bars` 하나를 알린다. 동작 규칙: [사이드바 — 영역 구성](../sidebar/index.md#영역-구성), [상단바·하단바](../top-bottom-bars/index.md).

상단바·하단바와 모서리도 같은 표의 하위 표다.

| 키 | 값 | 기본값 |
|---|---|---|
| `[bars.top] on`·`[bars.bottom] on` | 불 | `false` |
| `[bars.top] widgets`·`[bars.bottom] widgets` | 표 배열. 항목 하나는 `kind`(`"logo"`·`"notifications"`·`"toolbar"`), 생략할 수 있는 `length`(UI 배율 1의 px, 정수), 도구 모음이면 `n`(그 번호의 `[bars.toolbars]` 목록) | 빈 배열 |
| `[bars.corners] top_left`·`top_right`·`bottom_left`·`bottom_right` | 그 모서리에서 만나는 두 변 이름 중 하나(`top_left`는 `"top"`·`"left"` 등) | 좌·우 변(`"left"`·`"right"`) |

아래 예는 기본 왼쪽 사이드바의 로고와 도구 모음 1을 상단바로 옮기고, 상단바가 위 두 모서리를 갖게 한다. 로고는 한 번만 놓이므로 사이드바 목록에서 뺐다.

```toml
[bars.left]
widgets = [
  { kind = "workspaces", length = "fill" },
  { kind = "notifications", length = 60 },
]

[bars.top]
on = true
widgets = [
  { kind = "logo", length = 100 },
  { kind = "toolbar", length = 320, n = 1 },
]

[bars.toolbars]
"1" = ["tools", "plugins", "settings"]

[bars.corners]
top_left = "top"
top_right = "top"
```

- `length`가 없거나 1 미만(0·음수)이거나 정수가 아니면(`length = "x"` 같은 글자, 상·하 바의 `"fill"`) 그 종류의 가로 시작 길이(UI 배율 1에서 로고 100, 알림 232, 도구 모음 376)로 읽는다.
- 모르는 `kind`와 상·하 바의 `"workspaces"`(사이드바에만 놓임)는 버린다. 로고·워크스페이스·알림은 창 전체에서 한 번, 도구 모음은 번호마다 한 번만 남는다: 켜짐과 무관하게 변 순서 왼쪽 → 위 → 오른쪽 → 아래, 목록 안에서는 앞에서부터 첫 것만 남는다. 그래서 로고를 상단바에 놓으려면 사이드바 목록에서 빼야 한다. `n`이 없거나 범위 밖인 도구 모음은 새 번호(`[bars] next_toolbar`부터)와 빈 목록을 받는다. 모르는 폭 단계는 `medium`, 모르는 모서리 값은 기본 변으로 읽는다.
- `kind`·모서리 값·`length`의 글자는 문자열이고 `length`·`n`의 숫자는 부호 있는 정수라, 모르는 값·0·음수는 파일 읽기를 지난다. `length = true`·`n = "1"`·`on = 1`처럼 타입이 틀린 값만 파싱 오류(파일 전체를 기본값으로 읽음)가 된다.
- 위 규칙은 읽는 쪽(배치·그리기)과 설정 정규화(첫 GUI 부팅, 새 창)가 같은 함수로 적용하고, 정규화는 고친 값을 파일에 쓸 꼴로 바꾼다. 설정 창의 편집도 성공하면 같은 꼴로 되쓴다: 네 변의 `widgets`(버린 항목을 빼고 `length`와 도구 모음 `n`을 채운 꼴), `[bars.toolbars]`(놓인 번호의 목록만, 목록 안 중복 id는 첫 것만), `next_toolbar`, 모르는 `width`·모서리 값(기본으로)이다. `on`은 켜거나 끈 바의 것만 바뀐다.
- 파일을 고치면 다시 시작한 뒤 적용된다. debug 빌드의 `tasty debug settings apply` 는 열린 메인 창의 다음 프레임 배치에 바로 들어간다.
- 동작 규칙: [상단바·하단바](../top-bottom-bars/index.md).

### 장비 예산 — Misc › Resource budget

장비 예산(표 `[agent]` 의 `budget_cpu_millicores`·`budget_memory_mib`, 정수, 기본 없음 = 제한 없음)과 세션 종류별 사용량 값(표 `[agent.budget_sessions.<종류>]` 의 `cpu_millicores`·`memory_mib`, 정수, 기본 없음 = 0)은 설정 창 Misc 의 마지막 서브탭 Resource budget 에서 고친다. `tasty agent budget-set` 도 설정 창 Save 와 같은 경로로 바꾸고 저장하며, `config.toml` 을 고친 뒤 다시 시작해도 된다.

이름 붙인 한도(표 `[agent.budget_limits]` 의 `<이름> = <전체 양>`, 1 이상의 정수)는 이 페이지에 칸이 없다. `tasty agent budget-set --limit <이름>=<양>`·`--clear-limit <이름>` 으로 정하거나 `config.toml` 을 고친 뒤 다시 시작한다([이름 붙인 한도](../agent-collaboration/index.md#장비-예산과-이름-붙인-한도)).

- 칸은 CLI 가 받는 글자를 그대로 받는다: CPU 는 코어 수(`2`, `0.5`)나 밀리코어(`1500m`), 메모리는 `Ki`·`Mi`·`Gi`·`Ti`(1024 기준)를 붙인 정수나 단위 없는 바이트 수다. 예산은 내림, 세션 사용량은 올림으로 읽는다(`budget-set` 과 같다). 저장한 뒤 칸은 저장 값의 표기(`1500m`, `48Gi`)로 보인다.
- 빈 칸도 값이다. 장비 예산의 빈 칸은 제한 없음이고 칸 뒤에 "no limit" 이 보인다. 세션 사용량의 빈 칸은 0 이고 칸 뒤에 "counts as 0" 이 보인다. 세션 종류의 두 축이 모두 비면 그 종류의 표를 지운다.
- 입력 중에는 보정하지 않고 Enter 나 포커스 이동에서 확정한다. 상한(CPU 1000000m, 메모리 4294967295 MiB)을 넘는 값은 확정 전까지 칸 테두리와 범위 줄("At most …. Value to save: ….")로 알리고 확정하면 상한으로 저장한다. 읽을 수 없는 글자는 줄 없이 마지막 값으로 돌아간다. 장비 예산 값이 0 으로 저장되면(1 MiB 미만의 메모리, `0`) 그 자원을 요구하는 task 가 시작할 수 없다는 경고 한 줄이 칸 아래에 붙는다.
- 칸 아래 읽기 전용 줄은 이 장비에서 잰 값이다: 장비 예산 칸은 논리 코어 수와 전체 메모리(잴 수 없으면 "Measurement unavailable"), 세션 사용량 칸은 그 종류 세션의 잰 평균(없으면 "No measurements yet")이다. 잰 값은 칸을 채우지 않고, 창을 열 때 읽은 값이다.
- 잰 평균은 창을 열 때 떠 있는 그 종류 세션들의 평균이다. 세션 하나의 값은 세션 프로세스와 자손 전부의 합이고, 메모리는 그때의 상주 크기, CPU 는 그 프로세스들이 쓴 CPU 시간을 세션이 떠 있던 시간으로 나눈 값이다. 닫힌 세션의 값은 남지 않는다. 앱을 다시 켠 뒤에는 그 뒤에 열린 세션만 잰다.
- 이 장비의 다른 Tasty 인스턴스가 예산을 설정해 돌고 있으면 안내 아래에 경고 상자가 보인다. 장부가 인스턴스마다 따로라 두 예산의 합이 장비를 넘을 수 있다는 뜻이고, 칸은 그대로 고칠 수 있다. 창을 열 때 판정한다.
- 세션 종류는 Claude 세션과 Codex 세션 둘이다. 그 밖의 종류의 값은 `budget-set --session` 이나 `config.toml` 로 적는다. 동작 규칙: [agent runner — 장비 예산](../../dev-guide/agent-runner.md#장비-예산).

## 인터페이스

- **사용자**: 사이드바 설정 버튼 → 모달, L1/L2 탐색, 편집 → Save/Cancel.
- **각 설정 도메인은 해당 기능으로 연결** (설정 창은 편집을 담당하고 동작 규칙은 각 기능 문서가 설명한다):
  - Keybindings → [`features/keybindings/`](../keybindings/index.md) / 키 매핑 정책 [`design/policies/key-mapping`](../../design/policies/key-mapping.md)
  - Appearance/Theme → [`design/systems/theme`](../../design/systems/theme.md)
  - Clipboard → [`features/clipboard/`](../clipboard/index.md) · Notifications → [`features/notifications/`](../notifications/index.md) · FileHandler(파일 서브탭) → [`features/file-handler/`](../file-handler/index.md) · Hook Handlers → [`features/webhook/`](../webhook/index.md)·[`features/hooks/`](../hooks/index.md)
  - Plugins → [`features/plugin-system/`](../plugin-system/index.md)
  - General › Language → [`features/language-packs/`](../language-packs/index.md) · 로더 규칙 [`dev-guide/i18n`](../../dev-guide/i18n.md)

## 비-목표

- 각 설정 항목의 *도메인 동작* (테마가 무엇을 바꾸나, 단축키가 무엇을 하나 등) — 설정 창은 *편집 표면* 일 뿐. 도메인은 각 기능/시스템 문서.

## Acceptance Criteria

- 사이드바 설정 버튼 클릭 시 설정 모달이 열린다 (L1 7탭).
- L1 탭 전환 시 좌측 L2 섹션 목록이 그 탭의 것으로 바뀌고 필터가 클리어된다.
- 편집 후 Save 시 영속 Settings 에 반영되고, Cancel 시 폐기된다.
- Given 설정 창에서 다른 항목을 고쳤다 When Display 의 배율 카드를 누른다 Then 본체가 바로 그 배율로 그려지고 다른 편집은 적용되지 않는다. Cancel 해도 배율은 남는다(`live_scale.rs` 시험, `gui_tests.rs` `picking_a_ui_scale_applies_before_save_and_survives_closing`).
- Given 설정 창이 열려 있다 When agent IPC 가 입력 규칙·원격 전송 폴더·웹훅 외부 허용을 바꾼 뒤 창에서 다른 항목을 바꾸고 Save 한다 Then IPC 가 바꾼 값과 창의 변경이 모두 남는다(`merge.rs` 의 `fields_the_window_did_not_change_keep_their_current_values`, `input_rules_merge_per_app`).
- Given 창과 다른 경로가 같은 필드를 다른 값으로 바꿨다 When Save 한다 Then 창의 값이 남고 그 경로가 warn 로그에 남는다(`a_field_changed_on_both_sides_takes_the_windows_value_and_is_reported`).
- Keybindings 에서 키 조합 녹화 시 충돌이 있으면 확인 팝업이 뜬다.
- Given 설정 창이 좁아 한 행의 컨트롤이 라벨 옆에 들어가지 않는다 When 그 서브탭을 연다 Then 그 행만 라벨 아래 행 시작 x 로 컨트롤이 내려가고, 창을 넓혀 16 이상 여유가 생기면 다시 나란해진다(`crates/tasty-ui-widgets/tests/it/settings_row_stack.rs`, `entries_tests::a_narrow_subtab_stacks_rows_and_starts_buttons_at_the_row_start`).
- Given 설정 파일의 디스크 보관 줄 수가 9223372036854775807 이다 When 성능 탭을 연다 Then 칸에 19자리가 그대로 보이고 칸 안에 모두 들어가며 값은 바뀌지 않는다(`number.rs` 시험).
- Given 정수 칸을 편집한다 When 글자를 더 친다 Then 다음 프레임에 칸이 한 글자만큼 자라고 값 앞부분이 칸 밖으로 밀리지 않는다(`number.rs` 시험).
- 플러그인이 설정 페이지를 contribute 하면 Plugins 탭/Appearance sub-tab 에 나타난다.
- Given 파일 행에 거절된 값이 있어 줄이 보인다 When 입력에 포커스를 넣어 값을 비우고 바로 아래 행의 체크박스를 눌렀다 뗀다 Then 체크박스가 켜지고 그 행은 뗀 다음 프레임에 올라간다(`field_error_tests.rs`).
- Given 정상 값을 입력 중이고 칸이 없다 When 거절될 값으로 고치고 아래 행의 체크박스를 눌렀다 뗀다 Then 누른 프레임에 테두리만 나타나고 체크박스가 켜진 뒤 다음 프레임에 줄이 열린다(`field_error_tests.rs`).
- Given 칸이 있는 값을 비운 채 아래 행을 누르고 있다 When 뗌 없이 창이 포커스를 잃는다 Then 칸이 닫히고 창에 돌아와도 눌림으로 치지 않는다(`field_error_tests.rs`).

> 모달 창이라 시각 검증은 스크린샷, draft/save·plugin page 등록은 시나리오로 검증.

## 구현

- `src/view/settings.rs` — `SettingsView`, `SettingsUiState`(draft/active_tab/sub-tab 상태).
- `src/view/settings/ui.rs` — `SettingsTab`(L1 7탭: General / Terminal / Appearance / Keybindings / FileHandler / Misc / Plugins), L2 enum 군 `GeneralSubTab` / `TerminalSubTab` / `AppearanceSubTab`(Theme / Colors / General / Display / Bars / Toolbars / Tasty / Terminal / Explorer / Plugin) / `MiscSubTab` / `PluginSubTab`, L2 필터. FileHandler 의 L2 는 `FileHandlerSubTab`(ExtensionMapping / Detectors / Handlers / HookHandlers).
- 언어 콤보: `src/view/settings/ui/tabs/general.rs` → `tasty_ui_widgets::language_select`(갤러리 Settings specimen 공유), 목록은 `SettingsUiState.languages`(창 오픈 시 `tasty_i18n::available_languages()` 1회).
- `src/app/settings/settings_change.rs` — 설정 변경 요청(`SettingsChange`)과 결과 채널(`SettingsDone`·`SettingsWait`), 결과 전달(적용·저장 결과와 거절을 기다리는 요청에 돌려주고 사용자 출처면 토스트). 바로 적용하는 경로와 category 초기화 뒤 journal 완료 경로가 같은 결과 전달을 쓴다. 단축키가 바뀌면 plugin에 `command.host_shortcut_changed`를 발행한다.
- 탭별: `src/view/settings/ui/tabs/*` + `keybindings_tab.rs` + `file_handler_tab.rs`(+ `file_handler_tab/hook_handlers.rs` — 훅 핸들러 레지스트리 편집).

## 화면

- [screens/settings.md](screens/settings.md) — 설정 창 레이아웃(L1 탭바 / L2 섹션 / 콘텐츠 / Save·Cancel)과 섹션별 연결.
