//! container の中だけの口（unix socket）と、それへ送る CLI。出してよい owner の一覧を書くのは、この道だけ。
//!
//! - host の口（TCP）には一覧を書く操作を置かない。AI の session が script で HTTP を書いても、一覧は変わらない。
//!   この socket は container の中の file（既定 [`DEFAULT_SOCKET`]。volume にも port にも出さない）で、600 で作る。
//!   届くのは `container exec local-issues.box local-issues-server allowed-owners set …` だけ（roster の guard が session からの形を止める）。
//! - Router は書く道 `PUT /settings/allowed-owners`（本文 `{"owners":[…]}`）だけを持ち、本文の上限と時間切れの層だけを掛ける。
//!   Host・Origin の守りは TCP の口の物（socket は container の中からしか届かない）。
//! - 書いた行の `updated_by` はいつも [`crate::outbound::ADMIN_ACTOR`]（名乗りは確かめられないので受けない）。答えは前の一覧と今の一覧と時刻。
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use crate::db::Db;
use crate::errors::Failure;
use crate::guard;
use crate::outbound::set_allowed_owners;

/// socket の file の既定の置き場（container の中。image が `/run/local-issues/` を作る）。
pub const DEFAULT_SOCKET: &str = "/run/local-issues/admin.sock";

/// container の中の口の Router。
pub fn admin_app(db: Arc<Db>, timeout: Duration) -> Router {
    Router::new()
        .route("/settings/allowed-owners", put(put_allowed_owners))
        .with_state(db)
        .layer(middleware::from_fn(guard::limit))
        .layer(middleware::from_fn_with_state(timeout, guard::timeout))
}

async fn put_allowed_owners(State(db): State<Arc<Db>>, body: Bytes) -> Response {
    let names = match serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("owners").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
    {
        Some(names) if names.len() <= 100 => names,
        _ => return Failure::invalid("本文は {\"owners\":[\"<名>\", …]}（100 まで）").reply(),
    };
    // TCP の書く操作と同じく別の task で commit まで走らせる（時間切れの層が待つのをやめても、書き込みを途中で捨てない）。
    let written = crate::detached(async move { set_allowed_owners(&db, &names).await }).await;
    match written {
        Ok((before, row)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "before": before,
                "owners": row.owners,
                "updatedAt": row.updated_at,
                "updatedBy": row.updated_by,
            })
            .to_string(),
        )
            .into_response(),
        Err(failure) => failure.reply(),
    }
}

/// socket を作る。前の file が残っていれば消し、作った file を 600 にする。
pub async fn bind(path: &Path) -> std::io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await?;
    Ok(listener)
}

/// CLI: socket へ一覧を送り、答えの本文（JSON）を返す。断られたら、その答えの本文を誤りで返す。
pub async fn send_allowed_owners(path: &Path, names: &[String]) -> Result<String, String> {
    let body = serde_json::json!({ "owners": names }).to_string();
    let mut stream = UnixStream::connect(path).await.map_err(|e| {
        format!(
            "{} につなげない（local-issues が動いているか）: {e}",
            path.display()
        )
    })?;
    let request = format!(
        "PUT /settings/allowed-owners HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let (head, answer) = text.split_once("\r\n\r\n").ok_or("答えを読めない")?;
    let ok = head
        .lines()
        .next()
        .is_some_and(|status| status.split(' ').nth(1) == Some("200"));
    let busy = head
        .lines()
        .next()
        .is_some_and(|status| status.split(' ').nth(1) == Some("503"));
    if ok {
        Ok(answer.to_owned())
    } else if busy {
        Err(format!(
            "{answer}（503: 書けたか分からない。送り直す前に GET /settings/allowed-owners で確かめる）"
        ))
    } else {
        Err(answer.to_owned())
    }
}
