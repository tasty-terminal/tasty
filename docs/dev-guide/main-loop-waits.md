# 메인 루프에서 기다리지 않기

메인 루프 스레드가 멈추면 입력, 화면, 터미널 출력, IPC가 함께 멈춘다. 메인 루프에서 돌 수 있는 코드를 쓰거나 고칠 때 이 문서를 따른다.

메인 루프 스레드는 셋이다.

- 창 이벤트 루프(`src/app/event_handler.rs`)
- 창 스레드가 OS를 기다리는 동안 세션을 넘겨받는 `tasty-session-owner`(`src/app/native_owner.rs`)
- 헤드리스 메인 루프(`src/boot.rs`의 `run_headless`)

## 규칙

메인 루프에서 다음을 기다리지 않는다.

- 접속: 소켓 연결, 이름 풀이, 원격의 응답
- 외부 프로그램: 실행해서 끝나기를 기다리는 것, OS 기본 프로그램으로 여는 것
- 크기가 정해지지 않은 파일 일: 폴더 읽기, 사용자가 고른 파일의 읽기·복사, Git 조회. 응답 없는 마운트에서는 작은 파일도 끝나지 않는다.
- 다른 스레드가 오래 쥐는 잠금, 다른 스레드의 종료(`join`)

부팅의 첫 단계와 종료의 정해진 기한 안에서 기다리는 것은 예외다. 종료 때 worker를 기다리는 `Drop`은 `tasty_utils::thread_join::join_until`로 기한(5초)을 둔다.

## 옮기는 방법

1. 메인 루프에서 권한을 확인하고 대상을 정한다. 이때 필요한 값을 복사해 worker에 넘긴다.
2. worker가 일을 하고 결과를 돌려준다. 창에 돌려줄 결과는 채널에 넣고 `AppEvent`로 루프를 깨운다.
3. 결과를 쓸 곳(창, 연결, 플러그인)이 그사이 사라졌는지 확인한다.
4. 요청이 몰릴 때의 상한, 넘은 요청의 답, 순서, 종료 때 기다릴 일을 정한다.

이미 있는 worker를 먼저 쓴다.

| 하는 일 | 쓰는 것 |
|---|---|
| 링크·파일을 OS 기본 프로그램이나 지정한 프로그램으로 열기 | `src/app/files/os_open.rs`의 `OsOpens`. 창에서는 `pending_os_opens`에 넣는다 |
| attach client가 요청한 파일·Git 조회와 전송 저장 | `src/remote/host_jobs.rs`의 `HostJobs`. GUI와 헤드리스가 함께 쓴다 |
| 원격에서 받은 파일 조각 쓰기 | `crates/tasty-attach-client/src/file_download/disk.rs`의 `Disk` |
| Tasty 홈의 작은 파일 저장·읽기(원격 프로필, passkey, hook·file handler 규칙, 파일 처리기 선택 이력) | `src/app/files/file_writer/command.rs`의 `submit`. 맡긴 순서대로 하고 종료 때 비운다 |
| 닫은 터미널과 터미널 끄기의 화면 기록 저장 | 메인 루프는 줄을 나눠 갖는 `HistorySnapshot`만 뜨고 저장 worker가 직렬화한다 |
| 터미널 출력 observer의 파싱·필터·저장 | `src/runtime/terminals/output_observer/`의 sink별 worker |
| 구조에 들어가는 터미널 띄우기와 셸 통합 파일 쓰기 | `src/runtime/journaling/effect_runner/spawner.rs`의 `TerminalSpawner` |
| 팝업과 튜토리얼이 화면에 보이는 설정 파일의 다시 읽기 | `src/adapters/ui/file_view.rs`의 `FileView` |
| 자동실행 스크립트의 읽기와 승인 확인 | Lua worker(`LuaEngine::submit_loaded`) |
| 창 캡처의 GPU 결과 대기와 PNG 저장 | `src/gfx/gpu/screenshot.rs`의 `Saves`. 스레드 하나가 받은 순서대로 쓴다 |
| Tasty Hub 로그인의 키 저장소·기록 파일·Hub 요청 | `src/app/hub_account.rs`의 `HubAccount`. 메인 루프는 맡기고, 취소를 표시하고, 결과를 거둔다. 종료 때는 키 저장소와 기록 파일에 맡긴 일만 탐색기 파일 작업과 같은 기한 안에서 기다린다 |
| 경로가 폴더인지, 있는지 한 번 묻기 | `tasty_utils::path_probe` |

한 번으로 끝나는 일은 이름을 붙인 스레드 하나에 맡긴다. `pty.spawn`(`pty-spawn`), X11 클립보드 읽기(`x11-clipboard-read`), SSH 설정 읽기(`ssh-config-read`), [Windows 바로가기 대상 읽기](../concepts/path-resolution.md#바로가기-대상-shortcut_target)(`shortcut-read`), 테마 훑기(`theme-scan`), hub 설치(`hub-install`, 끝난 뒤의 등록까지 App이 맡아 팝업이 닫혀도 이어진다), hub에서 받아 푼 플러그인 폴더의 삭제(`hub-plugin-discard`), 알림음(`bell`)이 그렇다. 결과를 IPC로 답할 때는 `AppServices::reply_with_file`로 응답을 미루고 `reply_wake`로 루프를 깨운다.

## 경로 확인

`exists`나 `is_dir` 한 번도 응답 없는 마운트에서는 돌아오지 않는다. 메인 루프에서는 `tasty_utils::path_probe`로 묻는다. 정해진 스레드 몇 개가 확인하고, 메인 루프는 30ms(이미 막힌 확인이 있으면 5ms)까지만 기다린 뒤 답이 없으면 `None`을 받는다. `None`일 때 할 일은 부르는 쪽이 정한다. 대개 쓸 수 있는 경로로 보고 진행하고, 실제로 여는 worker가 실패를 알리게 한다. 그 worker가 정말 실패하는지 확인한다. 셸을 띄우는 라이브러리는 없는 폴더를 오류 없이 홈으로 바꾸므로, 요청이 명시한 `cwd`는 띄우는 스레드가 띄우기 직전에 다시 확인하고 아니면 실패로 답한다(`PreparationInput::cwd_required`, `pty.spawn`). 상속한 `cwd`와 이전 세션의 복원은 홈으로 대신한다. 메인 루프가 아닌 스레드에서는 그 자리에서 확인한다.

## 메인 루프에 남긴 것

다음은 기다릴 수 있지만 까닭이 있어 남겼다. 고칠 때 이 까닭이 아직 맞는지 먼저 본다.

- 글꼴 훑기와 사용자 글꼴 파일 읽기(`crates/tasty-font/src/lib.rs`): 칸의 크기가 정해져야 창의 첫 프레임과 터미널 크기를 정할 수 있다. 창을 만들 때와 글꼴 설정이 바뀔 때만 한다. 설정 창을 처음 그릴 때 만드는 글꼴 목록은 687면에 9~17ms라 그대로 뒀다.
- 실행할 셸의 경로 확인(`GeneralSettings::runtime_shell`): 새 터미널의 기록에 셸 경로를 적기 전에 정해야 한다.
- 탐색기가 X11 파일 클립보드를 읽는 것(`src/clipboard/files/x11.rs`): 사용자가 메뉴를 열거나 붙여넣을 때만 하고 500ms에서 끝난다.
- 플러그인 보조 채널의 첫 사용(`crates/tasty-host-plugin/src/process.rs`): 시작 직후의 호출을 위해 프로세스마다 한 번, 500ms까지 기다린다.
- 플러그인을 띄우기 직전의 패키지 SHA-256(`crates/tasty-host-plugin/src/package_files.rs`): 확인한 파일을 바로 띄워야 한다. release 빌드에서 15 MB에 약 28ms다(2026-12-23 측정).
- Tasty Hub 로그인을 시작할 때 127.0.0.1의 임의 포트를 여는 것(`Account::sign_in`): 브라우저에 줄 주소에 포트 번호가 들어가므로 먼저 열어야 한다. 이 컴퓨터 안에서 끝나는 호출이고 바깥의 응답을 기다리지 않는다. 브라우저의 답은 다른 스레드가 기다린다.
- 화면 글자 읽기의 `lines`(`crates/tasty-terminal/src/screen.rs`의 `screen_text_lines`): 메모리에서 끝난다. release 빌드에서 200줄에 0.1ms, 기본 스크롤백 전체인 10,000줄에 약 4ms, 100,000줄에 약 47ms다(2026-12-23 측정).
- 디스크 스크롤백(기본 꺼짐)의 페이지 쓰기: 화면 상태와 같은 잠금 안에서 순서를 지켜야 한다.
- 디스크 스크롤백을 켰을 때 화면 기록 스냅샷이 스크롤백 파일을 한 번 여는 것(`DiskScrollback::freeze`): 여는 동안 줄이 더해지거나 지워지지 않아야 한다. 파일은 임시 폴더에 있고 읽기는 저장 worker가 한다.
- 로그 쓰기: 프로세스가 죽기 직전의 줄까지 남아야 한다.

## 막는 장치

- 실행 중 단언: 메인 루프 스레드는 `tasty_utils::loop_thread::mark`로 자신을 표시한다. 끝나는 시간을 정할 수 없는 일을 하는 함수는 첫머리에서 `tasty_utils::loop_thread::assert_may_wait`를 부른다. 표시한 스레드에서 부르면 오류 로그를 남기고 debug 빌드에서는 panic한다. 그 경로가 실제로 실행돼야 잡힌다.
- 소스 검사: `crates/tasty-doc-guards/src/source_guards/loop_thread_waits.rs`가 메인 루프에서 도는 폴더의 막히는 호출 수를 상한과 비교한다. 다른 폴더의 함수를 불러 막히는 것과 잠금 대기는 잡지 못한다. 그런 함수에는 위 단언을 둔다.

시험은 시간을 재지 않는다. 막히는 쪽을 시험이 채널로 쥐고, 메인 루프 쪽 호출이 돌아온 것과 다른 요청이 끝난 것을 확인한 뒤 놓는다. 시험 스레드를 `mark`로 표시하면 파일 일이 메인 루프로 돌아왔을 때 단언이 실패한다.
