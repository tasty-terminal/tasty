
## SSH 검증 환경

- **`TASTY_SSH_VERIFY`(검증용 host key 예외)**: Tasty 나 `tasty` CLI 프로세스 환경에 이 변수가 있으면 값과 관계없이(존재만 본다) Tasty 가 실행하는 ssh 명령에 `-o StrictHostKeyChecking=accept-new` 를 넣는다. 사용자 확인 없이 자동 검증을 돌리기 위한 수단이며 사용자 가이드에는 싣지 않는다. 인자 순서는 터널·포트 발견은 tasty-network 의 `tasty-net-ssh`, 대화형 `tool ssh` 는 `crates/tasty-remote/src/ssh/mod.rs` 의 `push_common_opts` 가 정한다 — 이 옵션은 프로필 `extra_options` 보다 앞에 오고, 명령행 옵션이라 `~/.ssh/config` 보다도 우선한다(ssh(1) 은 같은 키의 처음 값을 쓴다). 그래서 처음 보는 host key 를 묻지 않고 `known_hosts` 에 추가한다. 이미 기록된 key 와 다르면 accept-new 도 연결을 거절한다. 변수가 없으면 Tasty 는 host key 옵션을 넘기지 않고 사용자 ssh 설정(설정이 없으면 ssh 기본값 `ask`)을 따른다. 읽는 곳은 `git grep -n TASTY_SSH_VERIFY` 로 찾는다(attach·auto-attach·원격 목록·`remote check`·프로필 감지·`tool ssh` 접속·포트 발견).
