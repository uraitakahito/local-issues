//! 問い合わせの記録に、外へ出す字と課題の中身が残らない（記録は method と path だけ）。
//! 記録の受け手は process に 1 つなので（ほかの試験と並べると、記録の出し先の覚えがずれる）、この試験だけの binary にする。
// 試験の道具は、一時の folder を作る・消すのに同期の std::fs を使う（clippy.toml の断りを外す）。
#![allow(clippy::disallowed_methods)]

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use local_issues::app;
use local_issues::db::Db;
use serde_json::json;
use tower::ServiceExt;

/// 記録を貯める所。
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("鍵").extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_do_not_keep_texts() {
    let sink = Sink::default();
    let writer = sink.clone();
    tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .init();

    let dir = std::env::temp_dir().join(format!("local-issues-logs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時の folder");
    let router = app(Arc::new(
        Db::open(&dir.join("local-issues.db"))
            .await
            .expect("DB を開く"),
    ));
    let secret = "作り物の秘密の字-7f3a";
    for (uri, body) in [
        (
            "/issues",
            json!({ "title": secret, "body": secret, "actor": "example-actor" }),
        ),
        (
            "/check-outbound",
            json!({ "text": format!("x {secret} y"), "gist": true }),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("要求"),
            )
            .await
            .expect("答える");
        assert!(response.status() == StatusCode::OK || response.status() == StatusCode::CREATED);
    }
    let _ = std::fs::remove_dir_all(&dir);
    let log = String::from_utf8(sink.0.lock().expect("鍵").clone()).expect("字");
    assert!(log.contains("/check-outbound"), "記録が在る: {log}");
    assert!(!log.contains("7f3a"), "{log}");
}
