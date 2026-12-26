# 変えたこと

## 未公開

- roster の設定（`.claude/roles/config.jsonc`）の `local-issues` の環境に、host を起こし直した後に `roster setup` が起こす `start`・確かめる `healthz`・版を比べる `version` を足した（AI-119 の段 4）。
- 定義の `Unavailable` の文に、書く操作の 503 の読み方（書けたか分からない・`CreateIssue` と `UnlinkIssue` の送り直し）を足した（文だけ。形は変えない）。

## 0.1.0

初めての release（2026-12-26。AI-119 の段 1・3）。課題を手元に置き、Jira・GitHub の課題の写しと結び、CEO が上げた課題を頭に並べ、外へ出す字を当てる。

- API（Smithy の定義・restJson1）: 課題を足す・読む・一覧（上げた課題が頭・ページ）・変える（待ちの `expectedWait` も）・結ぶ・外す・上げる・下げる、外の課題の写しを入れる（Key・URL・題・状態だけ）、外へ出す字の当て（`CheckOutbound`）、会社の GitHub の owner の一覧、動いているか（`/healthz`）。
- 番号と Key の読み（crate `local_issues_core`）: `local-<数>` は大文字・小文字を問わず読み、小文字で出す。GitHub の Key は小文字に寄せる。
- 守り: `Host` が 127.0.0.1・localhost でない要求と、browser の中のページからの書く要求を断る。本文は 4 MiB・5 秒まで。DB の file は 600。外へ出す字は記録に残さない。
- 控え: `GET /api/backup`（動かしたまま SQLite の file で返す）。
- image（`ghcr.io/uraitakahito/local-issues`）と、その確かめ（中身の一覧・設定・秘密の走査・動くか）・release の workflow。
- 本: 動かす（控えを取る・戻す）・API の決まり・API（Redoc）・release を出す・開発。
