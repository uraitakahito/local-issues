# API の決まり

local-issues の API は、Smithy の定義（[`model/model/local-issues.smithy`](https://github.com/uraitakahito/local-issues/blob/main/model/model/local-issues.smithy)）が決める。protocol は restJson1。定義から作った OpenAPI は `docs/src/api-reference/local-issues.openapi.json` にある。この page は、定義の文を読む前の見取り図。

## 操作

| 操作 | 道 | すること |
|---|---|---|
| `GetHealth` | `GET /healthz` | 動いているか・バージョン・今の時刻 |
| `CreateIssue` | `POST /issues` | 課題を足す（番号は server が採る。答えは 201）。対の Key（`counterpart`）・親（`parent`）も付けられる |
| `GetIssue` | `GET /issues/{key}` | 課題 1 つ（本文・結び・結んだ外の課題の写し・対と親つき） |
| `ListIssues` | `GET /issues` | 一覧（本文は無い）。絞りは `status`・`linkedTo`・`parent`・`counterpart`・`hasCounterpart`、ページは `maxResults`・`nextToken` |
| `UpdateIssue` | `PATCH /issues/{key}` | 題・本文・状態・待ち・親を変える（送った欄だけ。対の題と状態は替えない） |
| `LinkIssue` | `PUT /issues/{key}/links` | 相手に結ぶ（在れば、そのまま） |
| `UnlinkIssue` | `POST /issues/{key}/unlink` | 結びを外す（無ければ 404） |
| `RaiseIssue` | `POST /issues/{key}/raise` | 上げた印を付ける（HUMAN の言葉と訳） |
| `LowerIssue` | `POST /issues/{key}/lower` | 上げた印を外す |
| `PairIssue` | `PUT /issues/{key}/counterpart` | 在る課題を外の課題の対にする（題を写しの題に替える） |
| `PutExternalRef` | `PUT /external-refs` | 外の課題の写し（Key・URL・題・状態だけ）を入れる |
| `SyncCounterpart` | `PUT /counterparts` | roster が読んだ対の外の課題を書く（写しと、対の課題の題・状態・読めない印・移った先を 1 度に） |
| `CheckOutbound` | `POST /check-outbound` | 外へ出す字が、ローカルの課題を写していないかを当てる |
| `GetAllowedOwners` | `GET /settings/allowed-owners` | 出してよい GitHub の owner の一覧（当てずに通す先）と、最後に変えた時刻・道 |

定義の外の手の道は、控えの `GET /api/backup` だけ（[動かす](run.md) の「控えを取る」）。

- `GET /api/backup` は、`Sec-Fetch-Site` が無いか `none`（人が URL を打った）の時だけ控えを作る。`Origin` の付いた要求と、`Sec-Fetch-Site` が `none` でない値（`same-origin`・`same-site`・`cross-site`・知らない値）の要求は、作る前に 403 `Forbidden` で断る（`cross-site` と `Origin` は 0.1.0 から、ほかは 0.2.1 から。t-w33t）。GET でも DB をまるごと写す重い仕事なので、ほかの site のページや 127.0.0.1 の別の口のページ（artifact-shelf の置いたページ・lightboard など）に `<img src="http://127.0.0.1:8811/api/backup">` を繰り返し読ませて、CPU と volume の書き込みを使わせない（中身はそのページから読めない）。browser はページから出した要求に `Sec-Fetch-Site` を必ず付け、ページはそれを替えられない。`curl`・roster はどちらの header も付けない（今どおり返す）。
- `HEAD /api/backup` は、控えを作らずに header（`Content-Type`・`Content-Disposition`）だけを返す（上の断る形の `HEAD` は 403）。

## 形の決まり

- **番号**: `local-<数>`。受ける時は大文字・小文字を問わず、返す時はいつも小文字。
- **結ぶ相手**: 別のローカルの課題（`local-3`）・roster の課題（`t-abcd`）・Jira の課題（`ABC-12`）・GitHub の Issue か PR（`owner/repo#12`）。GitHub の owner と repo は小文字に寄せて持つので、`Org/Repo#1` と `org/repo#1` は同じ相手で、同じ写しに当たる。Jira の project `LOCAL` は読まない（`LOCAL-12` はローカルの課題）。
- **対の課題**（0.3.0 から）: Jira・GitHub の共有の課題 1 つに、ローカルの課題 1 つを対にする（`counterpart` に外の課題の Key。GitHub は小文字に寄せる）。外の課題 1 つに対は 1 つで、同じ Key の対を足す・対にすると 409 `CounterpartExists`（本文の `key` に在る課題の番号）。対は `CreateIssue` の `counterpart` で作るか、在る課題を `PairIssue` で対にする（題を写しの題に替える。子はそのまま）。`CreateIssue` の `title` は 200 字までなので、外の課題の題が長ければ、送る側が頭の 200 字に切って送る（`PairIssue`・`SyncCounterpart` が写しの題から作る対の題と同じ字になる）。
  - 正本は Jira・GitHub。対の課題の題と状態は、roster の読み直し（`SyncCounterpart`）と `PairIssue` だけが書き、`UpdateIssue` で替えると 400 `ValidationException`。本文・待ち・親は替えられる。
  - 題: 課題の題は 200 字までなので、対の課題の題には写しの題（前後の空白を除いた物）の頭の 200 字を入れる（写しには全部）。
  - 状態: `SyncCounterpart` の `category`（`todo`・`in_progress`・`done`。roster が Jira の status category・GitHub の open と closed から決める）を、同じ名の状態にする。`category` が無いか、読めない（`lost: true`）時は替えない（読めない対を `UpdateIssue` で訳を添えて閉じた後、読み直しが前の写しの種類を送っても開き直さない）。
  - 読めない時: roster が外の課題を読めなければ `lost: true` を送り、`counterpartLostAt`（読めない間の初めの時刻）が付く（`url`・`title`・`state` は要るので、前に読んだ写しの `counterpartRef` をそのまま送る）。読めた `SyncCounterpart`（`lost` が無いか false）で外れる。読めない印の付いた対だけは、`UpdateIssue` で `note`（訳。1〜500 字）を添えて状態を `done` にできる（訳は本文の終わりに `済みにした訳（<書いた人>・<時刻>）: <訳>` の 1 行で足す）。ほかの時の `note` は 400。
  - 移った時: 外の課題が移ったら（Jira の課題の project の移しなど）、`SyncCounterpart` の `movedTo` に今の Key を送る。対の Key と写しの Key を今の Key に替え、前の Key の写しは消す（結びの相手の Key は替えない）。今の Key の対が別に在れば 409。
  - 答えの課題は `counterpart`（Key）・`counterpartRef`（写しが在る時の写し）・`counterpartLostAt` を持つ。
- **子の課題**（0.3.0 から）: ローカルの課題は、ローカルの課題 1 つを親に持てる（`parent`）。無い課題・自分・自分を祖先に持つ課題（輪）は 400。外すのは `UpdateIssue` の `clearParent: true`。親が済んでも子は閉じない。ローカルの課題どうしを `part_of` で結ぶのは 400（親を使う。前から在る結びはそのまま）。`part_of` は roster の課題・外の課題への「分けた一部」に使う。
- **一覧の並び**: 上げた印のある課題を、上げた時刻の新しい順に頭へ。その後に残りを作った順。読む側（roster・画面）は並べ替えない。
- **待ち**: `expectedWait` は `kind`（`build` か `deploy`）と `minutes`（1〜1440）。外すのは `UpdateIssue` の `clearExpectedWait: true`。
- **書いた人**: 書く操作の `actor`。local-issues は名を確かめない。上げる・下げる・出してよい owner を書くのを HUMAN だけに許すのは、roster の見分け。
- **外へ出す字の当て**: 的が出してよい owner の repo の時だけ当てない。ほか（一覧に無い owner の repo・的の無い送り・gist・一覧が空の時）は、いつも当てる。出してよい owner の一覧は、行がまだ無い時だけ、起こす時の環境変数 `LOCAL_ISSUES_ALLOWED_OWNERS` の名が入る。この口（host の口）では一覧を書けない。書くのは container の中だけの口（[動かす](run.md)の「出してよい owner の一覧」）。当たるのは `local-<数>`（大文字・小文字を問わない。対の番号も）と、8 字以上の課題の題。ただし対の課題の題は、写しの題（の頭の 200 字）と同じ時だけ当てない（もともと社の Jira・GitHub に在る字なので。写しの無い対・写しと題の違う対と、子の課題の題は当てる）。字は本文で受け、記録にも DB にも残さず、答えも当たった番号だけを返す。
- **誤り**: header `X-Amzn-Errortype` に型の名（`ValidationException`・`NotFound`・`CounterpartExists`・`Forbidden`・`PayloadTooLarge`・`InternalError`・`Unavailable`）、本文に `{"message": …}`（`CounterpartExists` は `key` も）。
- **書く操作の 503**: 5 秒の時間切れで返す 503 `Unavailable` は、待つのをやめただけで、書き込みは終わりまで走る（transaction の途中では捨てない）。書けたか分からないので、送り直す前に読んで確かめる。`Unavailable` は定義で `@retryable` なので、Smithy の client は自分から送り直すことがある（呼ぶ側は、書く操作の送り直しを切るか、次の形を前に置く）。
  - `CreateIssue`: 送り直すと、同じ課題が 2 つできうる。`ListIssues` で、送った題の課題が在るかを見てから送り直す。`counterpart` を付けた時は、送り直してよい（1 度目で作れていれば 409 `CounterpartExists` で、在る番号が返る）。
  - `UnlinkIssue`: 1 度目で外れていれば、2 度目は 404 `NotFound`。送り直した後の 404 は「外れている」と読む。
  - ほかの書く操作（`UpdateIssue`・`LinkIssue`・`RaiseIssue`・`LowerIssue`・`PairIssue`・`PutExternalRef`・`SyncCounterpart`）は、同じ物を送り直しても同じ形になる（変えた時刻・写した時刻は新しくなることがある）。ただし `UpdateIssue` の `note` は、送り直すと訳の行が 2 つ付く。`SyncCounterpart` の `movedTo` は、1 度目で移せていれば 2 度目は前の Key の対が無いので 404（`counterpart` に今の Key を送り直す）。
- **守り**: `Host` が 127.0.0.1・localhost でない要求と、`Origin` の付いた書く要求は 403。本文は 4 MiB まで、5 秒で答えられなければ 503。

## 外へつながない

local-issues は Jira・GitHub を読まない。外の課題の写しは、roster が読んで `PutExternalRef`（結びの相手の写し）・`SyncCounterpart`（対の写し）で送る。server に外の道具の認証も道も無い。
