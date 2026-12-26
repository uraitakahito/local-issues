//! 手の道（Smithy の定義の外）: `GET /api/backup`（artifact-shelf の server の crates/server/src/hand.rs と同じ作り）。
//!
//! 動かしたまま、DB の揃った控えを 1 つの SQLite の file で返す
//! （`(umask 077 && curl -fsS -o ~/local-issues-backups/local-issues-<日時>.db http://127.0.0.1:8811/api/backup)`。
//! 置き場と mode は docs の run.md の「控えを取る」）。誤りは、生成した層と同じ restJson1 の形（`Unavailable`・`InternalError`）。
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio_util::io::ReaderStream;

use crate::db::{BackupError, Db};
use crate::errors::Failure;

/// 控えの道。
pub fn routes(db: Arc<Db>) -> Router {
    Router::new()
        .route("/api/backup", get(backup))
        .with_state(db)
}

/// 控えを作って開いた file を送る（作り方は [`Db::backup`]）。守りの層の時間切れは送り始めるまで（控えを作る間）を数えるので、
/// 作るのに 5 秒を過ぎれば 503 になる（一時の file は残らない）。送る間は数えないので、大きな DB でも切らない。
async fn backup(State(db): State<Arc<Db>>) -> Response {
    match db.backup().await {
        Ok(file) => (
            [
                (header::CONTENT_TYPE, "application/vnd.sqlite3"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"local-issues.db\"",
                ),
            ],
            Body::from_stream(ReaderStream::new(file)),
        )
            .into_response(),
        Err(BackupError::Db(e)) => Failure::db("backup", e).reply(),
        Err(BackupError::Io(e)) => Failure::internal("backup", &e).reply(),
    }
}
