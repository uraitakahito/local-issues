//! local-issues の server。
//!
//! 定義（model/）から作った骨（crates/local-issues-sdk/）に処理（handler）を入れ、守りの層（[`guard`]）を前に掛ける。
//! 画面は持たない（local-issues-view が API を読んで描く）。外（Jira・GitHub）へはつながらない。
//! 操作: 課題（対にするのも。[`issues`]）・外の課題の写しと対の読み直し（[`refs`]）・外へ出す字の当てと出してよい owner（[`outbound`]）。
//! 出してよい owner の一覧を書く道は、container の中だけの口（[`admin`]）に置く。
//! 手の道（定義の外）の控え（[`hand`]）は、同じ Router に並べる。
pub mod admin;
pub mod db;
mod errors;
mod generated;
mod guard;
mod hand;
mod issues;
pub mod outbound;
mod refs;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::middleware;
use local_issues_sdk::error::GetHealthError;
use local_issues_sdk::output::GetHealthOutput;
use local_issues_sdk::{LocalIssues, LocalIssuesConfig};
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::db::Db;
use crate::generated::Generated;

/// 1 つの問い合わせにかけてよい長さ。過ぎれば 503 `Unavailable` で返す。
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// 本文の上限（4 MiB）。超えれば 413 `PayloadTooLarge` で返す。
pub const BODY_LIMIT: usize = 4 * 1024 * 1024;

/// 動かす Router（時間切れは既定）。
pub fn app(db: Arc<Db>) -> Router {
    app_with(db, REQUEST_TIMEOUT)
}

/// 動かす Router。DB は、どの handler も同じ物を使う。
pub fn app_with(db: Arc<Db>, timeout: Duration) -> Router {
    // handler に DB を渡す（どの操作も同じ形: 入力だけを受け、DB は閉じ込めた写しを使う）。
    macro_rules! with_db {
        ($handler:path) => {{
            let db = db.clone();
            move |input| $handler(db.clone(), input)
        }};
    }
    // 書く操作は別の task で commit まで走らせる（[`detached`]）。
    macro_rules! with_db_write {
        ($handler:path) => {{
            let db = db.clone();
            move |input| detached($handler(db.clone(), input))
        }};
    }
    let generated = LocalIssues::builder(LocalIssuesConfig::builder().build())
        .get_health(get_health)
        .create_issue(with_db_write!(issues::create_issue))
        .get_issue(with_db!(issues::get_issue))
        .list_issues(with_db!(issues::list_issues))
        .update_issue(with_db_write!(issues::update_issue))
        .link_issue(with_db_write!(issues::link_issue))
        .unlink_issue(with_db_write!(issues::unlink_issue))
        .raise_issue(with_db_write!(issues::raise_issue))
        .lower_issue(with_db_write!(issues::lower_issue))
        .pair_issue(with_db_write!(issues::pair_issue))
        .put_external_ref(with_db_write!(refs::put_external_ref))
        .sync_counterpart(with_db_write!(refs::sync_counterpart))
        .check_outbound(with_db!(outbound::check_outbound))
        .get_allowed_owners(with_db!(outbound::get_allowed_owners))
        .build()
        .expect("どの操作にも handler がある");
    hand::routes(db.clone())
        .fallback_service(Generated::new(generated))
        .layer(middleware::from_fn(guard::limit))
        .layer(middleware::from_fn_with_state(timeout, guard::timeout))
        .layer(middleware::from_fn(guard::guard))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        // 一番外に置く。guard が断った答えにも付く。
        .layer(middleware::from_fn(guard::stamp))
}

/// 書く操作を別の task で走らせ、その終わりを待つ。守りの層の時間切れ（[`REQUEST_TIMEOUT`]）が待つのをやめても、task は
/// commit まで走るので、書き込みが transaction の途中で捨てられない。そのため、書く操作の 503 は「書けたか分からない」
/// （送り直す前に読んで確かめる。docs の「API の決まり」）。
pub(crate) async fn detached<T, E>(
    work: impl std::future::Future<Output = Result<T, E>> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<errors::Failure> + Send + 'static,
{
    match tokio::spawn(work).await {
        Ok(result) => result,
        Err(e) => Err(errors::Failure::internal("task", &e).into()),
    }
}

async fn get_health(
    _input: local_issues_sdk::input::GetHealthInput,
) -> Result<GetHealthOutput, GetHealthError> {
    Ok(GetHealthOutput {
        status: "ok".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        now: aws_smithy_types::DateTime::from(std::time::SystemTime::now()),
    })
}
