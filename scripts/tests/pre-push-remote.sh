#!/usr/bin/env bash
# pre-push의 원격 확장 위임(R.1)을 일회용 저장소와 실제 Git으로 확인한다. Cargo와 검사 스크립트는 대역이다.
# 확장 대역은 push할 커밋을 새로 복제해 그 커밋의 훅을 돌리고 이번 요청의 결과 줄을 넘긴다(원격 칸이 하는 일과 같은 꼴).
# FAKE_MODE로 결과를 하나씩 어긋나게 해 훅이 push를 막는지 본다. 판정 조건의 정본은 훅의 R.1 구역이다.
# 사용: pre-push-remote.sh <pre-push 훅> <비어 있는 임시 폴더>
set -eu -o pipefail
hook="$1"
fixture="$(cd "$2" && pwd -P)"
local_vars="$(git rev-parse --local-env-vars)"
while IFS= read -r name; do
    [ -z "$name" ] || unset "$name"
done <<< "$local_vars"
unset PRE_PUSH_REQUEST_ID PRE_PUSH_ITEM_GROUP

fails=0
bad() {
    printf 'FAIL %s\n' "$*" >&2
    fails=$((fails + 1))
}
expect() {
    # $1 기대 종료 코드, $2 실제 종료 코드, $3 설명
    if [ "$1" = "$2" ]; then
        printf 'ok   %s (rc %s)\n' "$3" "$2"
    else
        bad "$3: 기대 rc $1, 실제 rc $2"
    fi
}

repo="$fixture/pushing repo"
mkdir -p "$repo/scripts" "$repo/.githooks" "$fixture/bin"
git -C "$repo" init -q
git -C "$repo" config user.name fixture
git -C "$repo" config user.email fixture@example.invalid
git -C "$repo" config commit.gpgsign false
git -C "$repo" config tag.gpgSign false
cp "$hook" "$repo/.githooks/pre-push"

# 대역 검사: 호출을 FAKE_CALLS에 기록하고 FAKE_FAIL_ARGS와 인자가 같은 cargo 호출만 실패시킨다.
cat > "$fixture/check" <<'CHECK'
#!/usr/bin/env bash
printf '%s %s\n' "$(basename "$0")" "$*" >> "$FAKE_CALLS"
# 맡긴 실행의 입력 변수가 검사까지 넘어오면 기록한다(검사 안의 시험이 그 값으로 훅을 부르게 된다).
[ -z "${PRE_PUSH_REQUEST_ID:-}${PRE_PUSH_ITEM_GROUP:-}" ] || printf 'LEAK %s %s\n' "$(basename "$0")" "${PRE_PUSH_ITEM_GROUP:-}" >> "$FAKE_CALLS"
printf 'test source_guards::fixture ... ok\n'
if [ "$(basename "$0")" = cargo ] && [ -n "${FAKE_FAIL_ARGS:-}" ] && [ "$*" = "$FAKE_FAIL_ARGS" ]; then
    exit 101
fi
[ "$(basename "$0")" != "${FAKE_FAIL_SCRIPT:-}" ] || exit 1
exit 0
CHECK
chmod +x "$fixture/check"
cp "$fixture/check" "$fixture/bin/cargo"
for gate in plugin-version-bump file-size intent-discipline allow-reason shared-walk-ratchet core-writer-ratchet shell-assets; do
    cp "$fixture/check" "$repo/scripts/check-$gate.sh"
done
# 이 저장소의 .gitattributes처럼 줄바꿈을 LF로 고정한다. 없으면 core.autocrlf=true(Windows 러너 기본)인 곳에서
# 확장 대역의 복제가 훅을 CRLF로 체크아웃해 원격 쪽 훅이 결과 줄을 내지 못한다.
printf '* text=auto eol=lf\n' > "$repo/.gitattributes"
printf 'original\n' > "$repo/original"
git -C "$repo" add -A
git -C "$repo" commit -qm original
base="$(git -C "$repo" rev-parse HEAD)"
printf 'changed\n' > "$repo/original"
git -C "$repo" commit -qam changed
head="$(git -C "$repo" rev-parse HEAD)"
# 둘째 브랜치: 훅이 같은 다른 커밋과 훅이 다른 커밋
git -C "$repo" branch side "$base"
git -C "$repo" worktree add -q "$fixture/side" side
printf 'side\n' > "$fixture/side/side"
git -C "$fixture/side" add side
git -C "$fixture/side" commit -qm side
side="$(git -C "$repo" rev-parse side)"
printf '# 다른 판\n' >> "$fixture/side/.githooks/pre-push"
git -C "$fixture/side" commit -qam 'other hook'
other_hook="$(git -C "$repo" rev-parse side)"
git -C "$repo" tag -a -m annotated v1 "$head"
tag_object="$(git -C "$repo" rev-parse v1)"

# 확장 대역. 커밋마다 새 복제에서 그 커밋의 훅을 돌린다.
ext="$repo/.git/hooks/pre-push.remote"
mkdir -p "$repo/.git/hooks"
cat > "$ext" <<'EXT'
#!/usr/bin/env bash
set -u
out="$1"; req="$2"; remote="$3"; url="$4"; shift 4
refs="$(cat)"
printf '%s\n' "$*" > "$FAKE_DIR/ext-args"
printf '%s\n' "$refs" > "$FAKE_DIR/ext-stdin"
[ "$FAKE_MODE" = transfer ] && exit 96
[ "$FAKE_MODE" = stale ] && req=00000000000000000000000000000000
i=0
for sha in "$@"; do
    i=$((i + 1))
    slot="$(mktemp -d "$FAKE_DIR/slot.XXXXXX")"
    git clone -q --no-checkout "$FAKE_REPO" "$slot" && git -C "$slot" checkout -q --detach "$sha" || exit 97
    mine="$(printf '%s\n' "$refs" | awk -v s="$sha" '$2 == s')"
    [ "$FAKE_MODE" = other-tip ] && mine="$(printf '%s\n' "$mine" | awk -v t="$sha" '{ $4 = t; print }')"
    fail_args="${FAKE_FAIL_ARGS:-}"
    [ "$FAKE_MODE" = fail-second ] && [ "$i" = 2 ] && fail_args='clippy --workspace --all-targets -- -D warnings'
    # $1 묶음(빈 값이면 전체), $2 cargo 실패 인자. 그 커밋의 훅을 돌려 이번 요청의 결과 줄만 낸다.
    run_slot() {
        if [ -n "$mine" ]; then
            (cd "$slot" && printf '%s\n' "$mine" | FAKE_CALLS="$FAKE_DIR/remote-calls" FAKE_FAIL_ARGS="$2" PRE_PUSH_ITEM_GROUP="$1" PRE_PUSH_REQUEST_ID="$req" bash .githooks/pre-push "$remote" "$url" 2>/dev/null | grep -E "^PRE_PUSH_(ITEM|RESULT) req=$req ")
        else
            (cd "$slot" && FAKE_CALLS="$FAKE_DIR/remote-calls" FAKE_FAIL_ARGS="$2" PRE_PUSH_ITEM_GROUP="$1" PRE_PUSH_REQUEST_ID="$req" bash .githooks/pre-push < /dev/null 2>/dev/null | grep -E "^PRE_PUSH_(ITEM|RESULT) req=$req ")
        fi
    }
    case "$FAKE_MODE" in
        split*)
            nocompile="$(run_slot nocompile '' || true)"
            compile="$(run_slot compile "$fail_args" || true)"
            res="$(printf '%s\n%s\n' "$nocompile" "$compile")"
            ;;
        *) res="$(run_slot '' "$fail_args" || true)" ;;
    esac
    case "$FAKE_MODE" in
        split-missing) res="$nocompile" ;;
        split-dup) res="$(printf '%s\n%s\n%s\n' "$nocompile" "$nocompile" "$compile")" ;;
        split-mixed) res="$(printf '%s\n%s\n' "$(run_slot '' '' || true)" "$nocompile")" ;;
        split-wrong) res="$(printf '%s\n' "$res" | sed 's/ group=nocompile id=B.18 / group=compile id=B.18 /')" ;;
        split-orphan) res="$(printf '%s\nPRE_PUSH_ITEM req=%s sha=%s group=all id=B.4 rc=0\n' "$res" "$req" "$sha")" ;;
        orphan-item) res="$(printf '%s\nPRE_PUSH_ITEM req=%s sha=%s group=compile id=B.4 rc=101\n' "$res" "$req" "$sha")" ;;
        split-tree) res="$(printf '%s\n' "$res" | sed -E "/ group=compile tree=/s/ tree=[0-9a-f]+ / tree=$FAKE_OTHER_TREE /")" ;;
        other-sha) res="$(printf '%s\n' "$res" | sed "s/sha=$sha/sha=$FAKE_OTHER/")" ;;
        drop-item) res="$(printf '%s\n' "$res" | grep -v ' id=B.10 ')" ;;
        swap-items) res="$(printf '%s\n' "$res" | sed -e 's/ id=B.12 / id=TMP /' -e 's/ id=B.14 / id=B.12 /' -e 's/ id=TMP / id=B.14 /')" ;;
        dirty) res="$(printf '%s\n' "$res" | sed 's/ clean=1 / clean=0 /')" ;;
        moved) res="$(printf '%s\n' "$res" | sed 's/ after=1 / after=0 /')" ;;
        other-hook) res="$(printf '%s\n' "$res" | sed -E 's/ hook=[0-9a-f]+ / hook=0000000000000000000000000000000000000000 /')" ;;
        other-tree) res="$(printf '%s\n' "$res" | sed -E "s/ tree=[0-9a-f]+ / tree=$FAKE_OTHER_TREE /")" ;;
        items-field) res="$(printf '%s\n' "$res" | sed -E 's/ items=[0-9]+ / items=1 /')" ;;
        duplicate) res="$(printf '%s\n%s\n' "$res" "$(printf '%s\n' "$res" | grep '^PRE_PUSH_RESULT ')")" ;;
        extra-sha) res="$(printf '%s\nPRE_PUSH_ITEM req=%s sha=%s group=all id=B.11 rc=0\n' "$res" "$req" "$FAKE_OTHER")" ;;
        garbage) res="$(printf '%s\nPRE_PUSH_RESULT garbage\n' "$res")" ;;
        no-file) rm -f "$out"; exit 0 ;;
        first-only) [ "$i" = 2 ] && res="" ;;
    esac
    [ -z "$res" ] || printf '%s\n' "$res" >> "$out"
done
# 결과는 맞게 쓰고 실패로 끝나는 확장(원격 정리 실패 등)도 거절돼야 한다.
[ "$FAKE_MODE" = fail-after ] && exit 1
exit 0
EXT
chmod +x "$ext"

FAKE_OTHER_TREE="$(git -C "$repo" rev-parse "$base^{tree}")"
export PATH="$fixture/bin:$PATH" FAKE_DIR="$fixture" FAKE_REPO="$repo" FAKE_OTHER="$base" FAKE_OTHER_TREE
export FAKE_CALLS="$fixture/calls"
# B.7은 넘겨받은 디자인 정본 경로가 있으면 받지 않는다. 대역 cargo는 그 경로를 읽지 않는다.
export TASTY_PAGE_DIR="$fixture/design-source"
refs="refs/heads/main $head refs/heads/main $base"

# $1 FAKE_MODE, $2 cargo 실패 인자, $3 ref 줄(없으면 refs). 훅의 종료 코드를 출력한다.
run_push() {
    local rc=0 input="$refs"
    [ "$#" -lt 3 ] || input="$3"
    : > "$FAKE_CALLS"
    : > "$fixture/remote-calls"
    rm -f "$fixture/ext-args" "$fixture/ext-stdin"
    (cd "$repo" && printf '%s' "$input" | FAKE_MODE="$1" FAKE_FAIL_ARGS="$2" bash .githooks/pre-push origin unused > "$fixture/out" 2>&1) || rc=$?
    echo "$rc"
}
lines() { wc -l < "$1" | tr -d ' '; }
# 버전 태그를 push할 때만 도는 검사(B.8)의 호출 기록.
release_call='cargo check --workspace --release --locked'

# 1. 정상: 원격 결과로 통과한다. 확장이 받은 인자·ref 줄은 이번 push의 것이고 이 머신의 검사 호출은 0이다.
expect 0 "$(run_push ok '')" "원격 결과가 맞으면 통과"
[ "$(cat "$fixture/ext-args")" = "$head" ] || bad "확장 인자: $(cat "$fixture/ext-args")"
[ "$(cat "$fixture/ext-stdin")" = "$refs" ] || bad "확장 stdin: $(cat "$fixture/ext-stdin")"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "이 머신에서 검사가 돌았다: $(cat "$FAKE_CALLS")"
[ "$(lines "$fixture/remote-calls")" = 14 ] || bad "원격 검사 호출 수 $(lines "$fixture/remote-calls")(B.9 하나와 빌드 항목 13개 호출)"
! grep -qx "$release_call" "$fixture/remote-calls" || bad "브랜치 push의 원격 실행이 release 검사를 불렀다"

# 2. 결과가 이번 push와 맞지 않으면 거절한다.
expect 1 "$(run_push other-sha '')" "결과 줄의 커밋이 다르면 거절"
expect 1 "$(run_push stale '')" "다른 요청의 결과(같은 커밋의 예전 결과)면 거절"
expect 1 "$(run_push other-tip '')" "원격이 받은 비교 tip이 다르면 거절"
expect 1 "$(run_push ok 'clippy --workspace --all-targets -- -D warnings')" "원격 검사 하나가 실패하면 거절"
expect 1 "$(run_push drop-item '')" "검사 줄이 모자라면 거절"
expect 1 "$(run_push swap-items '')" "검사 순서가 다르면 거절"
expect 1 "$(run_push items-field '')" "결과 줄의 검사 수가 목록과 다르면 거절"
expect 1 "$(run_push dirty '')" "원격 작업 트리가 검사 전에 커밋과 달랐으면 거절"
expect 1 "$(run_push moved '')" "원격 작업 트리가 검사 뒤에 바뀌었으면 거절"
expect 1 "$(run_push other-tree '')" "검사한 트리가 push할 커밋의 트리와 다르면 거절"
expect 1 "$(run_push other-hook '')" "원격이 다른 훅을 돌렸으면 거절"
expect 1 "$(run_push duplicate '')" "같은 커밋의 결과 줄이 둘이면 거절"
expect 1 "$(run_push extra-sha '')" "요청하지 않은 커밋의 줄이 있으면 거절"
expect 1 "$(run_push garbage '')" "형식이 틀린 줄이 있으면 거절"
expect 1 "$(run_push transfer '')" "확장이 실패(전송 실패)하면 거절"
expect 1 "$(run_push fail-after '')" "결과를 쓴 뒤 확장이 실패로 끝나도 거절"
expect 1 "$(run_push no-file '')" "결과 파일이 없으면 거절"

# 3. 커밋 여럿: 같은 커밋 ref 둘은 한 번 맡기고, 하나라도 실패하거나 빠지면 전체 거절.
null=0000000000000000000000000000000000000000
two="refs/heads/main $head refs/heads/main $base"$'\n'"refs/heads/copy $head refs/heads/copy $null"$'\n'"refs/heads/side $side refs/heads/side $base"
expect 0 "$(run_push ok '' "$two")" "커밋 둘(같은 커밋 ref 둘 포함)이 모두 맞으면 통과"
[ "$(cat "$fixture/ext-args")" = "$head $side" ] || bad "커밋 둘 확장 인자: $(cat "$fixture/ext-args")"
[ "$(lines "$fixture/ext-stdin")" = 3 ] || bad "커밋 둘 stdin 줄 수 $(lines "$fixture/ext-stdin")"
expect 1 "$(run_push fail-second '' "$two")" "둘째 커밋만 실패해도 거절"
expect 1 "$(run_push first-only '' "$two")" "둘째 커밋 결과가 빠지면 거절"

# 4. 훅 판이 지금 도는 훅과 다른 커밋은 맡기기 전에 거절한다.
expect 1 "$(run_push ok '' "refs/heads/side $other_hook refs/heads/side $base")" "push할 커밋의 훅이 지금 훅과 다르면 거절"
[ ! -e "$fixture/ext-args" ] || bad "훅 판이 다른데 확장을 불렀다"
cp -p "$repo/.githooks/pre-push" "$fixture/pre-push.orig"
printf '# 다른 판\n' >> "$repo/.githooks/pre-push"
expect 1 "$(run_push ok '')" "지금 도는 훅이 push할 커밋의 훅과 다르면 거절"
cp -p "$fixture/pre-push.orig" "$repo/.githooks/pre-push"

# 5. 주석 태그는 커밋으로 풀어 맡긴다. 커밋으로 못 푸는 객체는 거절한다.
expect 0 "$(run_push ok '' "refs/tags/v1 $tag_object refs/tags/v1 $null")" "주석 태그는 커밋으로 풀어 통과"
[ "$(cat "$fixture/ext-args")" = "$head" ] || bad "태그 확장 인자: $(cat "$fixture/ext-args")"
grep -qx "$release_call" "$fixture/remote-calls" || bad "버전 태그 push의 원격 실행이 release 검사를 부르지 않았다"
expect 0 "$(run_push split '' "refs/tags/v1 $tag_object refs/tags/v1 $null")" "버전 태그 push를 두 묶음으로 맡겨도 통과"
grep -qx "$release_call" "$fixture/remote-calls" || bad "버전 태그 push의 compile 묶음이 release 검사를 부르지 않았다"
# 커밋이 다른 브랜치와 버전 태그를 함께 push하면 태그의 커밋에서만 release 검사가 돈다.
expect 0 "$(run_push ok '' "refs/heads/side $side refs/heads/side $base"$'\n'"refs/tags/v1 $tag_object refs/tags/v1 $null")" "브랜치와 버전 태그의 커밋이 다르면 커밋마다 맞는 목록으로 통과"
[ "$(grep -cx "$release_call" "$fixture/remote-calls" || true)" = 1 ] || bad "release 검사가 태그의 커밋에서 한 번만 돌지 않았다"
blob="$(git -C "$repo" rev-parse "$head:original")"
expect 1 "$(run_push ok '' "refs/tags/b $blob refs/tags/b $null")" "커밋으로 못 푸는 객체는 거절"
[ ! -e "$fixture/ext-args" ] || bad "커밋으로 못 푸는 객체인데 확장을 불렀다"

# 6. 직접 실행(ref 없음)은 HEAD를 B.9 없이 맡긴다. 삭제할 ref만 있는 push는 이 머신의 B.9가 삭제를 기록하고
# 아무것도 맡기지 않는다. 삭제와 일반 push가 섞이면 push할 커밋만 맡긴다.
rc=0
: > "$FAKE_CALLS"
: > "$fixture/remote-calls"
(cd "$repo" && FAKE_MODE=ok bash .githooks/pre-push < /dev/null > "$fixture/out" 2>&1) || rc=$?
expect 0 "$rc" "직접 실행은 HEAD를 맡기고 통과"
[ "$(cat "$fixture/ext-args")" = "$head" ] || bad "직접 실행 확장 인자: $(cat "$fixture/ext-args")"
! grep -q 'check-plugin-version-bump' "$fixture/remote-calls" || bad "직접 실행인데 B.9가 돌았다"
# 마지막 실행의 B.9 로그에 삭제 기록이 $1개인지 본다.
deletes_logged() {
    local log_dir
    log_dir="$(sed -n 's/^push 전 검사를 시작합니다. 전체 로그: //p' "$fixture/out")"
    case "$log_dir" in /*) ;; *) log_dir="$repo/$log_dir" ;; esac
    [ "$(grep -c '삭제할 ref이므로' "$log_dir/B.9.log" || true)" = "$1" ]
}
skip_note='삭제할 ref만 있어 빌드 검사를 생략합니다'
deletes="(delete) $null refs/heads/old $base"$'\n'"(delete) $null refs/heads/older $base"
mixed="(delete) $null refs/heads/old $base"$'\n'"$refs"
expect 0 "$(run_push ok '' "$deletes")" "삭제할 ref만 있는 push는 빌드 검사 없이 통과"
deletes_logged 2 || bad "삭제 기록이 B.9 로그에 2개가 아니다"
grep -q "$skip_note" "$fixture/out" || bad "삭제만 하는 push에 생략 안내가 없다"
[ ! -e "$fixture/ext-args" ] || bad "삭제만 하는 push인데 확장을 불렀다: $(cat "$fixture/ext-args")"
[ "$(lines "$fixture/remote-calls")" = 0 ] || bad "삭제만 하는 push에서 원격 검사가 돌았다: $(lines "$fixture/remote-calls")"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "삭제만 하는 push에서 이 머신의 검사가 돌았다: $(cat "$FAKE_CALLS")"
expect 0 "$(run_push ok '' "$mixed")" "삭제와 일반 push가 섞이면 push할 커밋만 맡긴다"
deletes_logged 1 || bad "섞인 push의 삭제 기록이 B.9 로그에 1개가 아니다"
! grep -q "$skip_note" "$fixture/out" || bad "섞인 push인데 빌드 검사를 생략한다고 알렸다"
[ "$(cat "$fixture/ext-args")" = "$head" ] || bad "섞인 push 확장 인자: $(cat "$fixture/ext-args")"
[ "$(cat "$fixture/ext-stdin")" = "$refs" ] || bad "섞인 push 확장 stdin: $(cat "$fixture/ext-stdin")"
[ "$(lines "$fixture/remote-calls")" = 14 ] || bad "섞인 push의 원격 검사 호출 수 $(lines "$fixture/remote-calls")(14여야 한다)"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "섞인 push에서 이 머신의 검사가 돌았다: $(cat "$FAKE_CALLS")"
# 빈 Git 입력은 지금처럼 아무것도 하지 않는다.
expect 0 "$(run_push ok '' '')" "push할 ref가 없으면 생략"
[ ! -e "$fixture/ext-args" ] || bad "ref가 없는데 확장을 불렀다"

# 7. 설치 상태: 실행할 수 없는 확장은 거절, 맡긴 실행 안의 확장은 거절, 없을 때만 로컬, 필수 표지면 거절.
chmod -x "$ext"
if [ -x "$ext" ]; then
    # 실행 비트를 표현하지 못하는 OS(Windows의 Git Bash는 #! 줄로 실행 여부를 정한다)에서는 이 경우를 만들 수 없다.
    printf 'skip %s\n' "실행할 수 없는 확장이 있으면 거절 — 이 OS는 실행 비트를 지우지 못한다"
else
    expect 1 "$(run_push ok '')" "실행할 수 없는 확장이 있으면 거절"
    [ ! -e "$fixture/ext-args" ] || bad "실행 권한 없는 확장이 불렸다"
fi
chmod +x "$ext"
rc=0
(cd "$repo" && printf '%s\n' "$refs" | PRE_PUSH_REQUEST_ID=0123456789abcdef0123456789abcdef FAKE_MODE=ok bash .githooks/pre-push origin unused > "$fixture/out" 2>&1) || rc=$?
expect 1 "$rc" "맡긴 실행인데 확장이 또 있으면 거절"
mv "$ext" "$fixture/ext.saved"
expect 0 "$(run_push ok '')" "확장이 없으면 로컬 실행"
[ "$(lines "$FAKE_CALLS")" = 14 ] || bad "로컬 검사 호출 수 $(lines "$FAKE_CALLS")(14여야 한다)"
grep -q "^PRE_PUSH_RESULT req=none sha=$head .* items=13 rc=0\$" "$fixture/out" || bad "로컬 결과 줄이 없거나 다르다"
! grep -qx "$release_call" "$FAKE_CALLS" || bad "로컬 실행의 브랜치 push가 release 검사를 불렀다"
grep -q '^생략: cargo check --workspace --release --locked — 버전 태그 push가 아님$' "$fixture/out" || bad "release 검사를 생략한 기록이 없다"
expect 0 "$(run_push ok '' "$refs"$'\n'"refs/tags/v1 $tag_object refs/tags/v1 $null")" "확장이 없을 때 브랜치와 버전 태그를 함께 push하면 통과"
grep -qx "$release_call" "$FAKE_CALLS" || bad "로컬 실행의 버전 태그 push가 release 검사를 부르지 않았다"
expect 1 "$(run_push ok "${release_call#cargo }" "refs/tags/v1 $tag_object refs/tags/v1 $null")" "버전 태그 push에서 release 검사가 실패하면 거절"
for ref in refs/tags/nightly refs/tags/v1/rc refs/heads/v1; do
    expect 0 "$(run_push ok '' "$ref $head $ref $null")" "$ref push는 통과"
    ! grep -qx "$release_call" "$FAKE_CALLS" || bad "$ref push가 release 검사를 불렀다"
done
expect 0 "$(run_push ok '' "$refs"$'\n'"(delete) $null refs/tags/v0 $base")" "버전 태그 삭제와 브랜치를 함께 push하면 통과"
! grep -qx "$release_call" "$FAKE_CALLS" || bad "버전 태그 삭제가 release 검사를 불렀다"
# 로컬 실행도 같은 규칙이다. 삭제할 ref만 있으면 빌드 검사가 없고, 섞이면 전부 돌고, 직접 실행은 B.9만 뺀다.
expect 0 "$(run_push ok '' "$deletes")" "확장이 없을 때 삭제할 ref만 있는 push는 빌드 검사 없이 통과"
deletes_logged 2 || bad "로컬 실행의 삭제 기록이 B.9 로그에 2개가 아니다"
grep -q "$skip_note" "$fixture/out" || bad "로컬 실행의 삭제만 하는 push에 생략 안내가 없다"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "로컬 실행의 삭제만 하는 push에서 검사가 돌았다: $(cat "$FAKE_CALLS")"
expect 0 "$(run_push ok '' "$mixed")" "확장이 없을 때 삭제와 일반 push가 섞이면 로컬에서 모두 검사"
deletes_logged 1 || bad "로컬 실행의 섞인 push 삭제 기록이 B.9 로그에 1개가 아니다"
! grep -q "$skip_note" "$fixture/out" || bad "로컬 실행의 섞인 push인데 빌드 검사를 생략한다고 알렸다"
[ "$(lines "$FAKE_CALLS")" = 14 ] || bad "로컬 실행의 섞인 push 검사 호출 수 $(lines "$FAKE_CALLS")(14여야 한다)"
rc=0
: > "$FAKE_CALLS"
(cd "$repo" && bash .githooks/pre-push < /dev/null > "$fixture/out" 2>&1) || rc=$?
expect 0 "$rc" "확장이 없을 때 직접 실행은 HEAD를 로컬에서 검사"
[ "$(lines "$FAKE_CALLS")" = 13 ] || bad "로컬 직접 실행의 검사 호출 수 $(lines "$FAKE_CALLS")(B.9 없이 13이어야 한다)"
! grep -q "$skip_note" "$fixture/out" || bad "직접 실행인데 빌드 검사를 생략한다고 알렸다"
export FAKE_FAIL_SCRIPT=check-plugin-version-bump.sh
expect 1 "$(run_push ok '')" "로컬 실행에서 B.9가 실패하면 거절"
unset FAKE_FAIL_SCRIPT
[ "$(lines "$FAKE_CALLS")" = 1 ] || bad "B.9 실패 뒤 빌드 항목이 돌았다: $(cat "$FAKE_CALLS")"
git -C "$repo" config tasty.prePushRemote required
expect 1 "$(run_push ok '')" "tasty.prePushRemote=required인데 확장이 없으면 거절"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "필수 표지에서 검사가 돌았다"
# 삭제할 ref만 있는 push에는 맡길 검사가 없으므로 확장 설치 상태를 보지 않는다.
expect 0 "$(run_push ok '' "$deletes")" "필수 표지에 확장이 없어도 삭제할 ref만 있는 push는 통과"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "필수 표지의 삭제만 하는 push에서 검사가 돌았다: $(cat "$FAKE_CALLS")"
git -C "$repo" config --unset tasty.prePushRemote
mv "$fixture/ext.saved" "$ext"

# 8. 묶음: 확장은 nocompile·compile을 따로 돌려도 된다. 둘이 모두 맞을 때만 통과하고, 묶음 선택은 맡긴 실행에서만 받는다.
expect 0 "$(run_push split '')" "두 묶음 결과가 모두 맞으면 통과"
[ "$(lines "$fixture/remote-calls")" = 14 ] || bad "두 묶음의 원격 검사 호출 수 $(lines "$fixture/remote-calls")(14여야 한다)"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "두 묶음 위임에서 이 머신의 검사가 돌았다: $(cat "$FAKE_CALLS")"
! grep -q '^LEAK ' "$fixture/remote-calls" || bad "맡긴 실행의 입력 변수가 검사로 넘어갔다: $(grep -m3 '^LEAK ' "$fixture/remote-calls")"
expect 1 "$(run_push split-missing '')" "compile 묶음 결과가 빠지면 거절"
expect 1 "$(run_push split-dup '')" "같은 묶음 결과가 두 번이면 거절"
expect 1 "$(run_push split-mixed '')" "전체 결과와 묶음 결과가 섞이면 거절"
expect 1 "$(run_push split-wrong '')" "다른 묶음의 항목이 들어 있으면 거절"
expect 1 "$(run_push split-tree '')" "한 묶음만 트리가 다르면 거절"
expect 1 "$(run_push split-orphan '')" "결과 줄이 없는 묶음의 항목 줄이 있으면 거절"
expect 1 "$(run_push orphan-item '')" "all 결과에 실패한 compile 항목 줄이 붙어 있으면 거절"
expect 1 "$(run_push split 'clippy --workspace --all-targets -- -D warnings')" "compile 묶음 검사가 실패하면 거절"
mv "$ext" "$fixture/ext.saved"
rc=0
: > "$FAKE_CALLS"
(cd "$repo" && printf '%s\n' "$refs" | PRE_PUSH_ITEM_GROUP=nocompile bash .githooks/pre-push origin unused > "$fixture/out" 2>&1) || rc=$?
expect 1 "$rc" "맡긴 실행이 아닌데 묶음을 고르면 거절"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "묶음 선택을 거절했는데 검사가 돌았다: $(cat "$FAKE_CALLS")"
rc=0
(cd "$repo" && PRE_PUSH_REQUEST_ID=0123456789abcdef0123456789abcdef PRE_PUSH_ITEM_GROUP=fast bash .githooks/pre-push < /dev/null > "$fixture/out" 2>&1) || rc=$?
expect 1 "$rc" "모르는 묶음 이름은 거절"
grep -q 'nocompile이나 compile' "$fixture/out" || bad "모르는 묶음 거절 이유가 없다"
[ "$(lines "$FAKE_CALLS")" = 0 ] || bad "모르는 묶음인데 검사가 돌았다: $(cat "$FAKE_CALLS")"
# 확장이 없는 머신의 push에 요청 ID와 묶음을 함께 줘도 push는 통과하지 않는다. 결과 줄은 그대로 찍는다.
for group in nocompile compile; do
    rc=0
    : > "$FAKE_CALLS"
    (cd "$repo" && printf '%s\n' "$refs" | PRE_PUSH_REQUEST_ID=0123456789abcdef0123456789abcdef PRE_PUSH_ITEM_GROUP="$group" bash .githooks/pre-push origin unused > "$fixture/out" 2>&1) || rc=$?
    expect 1 "$rc" "확장 없는 push에 요청 ID와 $group 묶음을 주면 검사가 통과해도 거절"
    grep -q "^PRE_PUSH_RESULT req=0123456789abcdef0123456789abcdef sha=$head group=$group .* rc=0\$" "$fixture/out" || bad "$group 묶음 실행의 결과 줄이 없거나 실패로 적혔다"
    [ "$(lines "$FAKE_CALLS")" -gt 0 ] || bad "$group 묶음 실행에서 검사가 돌지 않았다"
done
mv "$fixture/ext.saved" "$ext"

if [ "$fails" -ne 0 ]; then
    echo "실패 ${fails}건" >&2
    exit 1
fi
echo "모두 통과"
