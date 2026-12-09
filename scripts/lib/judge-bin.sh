# source용 도구 탐색 함수. resolve_judge는 stdout 대신 JUDGE_BIN으로 결과를 전달한다.
# 환경변수의 명시 경로를 우선하며, 없으면 CARGO_TARGET_DIR(있을 때)과 저장소 target의 debug/release를 차례로 찾는다.
# --check-fresh로 소스 일치를 확인하고, 자동 탐색은 확인을 통과한 첫 후보를 쓴다. 도구를 찾지 못해도 여기서 Cargo를 실행하지 않는다.
# shellcheck shell=bash

# 이유: source한 스크립트가 필요할 때 사용할 경로다.
# shellcheck disable=SC2034
JUDGE_SRC_DIR="crates/tasty-doc-guards/src"

# cargo는 상대 CARGO_TARGET_DIR를 호출 위치 기준으로 읽는다. 저장소 루트로 이동하기 전에 불러 지금 위치 기준
# 절대 경로로 고정해 내보낸다. 그래야 resolve_judge와 그 뒤의 cargo가 같은 target을 본다.
judge_pin_target_dir() {
    case "${CARGO_TARGET_DIR:-}" in
        '' | /* | [A-Za-z]:[\\/]*) ;;
        *) CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR"; export CARGO_TARGET_DIR ;;
    esac
}

# --check-fresh의 rc를 _jb_rc에 둔다. 0과 3은 쓸 수 있고, 1은 낡았고, 그 밖은 확인할 수 없다.
_judge_fresh_rc() {
    if "$1" --check-fresh "$2" >/dev/null 2>&1; then
        _jb_rc=0
    else
        _jb_rc=$?
    fi
}

resolve_judge() {
    # 실패한 호출에서 이전 결과를 반환하지 않도록 먼저 비운다.
    JUDGE_BIN=""
    _jb_name="$1"; _jb_env="$2"; _jb_root="$3"
    eval "_jb_bin=\${$_jb_env:-}"
    # 명시 경로가 잘못됐으면 기본 경로로 대체하지 않는다.
    if [ -n "$_jb_bin" ] && [ ! -x "$_jb_bin" ]; then
        echo "[judge] $_jb_env 가 가리키는 것이 실행 가능하지 않다: $_jb_bin" >&2
        return 0
    fi
    if [ -n "$_jb_bin" ]; then
        _judge_fresh_rc "$_jb_bin" "$_jb_root"
    else
        # cargo가 산출물을 저장소 밖에 두는 환경(CARGO_TARGET_DIR)에서는 그 아래를 먼저 본다.
        # 실행 가능한 후보 가운데 --check-fresh를 통과한 첫 후보를 쓴다. 바깥 target의 낡은 판정기가
        # 저장소 target의 최신 판정기를 가리지 않게 한다. 통과한 후보가 없으면 실행 가능한 첫 후보의 결과로 알린다.
        _jb_first=""; _jb_first_rc=""
        for _jb_cand in \
            "${CARGO_TARGET_DIR:+$CARGO_TARGET_DIR/debug/$_jb_name}" \
            "${CARGO_TARGET_DIR:+$CARGO_TARGET_DIR/release/$_jb_name}" \
            "$_jb_root/target/debug/$_jb_name" "$_jb_root/target/release/$_jb_name"; do
            if [ -z "$_jb_cand" ] || [ ! -x "$_jb_cand" ]; then continue; fi
            _judge_fresh_rc "$_jb_cand" "$_jb_root"
            if [ "$_jb_rc" -eq 0 ] || [ "$_jb_rc" -eq 3 ]; then _jb_bin="$_jb_cand"; break; fi
            if [ -z "$_jb_first" ]; then _jb_first="$_jb_cand"; _jb_first_rc="$_jb_rc"; fi
        done
        if [ -z "$_jb_bin" ] && [ -n "$_jb_first" ]; then _jb_bin="$_jb_first"; _jb_rc="$_jb_first_rc"; fi
    fi
    if [ -z "$_jb_bin" ]; then
        echo "[judge] $_jb_name 이 없다. 빌드 명령: cargo build -p tasty-doc-guards --bin $_jb_name" >&2
        return 0
    fi
    if [ "$_jb_rc" -eq 1 ]; then
        echo "[judge] $_jb_name 이 지금 소스로 지어진 것이 아니다 — 이전 소스의 결과를 쓰지 않도록 사용을 거부한다." >&2
        echo "        다시 빌드해라: cargo build -p tasty-doc-guards --bin $_jb_name" >&2
        echo "        (루트 패키지의 \`cargo build\`만으로는 이 도구를 빌드하지 않는다.)" >&2
        return 0
    fi
    if [ "$_jb_rc" -ne 0 ] && [ "$_jb_rc" -ne 3 ]; then
        echo "[judge] $_jb_name 의 소스 일치 여부를 확인할 수 없다(종료코드 $_jb_rc) — 없는 것으로 다룬다." >&2
        return 0
    fi
    # 이유: source한 스크립트가 이 변수로 결과를 받는다.
    # shellcheck disable=SC2034
    JUDGE_BIN="$_jb_bin"
}
