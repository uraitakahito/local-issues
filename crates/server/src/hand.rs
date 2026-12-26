//! 手の道（Smithy の定義の外）: `GET /api/backup`（artifact-shelf の server の crates/server/src/hand.rs と同じ作り）。
//!
//! 動かしたまま、DB の揃った控えを 1 つの SQLite の file で返す
//! （`(umask 077 && curl -fsS -o ~/local-issues-backups/local-issues-<日時>.db http://127.0.0.1:8811/api/backup)`。
//! 置き場と mode は docs の run.md の「控えを取る」）。誤りは、生成した層と同じ restJson1 の形（`Unavailable`・`InternalError`）。
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio_util::io::ReaderStream;

use crate::db::{BackupError, Db};
use crate::errors::{Failure, reply};
use crate::guard::Head;

/// 控えの道。
pub fn routes(db: Arc<Db>) -> Router {
    Router::new()
        .route("/api/backup", get(backup))
        .with_state(db)
}

/// 答えの header。
const HEADERS: [(header::HeaderName, &str); 2] = [
    (header::CONTENT_TYPE, "application/vnd.sqlite3"),
    (
        header::CONTENT_DISPOSITION,
        "attachment; filename=\"local-issues.db\"",
    ),
];

/// browser の中のページからの要求か: `Origin` が付いた、か `Sec-Fetch-Site` が `none` でない値で付いた（t-w33t）。
/// browser は、ページから出した要求に `same-origin`・`same-site`・`cross-site` を付け、ページはこの header を替えられない。
/// 人が打った URL だけが `none`。`curl`・roster はどちらも付けないので、今どおり通る（`Sec-Fetch-Mode` は Node の `fetch` も
/// 付けるので見ない）。知らない値・空・いくつも並んだ時も、`none` だけでなければ断る（閉じる側に倒す）。
fn from_page(headers: &HeaderMap) -> bool {
    headers.contains_key(header::ORIGIN)
        || headers
            .get_all("sec-fetch-site")
            .iter()
            .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"none"))
}

/// 控えを作って開いた file を送る（作り方は [`Db::backup`]）。守りの層の時間切れは送り始めるまで（控えを作る間）を数えるので、
/// 作るのに 5 秒を過ぎれば 503 になる（一時の file は残らない）。送る間は数えないので、大きな DB でも切らない。
/// - GET でも DB をまるごと写す重い仕事なので、browser の中のページからの要求（[`from_page`]）は、作る前に断る（ほかの site の
///   ページや、127.0.0.1 の別の口のページに `<img src=…/api/backup>` を繰り返し読ませて、CPU と volume の書き込みを使わせない。
///   中身はそのページから読めない）。
/// - `HEAD` には、控えを作らずに header だけを返す。
async fn backup(
    State(db): State<Arc<Db>>,
    head: Option<axum::Extension<Head>>,
    headers: HeaderMap,
) -> Response {
    if from_page(&headers) {
        return reply(
            StatusCode::FORBIDDEN,
            "Forbidden",
            "browser の中のページからの控えの要求は受けない",
        );
    }
    if head.is_some() {
        return HEADERS.into_response();
    }
    match db.backup().await {
        Ok(file) => (HEADERS, Body::from_stream(ReaderStream::new(file))).into_response(),
        Err(BackupError::Db(e)) => Failure::db("backup", e).reply(),
        Err(BackupError::Io(e)) => Failure::internal("backup", &e).reply(),
    }
}
