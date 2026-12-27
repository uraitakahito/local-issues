//! 道筋と DB の試験: 一時の DB を作り、Router に直に要求を通す（four-keys の試験と同じ形）。
// 試験の道具は、一時の folder を作る・消す・file の形を見るのに同期の std::fs を使う（clippy.toml の断りを外す）。
#![allow(clippy::disallowed_methods)]

use std::future::IntoFuture;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use local_issues::admin::{admin_app, bind, send_allowed_owners};
use local_issues::db::Db;
use local_issues::outbound::seed_allowed_owners;
use local_issues::{REQUEST_TIMEOUT, app};
use serde_json::{Value, json};
use tower::ServiceExt;

/// 一時の folder。落とすと消す。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "local-issues-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("一時の folder を作る");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 一時の DB と、それを読む Router。
struct App {
    router: Router,
    admin: Router,
    _dir: TempDir,
}

impl App {
    async fn new() -> App {
        let dir = TempDir::new();
        let db = Db::open(&dir.0.join("local-issues.db"))
            .await
            .expect("DB を開く");
        App::with(Arc::new(db), dir)
    }

    fn with(db: Arc<Db>, dir: TempDir) -> App {
        App {
            router: app(db.clone()),
            admin: admin_app(db, REQUEST_TIMEOUT),
            _dir: dir,
        }
    }

    /// container の中の口へ一覧を送る（socket を通さず Router を直に呼ぶ。socket は別の試験）。
    async fn admin_put(&self, body: Value) -> (StatusCode, Option<String>, Value) {
        let request = Request::builder()
            .method(Method::PUT)
            .uri("/settings/allowed-owners")
            .body(Body::from(body.to_string()))
            .expect("要求を作る");
        let response = self.admin.clone().oneshot(request).await.expect("答える");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("本文")
            .to_bytes();
        (
            status,
            None,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn send(
        &self,
        method: Method,
        uri: &str,
        host: Option<&str>,
        origin: Option<&str>,
        body: Body,
    ) -> (StatusCode, Option<String>, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(host) = host {
            request = request.header("host", host);
        }
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).expect("要求を作る"))
            .await
            .expect("答える");
        let status = response.status();
        let kind = response
            .headers()
            .get("x-amzn-errortype")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("本文を読む")
            .to_bytes();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("本文が JSON")
        };
        (status, kind, value)
    }

    /// 手元の Host で JSON の本文を送る。
    async fn call(
        &self,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Option<String>, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:8811");
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let body = match body {
            Some(v) => Body::from(v.to_string()),
            None => Body::empty(),
        };
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).expect("要求を作る"))
            .await
            .expect("答える");
        let status = response.status();
        let kind = response
            .headers()
            .get("x-amzn-errortype")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("本文を読む")
            .to_bytes();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("本文が JSON")
        };
        (status, kind, value)
    }

    /// 課題を足し、番号を返す。
    async fn create(&self, title: &str) -> String {
        let (status, _, body) = self
            .call(
                Method::POST,
                "/issues",
                Some(json!({ "title": title, "actor": "example-actor" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["issue"]["key"].as_str().expect("番号").to_owned()
    }

    /// 課題を足す（入力を名指す）。足した課題を返す。
    async fn create_with(&self, input: Value) -> Value {
        let (status, _, body) = self.call(Method::POST, "/issues", Some(input)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["issue"].clone()
    }

    /// 課題 1 つを読む。
    async fn issue(&self, key: &str) -> Value {
        let (status, _, body) = self
            .call(Method::GET, &format!("/issues/{key}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["issue"].clone()
    }

    /// 課題を変える（`PATCH`）。
    async fn patch(&self, key: &str, input: Value) -> (StatusCode, Option<String>, Value) {
        self.call(Method::PATCH, &format!("/issues/{key}"), Some(input))
            .await
    }

    /// 変えるのを 400 `ValidationException` で断られるのを見て、訳を返す。
    async fn patch_refused(&self, key: &str, input: Value) -> String {
        let (status, kind, body) = self.patch(key, input.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}: {body}");
        assert_eq!(kind.as_deref(), Some("ValidationException"), "{input}");
        body["message"].as_str().expect("訳").to_owned()
    }

    /// 対の読み直しを送る（`PUT /counterparts`）。
    async fn sync(&self, input: Value) -> (StatusCode, Option<String>, Value) {
        self.call(Method::PUT, "/counterparts", Some(input)).await
    }

    /// 一覧の番号。
    async fn list_keys(&self, query: &str) -> Vec<String> {
        let (status, _, body) = self
            .call(Method::GET, &format!("/issues?{query}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        body["issues"]
            .as_array()
            .expect("一覧")
            .iter()
            .map(|i| i["key"].as_str().expect("番号").to_owned())
            .collect()
    }

    /// 外へ出す字の当ての、当たった物。
    async fn outbound_matches(&self, text: &str) -> Value {
        let (status, _, body) = self
            .call(
                Method::POST,
                "/check-outbound",
                Some(json!({ "text": text, "repo": "example-org/repo" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["checked"], true);
        body["matches"].clone()
    }
}

/// 読み直しの本文（作り物の URL・状態）。
fn sync_input(counterpart: &str, title: &str) -> Value {
    json!({
        "counterpart": counterpart,
        "url": "https://example.com/1",
        "title": title,
        "state": "open",
        "actor": "example-tpm"
    })
}

#[tokio::test]
async fn healthz_answers_with_version() {
    let app = App::new().await;
    let (status, _, body) = app
        .send(
            Method::GET,
            "/healthz",
            Some("127.0.0.1:8811"),
            None,
            Body::empty(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["now"].as_str().is_some_and(|s| s.ends_with('Z')));
}

#[tokio::test]
async fn other_hosts_are_forbidden() {
    let app = App::new().await;
    for host in [
        Some("local-issues.box:8080"),
        Some("example.com"),
        Some("127.0.0.1.example.com"),
        None,
    ] {
        let (status, kind, _) = app
            .send(Method::GET, "/healthz", host, None, Body::empty())
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{host:?}");
        assert_eq!(kind.as_deref(), Some("Forbidden"));
    }
    let (status, _, _) = app
        .send(
            Method::GET,
            "/healthz",
            Some("localhost:8811"),
            None,
            Body::empty(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn writes_from_pages_are_forbidden() {
    let app = App::new().await;
    let (status, kind, _) = app
        .send(
            Method::POST,
            "/healthz",
            Some("127.0.0.1"),
            Some("http://example.com"),
            Body::empty(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(kind.as_deref(), Some("Forbidden"));
}

#[tokio::test]
async fn large_bodies_are_refused() {
    let app = App::new().await;
    let body = Body::from(vec![b' '; local_issues::BODY_LIMIT + 1]);
    let (status, kind, _) = app
        .send(Method::POST, "/healthz", Some("127.0.0.1"), None, body)
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(kind.as_deref(), Some("PayloadTooLarge"));
}

/// DB と WAL・共有の記憶の file が、持ち主だけの形（600）で作られる。前に 644 で在った file も 600 に直す。
#[tokio::test]
async fn db_files_are_owner_only() {
    let dir = TempDir::new();
    let path = dir.0.join("local-issues.db");
    let db = Db::open(&path).await.expect("DB を開く");
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", path.display()));
        let mode = std::fs::metadata(&file)
            .expect("file が在る")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "{}", file.display());
    }
    db.close().await;

    let old = dir.0.join("old.db");
    std::fs::write(&old, b"").expect("空の file を置く");
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).expect("644 にする");
    let db = Db::open(&old).await.expect("644 の DB を開く");
    let mode = std::fs::metadata(&old)
        .expect("file が在る")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    db.close().await;
}

/// 開き直しても移行は 1 度だけ流れる（表の形は tables_refuse_broken_rows が見る）。
#[tokio::test]
async fn migrations_run_once() {
    let dir = TempDir::new();
    let path = dir.0.join("local-issues.db");
    Db::open(&path).await.expect("1 度目").close().await;
    Db::open(&path).await.expect("2 度目").close().await;
}

/// 足す・読む・変える。番号は大文字でも読み、いつも小文字で返す。
#[tokio::test]
async fn create_get_and_update() {
    let app = App::new().await;
    let (status, _, body) = app
        .call(
            Method::POST,
            "/issues",
            Some(json!({ "title": "  作り物の課題  ", "body": "本文", "expectedWait": { "kind": "build", "minutes": 15 }, "actor": "example-actor" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let issue = &body["issue"];
    assert_eq!(issue["key"], "local-1");
    assert_eq!(issue["title"], "作り物の課題");
    assert_eq!(issue["status"], "todo");
    assert_eq!(issue["createdBy"], "example-actor");
    assert_eq!(
        issue["expectedWait"],
        json!({ "kind": "build", "minutes": 15 })
    );
    assert_eq!(issue["links"], json!([]));
    assert!(issue.get("raised").is_none());

    let (status, _, body) = app.call(Method::GET, "/issues/LOCAL-1", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["issue"]["key"], "local-1");
    assert_eq!(body["issue"]["body"], "本文");

    let (status, _, body) = app
        .call(
            Method::PATCH,
            "/issues/local-1",
            Some(json!({ "status": "waiting", "expectedWait": { "kind": "deploy", "minutes": 30 }, "actor": "example-other" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["status"], "waiting");
    assert_eq!(body["issue"]["title"], "作り物の課題");
    assert_eq!(body["issue"]["updatedBy"], "example-other");
    assert_eq!(body["issue"]["expectedWait"]["kind"], "deploy");

    let (status, _, body) = app
        .call(
            Method::PATCH,
            "/issues/local-1",
            Some(json!({ "clearExpectedWait": true, "actor": "example-actor" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["issue"].get("expectedWait").is_none());

    // 断る形。
    for (uri, input) in [
        ("/issues/local-1", json!({ "actor": "example-actor" })),
        (
            "/issues/local-1",
            json!({ "clearExpectedWait": false, "actor": "example-actor" }),
        ),
        (
            "/issues/local-1",
            json!({ "clearExpectedWait": true, "expectedWait": { "kind": "build", "minutes": 1 }, "actor": "example-actor" }),
        ),
        (
            "/issues/local-1",
            json!({ "title": "   ", "actor": "example-actor" }),
        ),
        (
            "/issues/local-1",
            json!({ "status": "closed", "actor": "example-actor" }),
        ),
        (
            "/issues/local-1",
            json!({ "expectedWait": { "kind": "test", "minutes": 1 }, "actor": "example-actor" }),
        ),
        (
            "/issues/local-1",
            json!({ "expectedWait": { "kind": "build", "minutes": 1441 }, "actor": "example-actor" }),
        ),
        (
            "/issues/local-0",
            json!({ "status": "done", "actor": "example-actor" }),
        ),
    ] {
        let (status, kind, _) = app.call(Method::PATCH, uri, Some(input.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}");
        assert_eq!(kind.as_deref(), Some("ValidationException"));
    }
    let (status, kind, _) = app.call(Method::GET, "/issues/local-99", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(kind.as_deref(), Some("NotFound"));
    let (status, _, _) = app
        .call(
            Method::POST,
            "/issues",
            Some(json!({ "title": "", "actor": "example-actor" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// 同時に足しても番号が重ならない。
#[tokio::test]
async fn numbers_do_not_collide() {
    let app = Arc::new(App::new().await);
    let tasks: Vec<_> = (0..20)
        .map(|i| {
            let app = app.clone();
            tokio::spawn(async move { app.create(&format!("作り物の課題 {i}")).await })
        })
        .collect();
    let mut keys = Vec::new();
    for task in tasks {
        keys.push(task.await.expect("足す"));
    }
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 20);
}

/// 一覧の並び（上げた課題が上げた時刻の新しい順に頭、残りは作った順）・ページ・絞り。
#[tokio::test]
async fn list_orders_raised_first() {
    let app = App::new().await;
    for i in 1..=5 {
        app.create(&format!("作り物の課題 {i}")).await;
    }
    for key in ["local-2", "local-4"] {
        let (status, _, _) = app
            .call(
                Method::POST,
                &format!("/issues/{key}/raise"),
                Some(json!({ "words": "先に", "actor": "example-ceo" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let keys = |body: &Value| -> Vec<String> {
        body["issues"]
            .as_array()
            .expect("一覧")
            .iter()
            .map(|i| i["key"].as_str().expect("番号").to_owned())
            .collect()
    };
    let (status, _, body) = app.call(Method::GET, "/issues", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        keys(&body),
        ["local-4", "local-2", "local-1", "local-3", "local-5"]
    );
    assert!(body.get("nextToken").is_none());
    assert!(body["issues"][0].get("body").is_none());
    assert_eq!(body["issues"][0]["raised"]["words"], "先に");

    // 2 つずつのページでも同じ並び。
    let mut paged = Vec::new();
    let mut uri = "/issues?maxResults=2".to_owned();
    loop {
        let (status, _, body) = app.call(Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        paged.extend(keys(&body));
        match body["nextToken"].as_str() {
            Some(token) => {
                uri = format!(
                    "/issues?maxResults=2&nextToken={}",
                    token.replace(':', "%3A")
                )
            }
            None => break,
        }
    }
    assert_eq!(
        paged,
        ["local-4", "local-2", "local-1", "local-3", "local-5"]
    );

    let (status, _, _) = app
        .call(
            Method::PATCH,
            "/issues/local-3",
            Some(json!({ "status": "done", "actor": "example-actor" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, body) = app.call(Method::GET, "/issues?status=done", None).await;
    assert_eq!(keys(&body), ["local-3"]);

    let (status, kind, _) = app.call(Method::GET, "/issues?nextToken=x", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(kind.as_deref(), Some("ValidationException"));
}

/// 結ぶ・外す・写し。GitHub の Key は小文字に寄せ、同じ写しに当たる。
#[tokio::test]
async fn links_and_external_refs() {
    let app = App::new().await;
    app.create("作り物の課題 1").await;
    app.create("作り物の課題 2").await;
    let link = |target: &str, kind: &str| json!({ "target": target, "kind": kind, "actor": "example-actor" });

    let (status, _, body) = app
        .call(Method::PUT, "/external-refs", Some(json!({ "key": "Example/Repo#3", "url": "https://example.com/3", "title": "作り物の外の課題", "state": "open" })))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ref"]["key"], "example/repo#3");
    assert_eq!(body["ref"]["tool"], "github");
    let (_, _, body) = app
        .call(Method::PUT, "/external-refs", Some(json!({ "key": "EXAMPLE-1", "url": "https://example.com/1", "title": "作り物", "state": "To Do" })))
        .await;
    assert_eq!(body["ref"]["tool"], "jira");

    for (target, kind) in [
        ("EXAMPLE/REPO#3", "related"),
        ("example/repo#3", "related"),
        ("LOCAL-2", "blocked_by"),
        ("t-abcd", "part_of"),
        ("SAMPLE2-8", "related"),
    ] {
        let (status, _, body) = app
            .call(
                Method::PUT,
                "/issues/local-1/links",
                Some(link(target, kind)),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{target}: {body}");
    }
    let (_, _, body) = app.call(Method::GET, "/issues/local-1", None).await;
    let links = body["issue"]["links"].as_array().expect("結び");
    let targets: Vec<&str> = links
        .iter()
        .map(|l| l["target"].as_str().expect("相手"))
        .collect();
    assert_eq!(
        targets,
        ["SAMPLE2-8", "example/repo#3", "local-2", "t-abcd"]
    );
    assert_eq!(links[1]["ref"]["title"], "作り物の外の課題");
    assert!(links[0].get("ref").is_none());

    // 外の課題から、結んだローカルの課題を引く。
    let (_, _, body) = app
        .call(Method::GET, "/issues?linkedTo=Example%2FRepo%233", None)
        .await;
    assert_eq!(body["issues"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["issues"][0]["links"][1]["ref"]["state"], "open");

    for (target, status) in [
        ("local-1", StatusCode::BAD_REQUEST),
        ("local-99", StatusCode::NOT_FOUND),
        ("not a key", StatusCode::BAD_REQUEST),
        ("LOCAL", StatusCode::BAD_REQUEST),
    ] {
        let (got, _, _) = app
            .call(
                Method::PUT,
                "/issues/local-1/links",
                Some(link(target, "related")),
            )
            .await;
        assert_eq!(got, status, "{target}");
    }
    let (status, _, body) = app
        .call(
            Method::POST,
            "/issues/local-1/unlink",
            Some(link("t-abcd", "part_of")),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["issue"]["links"].as_array().map(Vec::len), Some(3));
    let (status, kind, _) = app
        .call(
            Method::POST,
            "/issues/local-1/unlink",
            Some(link("t-abcd", "part_of")),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(kind.as_deref(), Some("NotFound"));

    for input in [
        json!({ "key": "example/repo#3", "url": "http://example.com/3", "title": "作り物", "state": "open" }),
        json!({ "key": "LOCAL-3", "url": "https://example.com/3", "title": "作り物", "state": "open" }),
        json!({ "key": "local-3", "url": "https://example.com/3", "title": "作り物", "state": "open" }),
    ] {
        let (status, _, _) = app
            .call(Method::PUT, "/external-refs", Some(input.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}");
    }
}

/// 上げる・下げる。
#[tokio::test]
async fn raise_and_lower() {
    let app = App::new().await;
    app.create("作り物の課題").await;
    let (status, _, body) = app
        .call(Method::POST, "/issues/local-1/raise", Some(json!({ "words": "先にやって", "reason": "build の待ちに", "actor": "example-ceo" })))
        .await;
    assert_eq!(status, StatusCode::OK);
    let raised = &body["issue"]["raised"];
    assert_eq!(raised["by"], "example-ceo");
    assert_eq!(raised["words"], "先にやって");
    assert_eq!(raised["reason"], "build の待ちに");
    assert_eq!(body["issue"]["updatedBy"], "example-ceo");
    for _ in 0..2 {
        let (status, _, body) = app
            .call(
                Method::POST,
                "/issues/local-1/lower",
                Some(json!({ "actor": "example-ceo" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["issue"].get("raised").is_none());
    }
    let (status, _, _) = app
        .call(
            Method::POST,
            "/issues/local-9/raise",
            Some(json!({ "words": "先に", "actor": "example-ceo" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// 外へ出す字の当て: 出してよい owner の repo だけ当てず、ほか（一覧に無い owner・gist・的が無い・一覧が空）は当てる。
/// 番号（大文字も）と 8 字以上の題が当たる。
#[tokio::test]
async fn check_outbound_matches_numbers_and_titles() {
    let app = App::new().await;
    app.create("作り物の長い題の課題").await; // 10 字
    app.create("七字の作り物題").await; // 7 字
    let check = |text: &str, repo: Option<&str>, gist: bool| {
        let mut input = json!({ "text": text, "gist": gist });
        if let Some(repo) = repo {
            input["repo"] = json!(repo);
        }
        input
    };
    let text = "see LOCAL-12 and local-1. 作り物の長い題の課題 と 七字の作り物題";
    let matched = |allowed_set: bool| {
        json!({
            "checked": true,
            "allowedSet": allowed_set,
            "matches": [
                { "key": "local-1", "by": "number" },
                { "key": "local-1", "by": "title" },
                { "key": "local-12", "by": "number" }
            ]
        })
    };

    // 一覧が空の間は、どの的にも当てる。
    let (status, _, body) = app
        .call(
            Method::POST,
            "/check-outbound",
            Some(check(text, Some("example-user/repo"), false)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, matched(false));

    // host の口には一覧を書く操作が無い（書くのは container の中の口だけ）。
    let (status, _, _) = app
        .call(
            Method::PUT,
            "/settings/allowed-owners",
            Some(json!({ "owners": ["example-org"], "actor": "example-ceo" })),
        )
        .await;
    assert!(
        status == StatusCode::METHOD_NOT_ALLOWED || status == StatusCode::NOT_FOUND,
        "{status}"
    );
    let (status, _, body) = app
        .admin_put(json!({ "owners": ["Example-User", "example-user", "sample_owner"] }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["before"], json!([]));
    assert_eq!(body["owners"], json!(["example-user", "sample_owner"]));
    assert_eq!(body["updatedBy"], "admin-socket");
    let (_, _, body) = app
        .call(Method::GET, "/settings/allowed-owners", None)
        .await;
    assert_eq!(body["owners"], json!(["example-user", "sample_owner"]));
    assert_eq!(body["updatedBy"], "admin-socket");
    assert!(body["updatedAt"].is_string(), "{body}");
    for bad in [
        json!({ "owners": ["-bad"] }),
        json!({ "names": [] }),
        json!({ "owners": "x" }),
    ] {
        let (status, _, _) = app.admin_put(bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    // 0.1.0 の口は無い。
    let (status, _, _) = app
        .call(Method::GET, "/settings/company-owners", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 一覧に無い owner・的が無い・gist（一覧の owner でも）は当てる。
    for input in [
        check(text, Some("example-org/repo"), false),
        check(text, None, false),
        check(text, None, true),
        check(text, Some("example-user/repo"), true),
    ] {
        let (_, _, body) = app
            .call(Method::POST, "/check-outbound", Some(input.clone()))
            .await;
        assert_eq!(body, matched(true), "{input}");
    }
    // 一覧の owner（大文字でも）には当てない。
    for repo in ["example-user/repo", "EXAMPLE-USER/Repo", "sample_owner/x"] {
        let (_, _, body) = app
            .call(
                Method::POST,
                "/check-outbound",
                Some(check(text, Some(repo), false)),
            )
            .await;
        assert_eq!(
            body,
            json!({ "checked": false, "allowedSet": true, "matches": [] }),
            "{repo}"
        );
    }
    // 題の大文字・小文字を問わない。
    app.create("Example Long Title").await;
    let (_, _, body) = app
        .call(
            Method::POST,
            "/check-outbound",
            Some(check(
                "about example long title",
                Some("example-org/r"),
                false,
            )),
        )
        .await;
    assert_eq!(
        body["matches"],
        json!([{ "key": "local-3", "by": "title" }])
    );
}

/// 起こす時の初めの値: 一覧の行が無い時だけ入り、在れば（空でも）替えない。形の違う名は断る。
#[tokio::test]
async fn allowed_owners_are_seeded_once() {
    let dir = TempDir::new();
    let db = Db::open(&dir.0.join("local-issues.db"))
        .await
        .expect("DB を開く");
    assert!(seed_allowed_owners(&db, "a-b,").await.is_ok());
    let db = Arc::new(db);
    let app = App::with(db.clone(), dir);
    let (_, _, body) = app
        .call(Method::GET, "/settings/allowed-owners", None)
        .await;
    assert_eq!(body["owners"], json!(["a-b"]));
    assert_eq!(body["updatedBy"], "LOCAL_ISSUES_ALLOWED_OWNERS");
    assert_eq!(seed_allowed_owners(&db, "Other").await, Ok(None));
    let (_, _, body) = app.admin_put(json!({ "owners": [] })).await;
    assert_eq!(body["owners"], json!([]));
    assert_eq!(body["before"], json!(["a-b"]));
    assert_eq!(seed_allowed_owners(&db, "Other").await, Ok(None));
    let (_, _, body) = app
        .call(Method::GET, "/settings/allowed-owners", None)
        .await;
    assert_eq!(body["owners"], json!([]));

    let fresh = TempDir::new();
    let db = Db::open(&fresh.0.join("local-issues.db"))
        .await
        .expect("DB を開く");
    assert_eq!(
        seed_allowed_owners(&db, " Example-User , sample_owner ,, ").await,
        Ok(Some(vec![
            "example-user".to_owned(),
            "sample_owner".to_owned()
        ]))
    );
    let bad = TempDir::new();
    let db = Db::open(&bad.0.join("local-issues.db"))
        .await
        .expect("DB を開く");
    assert!(seed_allowed_owners(&db, "-bad").await.is_err());
}

/// 対は外の課題 1 つに 1 つ: 同じ Key（GitHub は大文字・小文字を問わない）で足すと 409 と在る番号。形の違う Key は 400。
#[tokio::test]
async fn counterparts_are_one_per_key() {
    let app = App::new().await;
    let issue = app
        .create_with(json!({ "title": "作り物の対の課題", "counterpart": "EXAMPLE-1", "actor": "example-tpm" }))
        .await;
    assert_eq!(issue["key"], "local-1");
    assert_eq!(issue["counterpart"], "EXAMPLE-1");
    assert!(issue.get("counterpartRef").is_none(), "{issue}");
    assert!(issue.get("counterpartLostAt").is_none());
    assert!(issue.get("parent").is_none());
    let issue = app
        .create_with(json!({ "title": "作り物の対の課題 2", "counterpart": "Example/Repo#2", "actor": "example-tpm" }))
        .await;
    assert_eq!(issue["counterpart"], "example/repo#2");
    for (counterpart, existing) in [("EXAMPLE-1", "local-1"), ("example/REPO#2", "local-2")] {
        let (status, kind, body) = app
            .call(
                Method::POST,
                "/issues",
                Some(json!({ "title": "送り直し", "counterpart": counterpart, "actor": "example-tpm" })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{counterpart}: {body}");
        assert_eq!(kind.as_deref(), Some("CounterpartExists"));
        assert_eq!(body["key"], existing);
    }
    for counterpart in ["local-3", "t-abcd", "not a key"] {
        let (status, kind, _) = app
            .call(
                Method::POST,
                "/issues",
                Some(json!({ "title": "作り物", "counterpart": counterpart, "actor": "example-tpm" })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{counterpart}");
        assert_eq!(kind.as_deref(), Some("ValidationException"));
    }
    // 断った要求は課題を作らない。
    assert_eq!(app.list_keys("").await, ["local-1", "local-2"]);
}

/// 在る課題を対にする: 題を写しの題（頭の 200 字）に替え、子はそのまま。別の対・同じ Key の別の対は 409。
#[tokio::test]
async fn pair_issue_takes_the_copy_title() {
    let app = App::new().await;
    app.create("作り物の個人の課題").await;
    app.create_with(
        json!({ "title": "作り物の子の課題", "parent": "local-1", "actor": "example-actor" }),
    )
    .await;
    app.create_with(
        json!({ "title": "作り物の対", "counterpart": "EXAMPLE-9", "actor": "example-tpm" }),
    )
    .await;
    let pair = |counterpart: &str, title: &str| json!({ "counterpart": counterpart, "title": title, "actor": "example-tpm" });
    for _ in 0..2 {
        let (status, _, body) = app
            .call(
                Method::PUT,
                "/issues/LOCAL-1/counterpart",
                Some(pair("EXAMPLE-2", "  作り物の外の課題  ")),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["issue"]["key"], "local-1");
        assert_eq!(body["issue"]["counterpart"], "EXAMPLE-2");
        assert_eq!(body["issue"]["title"], "作り物の外の課題");
        assert_eq!(body["issue"]["updatedBy"], "example-tpm");
    }
    let child = app.issue("local-2").await;
    assert_eq!(child["parent"], "local-1");
    assert_eq!(child["title"], "作り物の子の課題");
    assert!(child.get("counterpart").is_none());

    // 長い写しの題は、課題の題に頭の 200 字を入れる。
    let long = "作".repeat(250);
    let (status, _, body) = app
        .call(
            Method::PUT,
            "/issues/local-1/counterpart",
            Some(pair("EXAMPLE-2", &long)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["title"], "作".repeat(200));

    for (key, counterpart, existing) in [
        ("local-1", "EXAMPLE-3", "local-1"),
        ("local-2", "EXAMPLE-2", "local-1"),
        ("local-2", "EXAMPLE-9", "local-3"),
    ] {
        let (status, kind, body) = app
            .call(
                Method::PUT,
                &format!("/issues/{key}/counterpart"),
                Some(pair(counterpart, "作り物")),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{key} {counterpart}: {body}");
        assert_eq!(kind.as_deref(), Some("CounterpartExists"));
        assert_eq!(body["key"], existing);
    }
    let (status, _, _) = app
        .call(
            Method::PUT,
            "/issues/local-99/counterpart",
            Some(pair("EXAMPLE-4", "作り物")),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for input in [pair("local-3", "作り物"), pair("EXAMPLE-4", "   ")] {
        let (status, _, _) = app
            .call(
                Method::PUT,
                "/issues/local-2/counterpart",
                Some(input.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}");
    }
}

/// 対の読み直し: 写しと対の課題の題・状態・読めない印を書き、移った時は Key を替える。対が無ければ 404。
#[tokio::test]
async fn sync_counterpart_writes_copy_and_issue() {
    let app = App::new().await;
    app.create_with(json!({ "title": "作り物の対の課題", "counterpart": "example/repo#5", "actor": "example-tpm" }))
        .await;
    app.create_with(
        json!({ "title": "作り物の別の対", "counterpart": "EXAMPLE-8", "actor": "example-tpm" }),
    )
    .await;

    let mut input = sync_input("Example/Repo#5", "作り物の外の題");
    input["category"] = json!("in_progress");
    let (status, _, body) = app.sync(input).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let issue = &body["issue"];
    assert_eq!(issue["key"], "local-1");
    assert_eq!(issue["title"], "作り物の外の題");
    assert_eq!(issue["status"], "in_progress");
    assert_eq!(issue["updatedBy"], "example-tpm");
    assert_eq!(issue["counterpartRef"]["key"], "example/repo#5");
    assert_eq!(issue["counterpartRef"]["tool"], "github");
    assert_eq!(issue["counterpartRef"]["title"], "作り物の外の題");
    assert_eq!(issue["counterpartRef"]["state"], "open");
    let updated_at = issue["updatedAt"].clone();

    // 種類が無ければ状態は替えない。何も替わらなければ、変えた時刻も替えない（写した時刻は新しくなる）。
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let (status, _, body) = app
        .sync(sync_input("example/repo#5", "作り物の外の題"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["status"], "in_progress");
    assert_eq!(body["issue"]["updatedAt"], updated_at);
    assert_ne!(
        body["issue"]["counterpartRef"]["copiedAt"],
        issue["counterpartRef"]["copiedAt"]
    );

    // 読めない印: 付けると時刻が入り、読めない間は初めの時刻のまま。lost が無ければ外す。
    let mut lost = sync_input("example/repo#5", "作り物の外の題");
    lost["lost"] = json!(true);
    let (_, _, body) = app.sync(lost.clone()).await;
    let lost_at = body["issue"]["counterpartLostAt"].clone();
    assert!(lost_at.is_string(), "{body}");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let (_, _, body) = app.sync(lost).await;
    assert_eq!(body["issue"]["counterpartLostAt"], lost_at);
    let mut back = sync_input("example/repo#5", "作り物の外の題");
    back["lost"] = json!(false);
    back["category"] = json!("done");
    let (_, _, body) = app.sync(back).await;
    assert!(body["issue"].get("counterpartLostAt").is_none(), "{body}");
    assert_eq!(body["issue"]["status"], "done");
    let mut todo = sync_input("example/repo#5", "作り物の外の題");
    todo["category"] = json!("todo");
    let (_, _, body) = app.sync(todo).await;
    assert_eq!(body["issue"]["status"], "todo");

    // 移った: 対の Key と写しの Key を今の Key に替え、前の Key の写しは消す。
    let mut moved = sync_input("example/repo#5", "作り物の移った題");
    moved["movedTo"] = json!("EXAMPLE-7");
    let (status, _, body) = app.sync(moved).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["key"], "local-1");
    assert_eq!(body["issue"]["counterpart"], "EXAMPLE-7");
    assert_eq!(body["issue"]["counterpartRef"]["key"], "EXAMPLE-7");
    assert_eq!(body["issue"]["counterpartRef"]["tool"], "jira");
    assert_eq!(body["issue"]["title"], "作り物の移った題");
    assert!(
        app.list_keys("counterpart=example%2Frepo%235")
            .await
            .is_empty()
    );
    assert_eq!(app.list_keys("counterpart=EXAMPLE-7").await, ["local-1"]);
    // 前の Key の写しが消えたので、前の Key に結ぶと写しは無い。
    let (status, _, body) = app
        .call(
            Method::PUT,
            "/issues/local-2/links",
            Some(
                json!({ "target": "example/repo#5", "kind": "related", "actor": "example-actor" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["issue"]["links"][0].get("ref").is_none(), "{body}");

    // 前の Key・対の無い Key は 404。移った先の対が別に在れば 409。形の違う物は 400。
    for counterpart in ["example/repo#5", "EXAMPLE-99"] {
        let (status, kind, _) = app.sync(sync_input(counterpart, "作り物")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{counterpart}");
        assert_eq!(kind.as_deref(), Some("NotFound"));
    }
    let mut taken = sync_input("EXAMPLE-7", "作り物");
    taken["movedTo"] = json!("EXAMPLE-8");
    let (status, kind, body) = app.sync(taken).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(kind.as_deref(), Some("CounterpartExists"));
    assert_eq!(body["key"], "local-2");
    assert_eq!(app.issue("local-1").await["counterpart"], "EXAMPLE-7");
    let mut http = sync_input("EXAMPLE-7", "作り物");
    http["url"] = json!("http://example.com/1");
    let mut category = sync_input("EXAMPLE-7", "作り物");
    category["category"] = json!("waiting");
    let mut moved_bad = sync_input("EXAMPLE-7", "作り物");
    moved_bad["movedTo"] = json!("local-1");
    for input in [http, category, moved_bad, sync_input("local-1", "作り物")] {
        let (status, _, _) = app.sync(input.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}");
    }
}

/// 対の課題の題と状態は手で替えない（400）。読めない印の付いた対だけ、訳（note）を添えて done にでき、訳は本文の終わりに足す。
#[tokio::test]
async fn counterpart_title_and_status_are_not_hand_edited() {
    let app = App::new().await;
    app.create_with(json!({ "title": "作り物の対の課題", "body": "本文", "counterpart": "EXAMPLE-1", "actor": "example-tpm" }))
        .await;
    app.create("作り物の個人の課題").await;
    for input in [
        json!({ "title": "替えた題", "actor": "example-actor" }),
        json!({ "status": "done", "actor": "example-actor" }),
        json!({ "status": "in_progress", "body": "替えた本文", "actor": "example-actor" }),
    ] {
        assert!(
            app.patch_refused("local-1", input)
                .await
                .contains("正本は Jira・GitHub")
        );
    }
    // 読めない印の無い対・個人の課題に note は送れない。
    app.patch_refused(
        "local-1",
        json!({ "status": "done", "note": "訳", "actor": "example-actor" }),
    )
    .await;
    let (status, _, _) = app
        .patch(
            "local-2",
            json!({ "status": "done", "note": "訳", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // 本文・待ち・親は替えられる。
    let (status, _, body) = app
        .patch(
            "local-1",
            json!({ "body": "替えた本文", "parent": "local-2", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["body"], "替えた本文");
    assert_eq!(body["issue"]["title"], "作り物の対の課題");

    let mut lost = sync_input("EXAMPLE-1", "作り物の対の課題");
    lost["lost"] = json!(true);
    let (status, _, _) = app.sync(lost).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        app.patch_refused(
            "local-1",
            json!({ "status": "done", "actor": "example-actor" })
        )
        .await
        .contains("note")
    );
    app.patch_refused(
        "local-1",
        json!({ "status": "in_progress", "note": "訳", "actor": "example-actor" }),
    )
    .await;
    app.patch_refused(
        "local-1",
        json!({ "title": "替えた題", "status": "done", "note": "訳", "actor": "example-actor" }),
    )
    .await;
    app.patch_refused("local-1", json!({ "note": "訳", "actor": "example-actor" }))
        .await;
    app.patch_refused(
        "local-1",
        json!({ "status": "done", "note": "訳".repeat(501), "actor": "example-actor" }),
    )
    .await;
    let (status, _, body) = app
        .patch(
            "local-1",
            json!({ "status": "done", "note": "作り物の外の課題が消えた", "actor": "example-ceo" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["status"], "done");
    let text = body["issue"]["body"].as_str().expect("本文");
    assert!(
        text.starts_with("替えた本文\n\n済みにした訳（example-ceo・"),
        "{text}"
    );
    assert!(text.ends_with("）: 作り物の外の課題が消えた"), "{text}");
    assert_eq!(body["issue"]["title"], "作り物の対の課題");
    assert!(body["issue"]["counterpartLostAt"].is_string());

    // 読めないままの読み直しが前の写しの種類（category）を送っても、訳を添えて閉じた状態のまま。
    let mut again = sync_input("EXAMPLE-1", "作り物の対の課題");
    again["lost"] = json!(true);
    again["category"] = json!("in_progress");
    let (status, _, body) = app.sync(again).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["status"], "done");
}

/// 親: 在るローカルの課題 1 つ。自分・子孫（輪）・無い課題は 400。外せる。親が済んでも子は閉じない。
/// ローカルの課題どうしの part_of は 400（親を使う）。
#[tokio::test]
async fn parents_refuse_loops() {
    let app = App::new().await;
    app.create("作り物の親").await;
    let child = app
        .create_with(
            json!({ "title": "作り物の子", "parent": "LOCAL-1", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(child["parent"], "local-1");
    app.create("作り物の孫").await;
    let (status, _, body) = app
        .patch(
            "local-3",
            json!({ "parent": "local-2", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["issue"]["parent"], "local-2");

    for (key, input) in [
        (
            "local-1",
            json!({ "parent": "local-3", "actor": "example-actor" }),
        ),
        (
            "local-1",
            json!({ "parent": "local-2", "actor": "example-actor" }),
        ),
        (
            "local-1",
            json!({ "parent": "local-1", "actor": "example-actor" }),
        ),
        (
            "local-1",
            json!({ "parent": "local-99", "actor": "example-actor" }),
        ),
        (
            "local-3",
            json!({ "parent": "local-1", "clearParent": true, "actor": "example-actor" }),
        ),
        (
            "local-3",
            json!({ "parent": "t-abcd", "actor": "example-actor" }),
        ),
    ] {
        let (status, kind, _) = app.patch(key, input.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{key} {input}");
        assert_eq!(kind.as_deref(), Some("ValidationException"));
    }
    let (status, _, _) = app
        .call(
            Method::POST,
            "/issues",
            Some(json!({ "title": "作り物", "parent": "local-99", "actor": "example-actor" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 親が済んでも子は閉じない。
    let (status, _, _) = app
        .patch(
            "local-1",
            json!({ "status": "done", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(app.issue("local-2").await["status"], "todo");

    let (status, _, body) = app
        .patch(
            "local-3",
            json!({ "clearParent": true, "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["issue"].get("parent").is_none());
    // 外した後は、前の子孫も親にできる。
    let (status, _, _) = app
        .patch(
            "local-1",
            json!({ "parent": "local-3", "actor": "example-actor" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let link = |target: &str, kind: &str| json!({ "target": target, "kind": kind, "actor": "example-actor" });
    let (status, kind, body) = app
        .call(
            Method::PUT,
            "/issues/local-2/links",
            Some(link("local-3", "part_of")),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(kind.as_deref(), Some("ValidationException"));
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|m| m.contains("parent")),
        "{body}"
    );
    for (target, kind) in [
        ("local-3", "related"),
        ("t-abcd", "part_of"),
        ("EXAMPLE-1", "part_of"),
    ] {
        let (status, _, body) = app
            .call(
                Method::PUT,
                "/issues/local-2/links",
                Some(link(target, kind)),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{target} {kind}: {body}");
    }
}

/// 一覧の絞り: parent（その子）・counterpart（その Key の対）・hasCounterpart（対か）。ほかの絞りと重ねられる。
#[tokio::test]
async fn list_filters_parent_and_counterpart() {
    let app = App::new().await;
    app.create_with(
        json!({ "title": "作り物の対", "counterpart": "EXAMPLE-1", "actor": "example-tpm" }),
    )
    .await;
    app.create_with(
        json!({ "title": "作り物の子", "parent": "local-1", "actor": "example-actor" }),
    )
    .await;
    app.create_with(json!({ "title": "作り物の済んだ子", "parent": "local-1", "status": "done", "actor": "example-actor" }))
        .await;
    app.create_with(json!({ "title": "作り物の GitHub の対", "counterpart": "example/repo#4", "actor": "example-tpm" }))
        .await;
    app.create("作り物の個人の課題").await;

    for (query, want) in [
        ("parent=local-1", &["local-2", "local-3"][..]),
        ("parent=LOCAL-1&status=done", &["local-3"][..]),
        ("parent=local-2", &[][..]),
        ("counterpart=EXAMPLE-1", &["local-1"][..]),
        ("counterpart=Example%2FRepo%234", &["local-4"][..]),
        ("counterpart=EXAMPLE-2", &[][..]),
        ("hasCounterpart=true", &["local-1", "local-4"][..]),
        (
            "hasCounterpart=false",
            &["local-2", "local-3", "local-5"][..],
        ),
        (
            "hasCounterpart=false&parent=local-1",
            &["local-2", "local-3"][..],
        ),
    ] {
        assert_eq!(app.list_keys(query).await, want, "{query}");
    }
    let (_, _, body) = app
        .call(Method::GET, "/issues?hasCounterpart=true", None)
        .await;
    assert_eq!(body["issues"][0]["counterpart"], "EXAMPLE-1");
    assert_eq!(body["issues"][1]["counterpart"], "example/repo#4");
    for query in ["parent=t-abcd", "counterpart=local-1", "hasCounterpart=x"] {
        let (status, _, _) = app
            .call(Method::GET, &format!("/issues?{query}"), None)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
    }
}

/// 外へ出す字の当て: 対の題は写しの題と同じ時（長い題は頭の 200 字）だけ当てない。写しの無い対・写しと題の違う対・子の題と、
/// 対の番号は当てる。
#[tokio::test]
async fn check_outbound_skips_counterpart_titles_matching_the_copy() {
    let app = App::new().await;
    app.create_with(json!({ "title": "作り物の対の課題の題", "counterpart": "EXAMPLE-1", "actor": "example-tpm" }))
        .await;
    app.create_with(
        json!({ "title": "作り物の子の課題の題", "parent": "local-1", "actor": "example-actor" }),
    )
    .await;
    let long = format!("作り物の長い題{}", "の".repeat(240));
    app.create_with(json!({ "title": "作り物の長い対の課題", "counterpart": "example/repo#3", "actor": "example-tpm" }))
        .await;
    let text = format!("作り物の対の課題の題・作り物の子の課題の題・{long}");

    // 写しがまだ無い対は当たる。
    assert_eq!(
        app.outbound_matches(&text).await,
        json!([{ "key": "local-1", "by": "title" }, { "key": "local-2", "by": "title" }])
    );
    let (status, _, _) = app
        .sync(sync_input("EXAMPLE-1", "作り物の対の課題の題"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, body) = app.sync(sync_input("example/repo#3", &long)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["issue"]["title"].as_str().map(|t| t.chars().count()),
        Some(200)
    );
    // 写しと同じ題の対（長い題も）は当たらず、子の題は当たる。
    assert_eq!(
        app.outbound_matches(&text).await,
        json!([{ "key": "local-2", "by": "title" }])
    );
    // 対の番号は今どおり当たる。
    assert_eq!(
        app.outbound_matches("see local-1").await,
        json!([{ "key": "local-1", "by": "number" }])
    );
    // 写しの題が対の題と違えば（写しだけを書き替えた）、対の題も当たる。
    let (status, _, _) = app
        .call(
            Method::PUT,
            "/external-refs",
            Some(json!({ "key": "EXAMPLE-1", "url": "https://example.com/1", "title": "作り物の別の題", "state": "open" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        app.outbound_matches(&text).await,
        json!([{ "key": "local-1", "by": "title" }, { "key": "local-2", "by": "title" }])
    );
}

/// 表の決まり（上げた印のそろい・状態の値・待ちのそろい・GitHub の Key の小文字・対と親）を、DB が自分で断る。
#[tokio::test]
async fn tables_refuse_broken_rows() {
    let dir = TempDir::new();
    let path = dir.0.join("local-issues.db");
    Db::open(&path).await.expect("DB を開く").close().await;
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .expect("つなぐ");
    let tables: Vec<String> =
        sqlx::query_scalar("select name from sqlite_master where type = 'table' and name not like '\\_%' escape '\\' and name <> 'sqlite_sequence' order by name")
            .fetch_all(&pool)
            .await
            .expect("表の名");
    assert_eq!(tables, ["external_refs", "issues", "links", "settings"]);
    let base = "insert into issues (title, status, created_at, created_by, updated_at, updated_by";
    // 対の重なりを見るための、そろった対（local-1）。
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{base}, counterpart, counterpart_lost_at) values ('t', 'todo', 'a', 'b', 'a', 'b', 'EXAMPLE-1', 'x')"
    )))
    .execute(&pool)
    .await
    .expect("そろった対は入る");
    for sql in [
        format!("{base}, raised_at) values ('t', 'todo', 'a', 'b', 'a', 'b', 'x')"),
        format!("{base}, raised_at, raised_by) values ('t', 'todo', 'a', 'b', 'a', 'b', 'x', 'y')"),
        format!("{base}, raised_reason) values ('t', 'todo', 'a', 'b', 'a', 'b', 'x')"),
        format!("{base}) values ('t', 'closed', 'a', 'b', 'a', 'b')"),
        format!("{base}) values ('', 'todo', 'a', 'b', 'a', 'b')"),
        format!("{base}, wait_kind) values ('t', 'todo', 'a', 'b', 'a', 'b', 'build')"),
        format!("{base}, wait_kind, wait_minutes) values ('t', 'todo', 'a', 'b', 'a', 'b', 'test', 5)"),
        "insert into external_refs (key, tool, url, title, state, copied_at) values ('Example/Repo#1', 'github', 'u', 't', 's', 'c')".to_owned(),
        // 0002: GitHub の対の Key は小文字・読めない印は対だけ・在る課題だけが親・自分は親にできない・対は Key 1 つに 1 つ。
        format!("{base}, counterpart) values ('t', 'todo', 'a', 'b', 'a', 'b', 'Example/Repo#1')"),
        format!("{base}, counterpart_lost_at) values ('t', 'todo', 'a', 'b', 'a', 'b', 'x')"),
        format!("{base}, parent) values ('t', 'todo', 'a', 'b', 'a', 'b', 999)"),
        "insert into issues (number, title, status, created_at, created_by, updated_at, updated_by, parent) values (50, 't', 'todo', 'a', 'b', 'a', 'b', 50)".to_owned(),
        format!("{base}, counterpart) values ('t', 'todo', 'a', 'b', 'a', 'b', 'EXAMPLE-1')"),
    ] {
        assert!(sqlx::query(sqlx::AssertSqlSafe(sql.clone())).execute(&pool).await.is_err(), "{sql}");
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("{base}, raised_at, raised_by, raised_words) values ('t', 'todo', 'a', 'b', 'a', 'b', 'x', 'y', 'z')")))
        .execute(&pool)
        .await
        .expect("そろった印は入る");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{base}, counterpart, parent) values ('t', 'todo', 'a', 'b', 'a', 'b', 'example/repo#1', 1)"
    )))
    .execute(&pool)
    .await
    .expect("小文字の GitHub の対と、在る親は入る");
    pool.close().await;
}

/// 控え: 動かしたまま揃った SQLite の file を返し、一時の file を残さない。
#[tokio::test]
async fn backup_returns_a_database() {
    let dir = TempDir::new();
    let db = Db::open(&dir.0.join("local-issues.db"))
        .await
        .expect("DB を開く");
    let router = app(Arc::new(db));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/issues")
                .method(Method::POST)
                .header("host", "127.0.0.1")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "title": "作り物の課題", "actor": "example-actor" }).to_string(),
                ))
                .expect("要求"),
        )
        .await
        .expect("答える");
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/backup")
                .header("host", "127.0.0.1")
                .body(Body::empty())
                .expect("要求"),
        )
        .await
        .expect("答える");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        "application/vnd.sqlite3"
    );
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("本文")
        .to_bytes();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let names: Vec<String> = std::fs::read_dir(&dir.0)
        .expect("folder")
        .map(|e| e.expect("名").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.contains(".backup-")), "{names:?}");
}

/// 控えの道は、browser の中のページからの要求（`Origin` か、`none` でない `Sec-Fetch-Site`）を控えを作る前に断り、
/// HEAD では控えを作らない（t-w33t で、同じ site・同じ口のページと、知らない値・`none` と並んだ値も断るようにした）。
/// 読む接続をみな握っておき（作ろうとする要求は待って 503 になる。対照）、断る答えと HEAD がそれでも 403・200 で返ることで、
/// 作ろうとしていないことを見る。
#[tokio::test]
async fn backup_refuses_pages_and_head() {
    let dir = TempDir::new();
    let db = Arc::new(
        Db::open(&dir.0.join("local-issues.db"))
            .await
            .expect("DB を開く"),
    );
    let router = local_issues::app_with(db.clone(), std::time::Duration::from_millis(500));
    let mut held = Vec::new();
    for _ in 0..local_issues::db::READS {
        held.push(db.read().acquire().await.expect("読む接続"));
    }
    let send = |method: Method, headers: &[(&str, &str)]| {
        let mut request = Request::builder()
            .method(method)
            .uri("/api/backup")
            .header("host", "127.0.0.1");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let router = router.clone();
        let request = request.body(Body::empty()).expect("要求");
        async move {
            let response = router.oneshot(request).await.expect("答える");
            let status = response.status();
            let content_type = response.headers().get("content-type").cloned();
            let bytes = response
                .into_body()
                .collect()
                .await
                .expect("本文")
                .to_bytes();
            (status, content_type, bytes)
        }
    };
    let refused: &[&[(&str, &str)]] = &[
        &[("origin", "http://example.com")],
        &[("origin", "null")],
        &[("sec-fetch-site", "cross-site")],
        &[("sec-fetch-site", "Cross-Site")],
        &[("sec-fetch-site", "same-site")],
        &[("sec-fetch-site", "same-origin")],
        &[("sec-fetch-site", "something-new")],
        &[("sec-fetch-site", "")],
        &[("sec-fetch-site", "none, same-site")],
        &[("sec-fetch-site", "none"), ("sec-fetch-site", "same-site")],
    ];
    for headers in refused {
        for method in [Method::GET, Method::HEAD] {
            let (status, _, bytes) = send(method.clone(), headers).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {headers:?}");
            if method == Method::HEAD {
                assert!(bytes.is_empty(), "{headers:?}");
            }
        }
    }
    // HEAD（`none` も）は、握ったままでも作らずに header だけを返す。
    for headers in [&[][..], &[("sec-fetch-site", "none")][..]] {
        let (status, content_type, bytes) = send(Method::HEAD, headers).await;
        assert_eq!(status, StatusCode::OK, "{headers:?}");
        assert_eq!(
            content_type.expect("content-type"),
            "application/vnd.sqlite3"
        );
        assert!(bytes.is_empty());
    }
    let names: Vec<String> = std::fs::read_dir(&dir.0)
        .expect("folder")
        .map(|e| e.expect("名").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.contains(".backup-")), "{names:?}");
    // 対照: 同じ握り方で、作ろうとする要求は待って 503 になる。
    let (status, _, _) = send(Method::GET, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    drop(held);
    // 人が打った URL（`none`。大文字も）は、今どおり控えを返す。
    for value in ["none", "None"] {
        let (status, _, bytes) = send(Method::GET, &[("sec-fetch-site", value)]).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert!(bytes.starts_with(b"SQLite format 3\0"), "{value}");
    }
}

/// container の中の口: socket は 600 で作られ、CLI の道（send_allowed_owners）で書け、断られた時は誤りになる。
#[tokio::test]
async fn admin_socket_writes_allowed_owners() {
    let dir = TempDir::new();
    let db = Arc::new(
        Db::open(&dir.0.join("local-issues.db"))
            .await
            .expect("DB を開く"),
    );
    let path = dir.0.join("run").join("admin.sock");
    std::fs::create_dir_all(dir.0.join("run")).expect("folder");
    std::fs::write(&path, b"stale").expect("残った file");
    let listener = bind(&path).await.expect("socket を作る");
    let mode = std::fs::metadata(&path)
        .expect("socket")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let server =
        tokio::spawn(axum::serve(listener, admin_app(db.clone(), REQUEST_TIMEOUT)).into_future());
    let answer = send_allowed_owners(&path, &["Example-User".to_owned()])
        .await
        .expect("書ける");
    let answer: Value = serde_json::from_str(&answer).expect("JSON");
    assert_eq!(answer["owners"], json!(["example-user"]));
    assert_eq!(answer["before"], json!([]));
    let refused = send_allowed_owners(&path, &["-bad".to_owned()]).await;
    assert!(refused.is_err_and(|e| e.contains("GitHub の owner")));
    server.abort();
    assert!(
        send_allowed_owners(&dir.0.join("none.sock"), &[])
            .await
            .is_err_and(|e| e.contains("につなげない"))
    );
}
