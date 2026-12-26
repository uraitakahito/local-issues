# 開発

## 道具

- Rust は `rust-toolchain.toml` の版（rustup が入れる）。
- 本は mdBook（`mdbook build docs`）。

## 確かめ

| 確かめ | 命令 | どこで流すか |
|---|---|---|
| 書き方 | `cargo fmt --all --check` | push の前（roster push）と CI |
| lint | `cargo clippy --locked --all-targets -- -D warnings` | push の前と CI |
| 試験 | `cargo test --locked` | push の前と CI |
| 本 | `mdbook build docs` | push の前と CI |
| 弱点と license | `cargo deny check advisories licenses` | CI（PR ごとと週に 1 度） |

push の前に流す物は `.claude/roles/config.jsonc` の `push` の欄に書く。

## 試験と例のデータ

この repo は公開なので、試験・例・docs のデータ（課題の Key・題・本文・owner の名）には、作り物と分かる物だけを使う（`EXAMPLE-1`・`example/repo#1`・`local-1`・`t-abcd`）。本物の課題の Key や中身・会社の課題の Key や題・会社の owner の名を書かない。CHANGELOG と commit に、この repo を作る roster の課題の Key（`AI-119` の段）を書くのは、作業の印で、データではない。

## crate

| crate | 中身 |
|---|---|
| `crates/core`（`local_issues_core`） | ローカルの課題の番号（`local-12`）と、結ぶ相手の Key（Jira・GitHub・roster）の読み。DB も網も持たない |

server と Smithy から作る骨は、後の段で足す。

## 作る段

roster の課題 AI-119 の計画（plan-6）の段のうち、この repo の物。

| 段 | 中身 |
|---|---|
| 1 | 骨（workspace・CI・本・roster の設定）と、Smithy の定義・server の骨・container |
| 3 | 課題の操作の中身・控え・release（0.1.0） |
| 4 | container を起こす（共通の DevOps） |
