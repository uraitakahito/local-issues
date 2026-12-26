# 変えたこと

## 未公開

## 0.1.0 — 2026-12-26

初めての release。課題を手元に置き、Jira・GitHub の課題の写しと結び、CEO が上げた課題を頭に並べ、外へ出す字を当てる。


- 骨を置いた: workspace・純粋な計算の crate（`local_issues_core`。今は番号と Key の読みだけ）・CI・docs の本・roster の設定（AI-119 の段 1）。
- API の定義（Smithy。今は `GetHealth` だけ）と、そこから作る server の骨・OpenAPI を置き、server（守りの層・SQLite の表と 600 の file）を置いた（AI-119 の段 1）。
- image（Containerfile）と、その確かめ（中身の一覧・設定・秘密の走査・動くか）・release の workflow・本の公開・動かす手順を置いた（AI-119 の段 1）。
- 課題の操作を足した: 課題を足す・読む・一覧（上げた課題が頭）・変える（待ちの `expectedWait` も）・結ぶ・外す・上げる・下げる、外の課題の写しを入れる、外へ出す字の当て（`CheckOutbound`）、会社の GitHub の owner の一覧。控えの道 `GET /api/backup` と、本の「API の決まり」「控えを取る・戻す」も足した（AI-119 の段 3）。
