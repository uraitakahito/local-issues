# 動かす

local-issues は、公開済みの image を Docker などの container ランタイムで起動して使う。ランタイムは、OCI の image を動かせる物ならよい（Apple Container・Docker・Podman など。下の「container ランタイム」）。host（local-issues を動かす環境）の `127.0.0.1` だけに出し、LAN にもインターネットにも開かない。課題の中身は、container の volume の DB にだけ置く。

> [!WARNING]
> local-issues の container を起こす・止める・バージョンを上げる・消すのと、data の volume（`local-issues-data-v1`）に触るのは、**決まったメンバーだけ**がする。repo の `.claude/roles/config.jsonc` の環境 `local-issues` で、`--name local-issues.box`・`container stop local-issues.box`・`docker stop local-issues.box`・`podman stop local-issues.box`・`-v local-issues-data…` などに当たる命令は、ほかのメンバーには断られる（Apple Container・Docker・Podman の命令を見る）。ほかの container ランタイムの命令と、`docker run --name=local-issues.box` のように旗と値を `=` でつないだ命令は、断られないことがあるが、決まりは同じ。
>
> 止めると、roster task と、外へ出す字を当てる roster の守りが local-issues を読めなくなる。volume を消すと、課題が戻らない（戻せるのは写しからだけ）。

| 物 | 値 |
|---|---|
| image | `ghcr.io/uraitakahito/local-issues:v<version>`（[release](https://github.com/uraitakahito/local-issues/releases) に digest がある。arm64 だけなので、arm64 の host で動かす） |
| container | `local-issues.box`（`127.0.0.1:8811` → 中の 8080。メモリは 200 MiB（Apple Container で付けられる下限）、CPU は 1） |
| URL | host の roster からは `http://127.0.0.1:8811/`（道は [API の決まり](api.md)。控えの道だけ `/api/backup`）。同じ network の container（画面 local-issues-view）からは `http://local-issues.box:8080/` に `Host: 127.0.0.1` を付けて |
| DB | 名前つきの volume `local-issues-data-v1`（中の `/data/local-issues.db`。file は 600）。host の folder は mount しない |
| 設定 | 環境変数 `LOCAL_ISSUES_DB`（既定 `/data/local-issues.db`）・`LOCAL_ISSUES_LISTEN`（既定 `0.0.0.0:8080`）・`LOCAL_ISSUES_ADMIN_SOCKET`（container の中だけの口の socket。既定 `/run/local-issues/admin.sock`。作れないと server は訳を出して起きない）。image の既定のままでよい。初めの値の `LOCAL_ISSUES_ALLOWED_OWNERS` は下の「出してよい owner の一覧」 |
| 外へのつながり | 無い。Jira・GitHub の課題は roster が読み、写し（Key・URL・題・状態）を渡す |

## container ランタイム

このページの命令は、Apple Container の `container` で書く。Docker と Podman では、頭の `container` を `docker`・`podman` に替えて打つ。替えるだけでは通らないのは、次の 2 つ:

- `container list`: Docker・Podman では、`docker ps`・`podman ps`。
- `container system …`: Apple Container だけの命令。Docker・Podman では打たない（ランタイムは、それぞれの起こし方で起こす。名前で引くための用意は、下の「container の名前と DNS」）。

## container の名前と DNS

名前は `local-issues.box`。API を読む container と同じ network に置き、名前で引かせる。IP アドレスは起こし直すと替わりうるので、IP アドレスでは書かない。名前で引くための用意は、container ランタイムによって違う:

- **Apple Container**: 名前の `.` の後ろ（`box`）を DNS の domain として、同じ network（`default`）の container に名前で答える。domain `box` は、host に前からある物を使う（`container system dns list` に出る）。無い host では、`sudo container system dns create box` で作る（管理者のパスワードが要る）。
- **Docker・Podman**: 名前で引けるのは、自分で作った network の中だけ（初めからある network では引けない）。`docker network create <network>` で作り、local-issues と、API を読む container の両方の `run` に `--network <network>` を足す（バージョンを上げる時の `run` にも）。host からだけ読むなら、要らない。

### 同じ network の container からは、Host を付け替えて読む

local-issues が受けるのは、`Host` が `127.0.0.1`・`localhost` の要求だけ（ほかは 403）。browser で開いたほかのページが local-issues を読む・書く（DNS rebinding など）のを断るため。だから、中から読む側は、`http://local-issues.box:8080/` に `Host: 127.0.0.1` を付け替えて送る（名前のままの `Host: local-issues.box:8080` は 403）。

`Origin` の付いた書く要求（`GET`・`HEAD` のほか）も 403。roster は `Origin` を付けない。host の外（LAN・インターネット）からは、`-p 127.0.0.1:…` で出すので、そもそも届かない。

## 初めて起こす

```sh
container system dns list                    # Apple Container だけ。domain box が出るか（出なければ、上の節）
container image pull ghcr.io/uraitakahito/local-issues:v0.3.0
container image inspect ghcr.io/uraitakahito/local-issues:v0.3.0 | grep -o 'sha256:[0-9a-f]*'   # release の digest がこの中にあるか
container volume create local-issues-data-v1
container run -d --name local-issues.box -p 127.0.0.1:8811:8080 -v local-issues-data-v1:/data -e LOCAL_ISSUES_ALLOWED_OWNERS=example-user -m 200M --cpus 1 ghcr.io/uraitakahito/local-issues:v0.3.0
```

- digest の見方: `container image inspect` の行が出す値のどれかが、release の digest と同じならよい。Apple Container の `container image list` に出る digest は、Apple Container が付ける別の値なので、比べるのに使わない。
- `container volume create` は初めての時だけ。2 度目からは、volume はもうある。
- 起きる時に、まだ当てていない移行の SQL（`crates/server/migrations/`）を DB に当てる。DB の file が無ければ 600 で作り、在れば 600 に直す。

> [!WARNING]
> `-p` には必ず `127.0.0.1:` を書く。`-p 8811:8080` と書くと LAN に開く。

## 出してよい owner の一覧

外へ出す字の当て（`CheckOutbound`）は、的の repo の owner が「出してよい owner の一覧」に在る時だけ当てず、ほか（一覧に無い owner・gist・的の無い送り・一覧が空の時）はいつも当てる。一覧には、ローカルの課題の字を出してもよい個人の repo の owner を入れる（例の `example-user` を、使う人の owner に替える）。

- `-e LOCAL_ISSUES_ALLOWED_OWNERS=<名>,<名>` は、一覧の行がまだ無い時だけ、起きる時に入る（入った名は記録に `allowed owners seeded: …` と出る）。行が在れば（空の一覧でも）替えず、`allowed owners kept (already set)` と出る。起こし直すたびに付けてよい。
- 後で替えるのは、container の中だけの口（unix socket `/run/local-issues/admin.sock`。600。volume にも port にも出さない）だけ。host の口（8811）には書く操作が無い（AI が script で HTTP を書いても一覧は変わらない）。

  ```sh
  container exec local-issues.box /local-issues-server allowed-owners set example-user other-user   # 一覧を置き換える（残す名をみな書く）
  ```

  答えは `{"before":[…],"owners":[…],"updatedAt":"…","updatedBy":"admin-socket"}`（前の一覧と今の一覧）。roster では HUMAN が自分の terminal で `roster task allow-owners` を打つ（中でこの命令を打つ。AI の session からは roster の guard が止める）。
- 一覧を読むのは host の口の `GET /settings/allowed-owners`（一覧と、最後に変えた時刻 `updatedAt`・道 `updatedBy`。`updatedBy` は `admin-socket` か `LOCAL_ISSUES_ALLOWED_OWNERS` で、書いた人の名ではない）。
- 0.1.0 の「会社の owner の一覧」（`/settings/company-owners`）は 0.2.0 で無くなった。DB の行は消さないので、0.2.x の DB のまま 0.1.0 へ戻すと前の一覧で動く（0.3.0 の移行を当てた DB は、0.2.x にも 0.1.0 にも戻せない。下の「バージョンを上げる」）。

## 止める・起こし直す

```sh
container stop local-issues.box
container start local-issues.box
```

止める合図で、受けている要求を終えてから閉じる。

local-issues が止まっている間、roster は外へ出る命令（PR・コメント・push など）をみな止める。local-issues の不具合で落ちた時は、直しの PR も止まるので、まず前のバージョンの image で起こし直す（「バージョンを上げる」の 5）。

host を起こし直した後は、roster の `roster setup` が `local-issues.box` を起こし、`/healthz` を確かめる（repo の `.claude/roles/config.jsonc` の `infra` の `start`・`healthz`）。`roster setup` は、動いているバージョンがこの repo の最も新しい tag より古ければ、注とこのページの「バージョンを上げる」を出す。

## 確かめる

1. `container list` に `local-issues.box` が `running` で出る。
2. `curl -s http://127.0.0.1:8811/healthz` が `{"status":"ok","version":"<version>","now":"…"}` を返す（`version` が起こしたバージョン）。
3. `lsof -nP -iTCP:8811 -sTCP:LISTEN` が `127.0.0.1:8811` だけを出す（`*:` で始まる行があれば LAN に開いている）。
4. `curl -s -o /dev/null -w '%{http_code}' -H 'Host: evil.example' http://127.0.0.1:8811/healthz` が `403`。

## バージョンを上げる

1. [CHANGELOG.md](https://github.com/uraitakahito/local-issues/blob/main/CHANGELOG.md) で、API と移行の SQL が変わるかを見る（移行が足されたバージョンは、当てた後に前のバージョンへ戻せない）。

   > [!WARNING]
   > 0.3.0 は移行（`crates/server/migrations/0002_counterparts.sql`。課題に対・親・読めない印の欄を足す）を足した。起きた時に当たり、当てた DB は 0.2.1 までのバージョンでは開けない（sqlx が知らない移行を見て、起きずに落ちる）。0.2.1 から上げる前に、必ず 3 の控えを取る。戻す時は、その控えを「控えから戻す」で入れてから、前のバージョンで起こす（上げた後に書いた課題は戻らない）。

2. 新しいバージョンの image を pull し、digest を release の値と見比べる（「初めて起こす」の `container image pull` と `container image inspect` の行のバージョンを替えて打つ）。
3. 「控えを取る」をする。
4. 止めて、container を消し、新しいバージョンで起こす。volume はそのまま付くので、data は残る。

   ```sh
   container stop local-issues.box
   container rm local-issues.box
   container run -d --name local-issues.box -p 127.0.0.1:8811:8080 -v local-issues-data-v1:/data -e LOCAL_ISSUES_ALLOWED_OWNERS=example-user -m 200M --cpus 1 ghcr.io/uraitakahito/local-issues:v<新しいバージョン>
   ```

5. 「確かめる」をする。駄目なら、`container stop local-issues.box`・`container rm local-issues.box` の後、前のバージョンで `container run` を打つ（移行が足されていなければ、同じ volume で起きる。足されていたら（0.2.1 から 0.3.0 など）、3 の控えから戻す。「控えから戻す」）。
6. 古い image は `container image rm` で消す。

## 控えを取る

**バージョンを上げる前と、volume に触る前**に取る。動かしたまま取れる（`GET /api/backup`。定義の外の手の道）。

```sh
mkdir -p -m 700 ~/local-issues-backups
B=~/local-issues-backups/local-issues-$(date +%Y%m%d-%H%M).db
(umask 077 && curl -fsS -o "$B" http://127.0.0.1:8811/api/backup)
sqlite3 "$B" 'select count(*) from issues'    # 開けて、課題の数が合うか
```

- 置き場は `~/local-issues-backups/`（無ければ本人だけが入れる 700 で作る）。file は `umask 077` で、作る時から本人だけが読める 600 にする（中身は課題の題・本文・上げた印の HUMAN の言葉・出してよい owner の一覧）。
- 名に日時を入れるのは、取り直した時に前の物を上書きしないため。
- 控えは、repo・CI・共有の folder に置かない。

## 控えから戻す

volume を失った・DB が壊れた時。戻す間、課題を読み書きできない。

```sh
container stop local-issues.box
container run --rm \
  -v local-issues-data-v1:/data -v "$HOME/local-issues-backups:/in:ro" \
  public.ecr.aws/docker/library/rust:1.100.0-alpine \
  sh -c 'rm -f /data/local-issues.db-wal /data/local-issues.db-shm && cp /in/local-issues-<日時>.db /data/local-issues.db'
container start local-issues.box
```

- 動かす image は空で `cp` も無いので、file を volume に入れる時だけ、shell のある image を借りる（上は `Containerfile` の build の段と同じ物。何でもよい）。
- 入れた file の形は、server が開く時に 600 に直す。
- 起こしたら「確かめる」をし、`curl -s 'http://127.0.0.1:8811/issues?maxResults=1'` で一覧の頭を見る。
- 控えが無ければ、空の volume で起こす（ローカルの課題は戻らない。外の課題の写しは roster が読み直せる）。

## volume を消す

> [!CAUTION]
> `container volume rm local-issues-data-v1` は、**課題・結び・上げた印・外の課題の写しのすべてを消す**。外の課題の写しは roster が読み直せるが、ローカルの課題は戻らない。戻せるのは、前に取った写しからだけ。
