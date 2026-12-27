# 変えたこと

## 0.3.0

- **API を替える**（t-ga44）: 対の課題と子の課題を足した。
  - 課題（`GetIssue`・`ListIssues`・書く操作の答え）に任意の欄 `counterpart`（対の Jira・GitHub の課題の Key）・`counterpartRef`（その写し）・`counterpartLostAt`（roster が読めないと書いた時刻）・`parent`（親の課題）を足した。
  - `CreateIssue` に任意の `counterpart`・`parent` を足した。同じ外の課題の対が在れば 409 `CounterpartExists`（新しい誤りの型。在る課題の番号 `key` を持つ）。
  - `PairIssue`（`PUT /issues/{key}/counterpart`）: 在る課題を対にし、題を写しの題に替える（子はそのまま）。もう別の対を持つ課題・同じ外の課題の別の対が在れば 409。
  - `SyncCounterpart`（`PUT /counterparts`。Key は本文）: roster が読んだ対の外の課題を、1 つの transaction で書く（写しと、対の課題の題・状態（`category` から）・読めない印（`lost`）・移った先（`movedTo`））。対が無ければ 404。
  - `UpdateIssue`: `parent`・`clearParent` を足した。対の課題の題と状態を替える要求は 400（正本は Jira・GitHub）。読めない印の付いた対だけは、`note`（訳）を添えて `done` にでき、訳は本文の終わりに足す。
  - `ListIssues` の絞りに `parent`・`counterpart`・`hasCounterpart` を足した。
  - 親は在るローカルの課題 1 つで、自分・子孫（輪）・無い課題は 400。ローカルの課題どうしを `part_of` で結ぶのは 400（親を使う。前から在る結びはそのまま）。親が済んでも子は閉じない。
  - `CheckOutbound`: 対の課題の題は、写しの題（の頭の 200 字）と同じ時だけ当てない（もともと社の Jira・GitHub に在る字）。写しと違う題の対・子の課題の題・番号（対の番号も）は今どおり当てる。
- **DB の移行が在る**: `crates/server/migrations/0002_counterparts.sql`（課題に `counterpart`・`parent`・`counterpart_lost_at` を足し、対の一意の索引と親の索引）。今の行はみな空のまま。**当てた DB は 0.2.1 までのバージョンでは開けない**ので、上げる前に控えを取る（[動かす](docs/src/run.md) の「バージョンを上げる」）。0001 の settings の表の注（0.1.0 の時の字）の直しも、0002 の頭に書いた（出した移行は替えない）。
- docs: [API の決まり](docs/src/api.md) に対・親・読めない時・移った時と、新しい操作・誤りを書いた。[動かす](docs/src/run.md) の版を 0.3.0 にし、戻せない移行の注を足した。本の頭（`docs/src/index.md`）の「まだ版を出していない」を直し、持つ物に待ち・対・親を足した。README の「作りかけ」も今の作りに合わせた。
- image の動く確かめ（`ci/smoke-image.sh`）: 前に出したバージョン（`SMOKE_PREVIOUS`。既定は digest で留めた v0.2.1）が書いた volume を、新しい image で開けるか（移行を当てて前の課題を読めるか）も見る（[release を出す](docs/src/release.md) の「image に入る物」）。
- 定義の tag「設定」の説明（`model/smithy-build.json`）を「出してよい GitHub の owner の一覧」に直した（0.2.0 からそうなっていた）。
- 試験: 対の重なりの 409・`PairIssue`・`SyncCounterpart`（状態・題・読めない印を付ける・外す・移った時・無い対の 404）・対の題と状態の手の替えの断り・読めない対の済み（訳あり・無し）・親（付ける・外す・輪・無い親）・ローカルの課題どうしの `part_of` の断り・一覧の新しい絞り・外へ出す字の当て（写しと同じ題の対は当たらない・写しと違う題の対と子の題は当たる）・表の新しい決まり。

## 0.2.1

- **控えの道の守りを締める**（t-w33t。artifact-shelf 2.2.3・castlist 6.5.2・message-records 5.1.3 と同じ形）: `GET /api/backup` は、`Sec-Fetch-Site` が無いか `none`（人が URL を打った）の時だけ控えを作る。`Origin` の付いた要求と、`Sec-Fetch-Site` が `none` でない値（`same-origin`・`same-site`・`cross-site`・知らない値・空・`none` と並んだ値）の要求は、作る前に 403 で断る（`HEAD` も）。0.2.0 までは `cross-site` だけを断っていたので、127.0.0.1 の別の口のページの `<img src="http://127.0.0.1:8811/api/backup">` は `same-site` で通り、そのたびに DB をまるごと写していた。`curl`・roster はどちらの header も付けないので、今どおり取れる。API の形と DB は替わらない。
- 試験: 控えの道の試験を、読む接続をみな握ったまま断る形を GET・HEAD の両方で見る形にした（作ろうとする素の GET は 503 になる対照も）。そのため `Db::read` を crate の外から呼べるようにした。
- docs: [API の決まり](docs/src/api.md) に、控えの道の守りを書いた（今までは書いていなかった）。

## 0.2.0

- **API を替える**（AI-119 の brief-34・brief-41）: 外へ出す字の当てを、会社の owner の一覧（当てる先）から、出してよい owner の一覧（当てずに通す先）に替えた。`GetCompanyOwners`・`SetCompanyOwners`（`/settings/company-owners`）を外し、読む `GetAllowedOwners`（`GET /settings/allowed-owners`。一覧と最後に変えた時刻・道）を足した。一覧を書くのは host の口でなく、container の中だけの unix socket（`LOCAL_ISSUES_ADMIN_SOCKET`。既定 `/run/local-issues/admin.sock`・600）と、それへ送る CLI `local-issues-server allowed-owners set <名…>` だけ。`CheckOutbound` の答えの `ownersSet` を `allowedSet` に替えた。`CheckOutbound` は、的の repo の owner が一覧に在る時だけ当てず、ほか（一覧に無い owner・`repo` が無い・`gist`・一覧が空）はいつも当てる。
- 起こす時の環境変数 `LOCAL_ISSUES_ALLOWED_OWNERS`（`,` 区切り）: 一覧の行がまだ無い時だけ入れる（起こし直しても、後で替えた一覧を戻さない）。0.1.0 の会社の owner の行は読まなくなる（消さないので、0.1.0 へ戻せる）。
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
