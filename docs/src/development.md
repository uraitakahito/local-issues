# 開発

## 道具

- Rust は `rust-toolchain.toml` のバージョン（rustup が入れる）。
- 本は mdBook（`ci/docs-build.sh`。`mdbook build docs` に、ERROR・WARN の行の検査を足した物）。

## 確かめ

| 確かめ | 命令 | どこで流すか |
|---|---|---|
| 書き方 | `cargo fmt --all --check` | push の前（roster push）と CI |
| lint | `cargo clippy --locked --all-targets -- -D warnings` | push の前と CI |
| 試験 | `cargo test --locked` | push の前と CI |
| 骨の試験（定義の例から作った protocol の試験） | `cargo test --locked -p local_issues_sdk` | CI |
| 定義と生成した物が合うか | `ci/gen.sh --check` | CI |
| 定義が出したバージョンから壊れていないか | `ci/gen.sh --diff` | CI |
| 出した移行を替えていないか | `ci/check-migrations.sh` | push の前と CI |
| image に入ってよい物だけが入り、動くか | `ci/check-image.sh`・`ci/smoke-image.sh`（[release を出す](release.md) の「image に入る物」） | CI（job `image`）と release |
| 基の image の取り直しと予備への替え | `ci/test-pull-base-image.sh`（[release を出す](release.md) の「image に入る物」） | push の前と CI |
| 本（ERROR・WARN の行が出たら落とす） | `ci/docs-build.sh` | push の前と CI |
| 本の作りの検査の試験（偽の mdbook と、本物の mdbook で欠けた本の写し） | `ci/test-docs-build.sh --with-mdbook`（CI の job `test` は旗なしで偽の mdbook だけ） | push の前と CI |
| 弱点と license | `cargo deny check advisories licenses` | CI（PR ごとと週に 1 度） |

push の前に流す物は `.claude/roles/config.jsonc` の `push` の欄に書く。

## 試験と例のデータ

この repo は公開なので、試験・例・docs のデータ（課題の Key・題・本文・owner の名）には、作り物と分かる物だけを使う（`EXAMPLE-1`・`example/repo#1`・`local-1`・`t-abcd`）。本物の課題の Key や中身・会社の課題の Key や題・会社の owner の名を書かない。CHANGELOG と commit に、この repo を作る roster の課題の Key（`AI-119` の段）を書くのは、作業の印で、データではない。

## 手元で起こす

image の外で `local-issues-server` を起こす時は、DB と container の中だけの口の socket の置き場を、書ける所に替える（既定の `/data`・`/run/local-issues` は image の中の物。socket を作れないと、server は訳を出して起きない）。

```sh
LOCAL_ISSUES_DB=/tmp/local-issues/local-issues.db LOCAL_ISSUES_ADMIN_SOCKET=/tmp/local-issues/admin.sock LOCAL_ISSUES_LISTEN=127.0.0.1:18880 cargo run -p local-issues --bin local-issues-server
```

## crate

| crate | 中身 |
|---|---|
| `crates/core`（`local_issues_core`） | ローカルの課題の番号（`local-12`）と、結ぶ相手の Key（Jira・GitHub・roster）の読み。DB も網も持たない |
| `crates/server`（`local-issues`。binary `local-issues-server`） | server。生成した骨に処理を入れ、守りの層（`Host`・`Origin`・本文の上限・時間切れ）を前に掛ける。DB は SQLite（`crates/server/migrations/`）で、file は 600 |
| `crates/local-issues-sdk`（`local_issues_sdk`） | Smithy の定義 `model/` から smithy-rs が作った server の骨。手で直さない |

## 定義と生成

API は `model/model/local-issues.smithy` に Smithy で書く。定義を変えたら `ci/gen.sh` を流し、作り直した骨（`crates/local-issues-sdk/`）と OpenAPI（`docs/src/api-reference/local-issues.openapi.json`）を一緒に commit する。CI の `ci/gen.sh --check` が、入れてある物と定義が合うかを見る。

- 呼ぶ側（roster）の client は、roster の `cli/gen/gen.sh` が release の tag の定義から作る。
- 生成器（`model/smithy-build.json` の Maven の依存）を変えたら、`ci/gen.sh --lock` で `model/smithy-lock.json` を作り直して一緒に commit する。
- 要る物: curl・unzip・jq・shasum・rustfmt（Smithy の CLI は JRE を同梱しているので、Java は要らない）。

## 作る段

roster の課題 AI-119 の計画（plan-6）の段のうち、この repo の物。

| 段 | 中身 |
|---|---|
| 1 | 骨（workspace・CI・本・roster の設定）と、Smithy の定義・server の骨・container |
| 3 | 課題の操作の中身・控え・release（0.1.0） |
| 4 | container を起こす（共通の DevOps） |
