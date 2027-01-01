#!/usr/bin/env bash
# image が、空の image の中で起き、/healthz に答え、外の Host と browser からの書き込みと大きすぎる本文を断り、
# 課題を書いて読み返し、控え（/api/backup）を取れ、止める合図で自分から終わり、同じ volume で起こし直しても課題が残るかを見る。
# 断る答えは restJson1 の形（X-Amzn-Errortype）。書く課題は作り物だけ。
# 使い方: ci/smoke-image.sh <image>
# container の名は smoke-local-issues にする（.claude/roles/config.jsonc の環境 local-issues の match（--name local-issues.box・
# -v local-issues-data* など）に当てないため）。
# 手元で流す時は、名と port を SMOKE_NAME・SMOKE_PORT で替えられる（既定は smoke-local-issues と 18880）。
# 終わりに、前に出したバージョンの image（SMOKE_PREVIOUS。既定は下の digest で留めた v0.2.1）が書いた volume を、
# この image で開けるか（移行を当てて、前の課題を読めるか）も見る。前のバージョンを替えるのは、移行を足したバージョンを出した後。
set -euo pipefail

usage='使い方: ci/smoke-image.sh <image>'
image=${1:?$usage}
if [ $# -ne 1 ]; then
  echo "$usage" >&2
  exit 2
fi
name=${SMOKE_NAME:-smoke-local-issues}
port=${SMOKE_PORT:-18880}
url=http://127.0.0.1:$port
tmp=${RUNNER_TEMP:-/tmp}

up() {
  for _ in $(seq 1 40); do
    if curl -fsS "$url/healthz"; then return; fi
    sleep 0.5
  done
  return 1
}
# 後片付け: container と volume を消す（落ちた時は、消す前に log を出す）。
cleanup() {
  for n in "$name" "$name-previous"; do
    if docker inspect "$n" >/dev/null 2>&1; then docker logs "$n" || true; fi
    docker rm -f "$n" >/dev/null 2>&1 || true
  done
  docker volume rm "$name-data" "$name-previous-data" >/dev/null 2>&1 || true
}
trap cleanup EXIT

docker run -d --name "$name" -p "127.0.0.1:$port:8080" -v "$name-data:/data" "$image"
up | tee "$tmp/healthz.json"
jq -e '.status == "ok" and (.version | length > 0) and (.now | length > 0)' "$tmp/healthz.json" >/dev/null
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
# Host が 127.0.0.1・localhost でない要求は 403（container の名で来た物も。読む側は Host を付け替える）。
test "$(code -H 'Host: evil.example' "$url/healthz")" = 403
test "$(code -H 'Host: local-issues.box:8080' "$url/healthz")" = 403
# browser の中のページからの書く要求（Origin の付いた POST）も 403。
test "$(code -X POST -H 'Origin: https://evil.example' "$url/healthz")" = 403
# 断る答えは、生成した層の誤りと同じ restJson1 の形（header に型の名・本文は JSON の message）。
for header in 'Host: evil.example' 'Origin: https://evil.example'; do
  curl -s -D "$tmp/forbidden-head.txt" -o "$tmp/forbidden.json" -X POST -H "$header" "$url/healthz"
  tr -d '\r' <"$tmp/forbidden-head.txt" | grep -qix 'x-amzn-errortype: forbidden'
  jq -e '.message | length > 0' "$tmp/forbidden.json" >/dev/null
done
# 本文は 4 MiB まで（越えれば 413 PayloadTooLarge）。
head -c $((4 * 1024 * 1024 + 1)) /dev/zero >"$tmp/large.bin"
test "$(code -X POST -H 'Content-Type: application/json' --data-binary "@$tmp/large.bin" "$url/healthz")" = 413
rm -f "$tmp/large.bin"
# 課題を書いて読み返す（番号は server が採り、大文字の番号でも読める）。
curl -fsS -X POST -H 'Content-Type: application/json' \
  -d '{"title":"作り物の課題","actor":"smoke"}' "$url/issues" >"$tmp/created.json"
jq -e '.issue.key == "local-1" and .issue.status == "todo"' "$tmp/created.json" >/dev/null
curl -fsS "$url/issues/LOCAL-1" >"$tmp/issue.json"
jq -e '.issue.title == "作り物の課題"' "$tmp/issue.json" >/dev/null
# 控えは SQLite の file（頭が決まった字 `SQLite format 3`）。
curl -fsS -o "$tmp/backup.db" "$url/api/backup"
test "$(head -c 15 "$tmp/backup.db")" = 'SQLite format 3'
rm -f "$tmp/backup.db"
# 止める合図（SIGTERM）で、自分から終わるか（PID 1 は受け口が無いと合図を無視する）。
docker stop "$name"
test "$(docker inspect -f '{{.State.ExitCode}}' "$name")" = 0
# （grep -q に pipe でつながない: grep が先に終わると、書く側が SIGPIPE で落ち、pipefail で全体が落ちる）
logs=$(mktemp)
docker logs "$name" >"$logs" 2>&1
grep -q 'signal SIGTERM' "$logs"
grep -q 'local-issues stopped' "$logs"
rm -f "$logs"
# 起こし直しても、volume の DB を開ける（当てた移行をもう一度当てようとして落ちない）。
docker start "$name"
up
# 起こし直しても、書いた課題が残っている。
curl -fsS "$url/issues" >"$tmp/list.json"
jq -e '[.issues[].key] == ["local-1"]' "$tmp/list.json" >/dev/null
docker rm -f "$name" >/dev/null
# 前のバージョンが書いた volume を開けるか。前の image で作り物の課題を書いて止め、同じ volume でこの image を起こす。
previous=${SMOKE_PREVIOUS:-ghcr.io/uraitakahito/local-issues:v0.2.1@sha256:4b478af852a38ccbe21c389ab589a4a9f6f78b804259fa4fe440a17714202dc5}
docker run -d --name "$name-previous" -p "127.0.0.1:$port:8080" -v "$name-previous-data:/data" "$previous"
up
curl -fsS -X POST -H 'Content-Type: application/json' \
  -d '{"title":"前のバージョンの作り物の課題","actor":"smoke"}' "$url/issues" >/dev/null
docker stop "$name-previous" >/dev/null
docker rm "$name-previous" >/dev/null
docker run -d --name "$name" -p "127.0.0.1:$port:8080" -v "$name-previous-data:/data" "$image"
up
curl -fsS "$url/issues/local-1" >"$tmp/previous.json"
jq -e '.issue.title == "前のバージョンの作り物の課題" and (.issue.parent == null) and (.issue.counterpart == null)' "$tmp/previous.json" >/dev/null
echo "image は動く（前のバージョンの volume も開ける）: ${image}"
