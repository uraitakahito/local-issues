//! 外の課題の写し（roster が読んで送る。local-issues は外へつながらない）。
//!
//! 受けるのは Key・URL・題・状態だけ（本文・コメントは定義に欄が無い）。Key は core の [`ExternalKey`] で読み、
//! GitHub の owner と repo は小文字に寄せる（`Org/Repo#1` と `org/repo#1` を 1 行にする）。道具は Key の形で決める。
use std::sync::Arc;

use local_issues_core::key::ExternalKey;
use local_issues_sdk::error::PutExternalRefError;
use local_issues_sdk::input::PutExternalRefInput;
use local_issues_sdk::model::ExternalRef;
use local_issues_sdk::output::PutExternalRefOutput;

use crate::db::{Db, now};
use crate::errors::Failure;
use crate::issues::time;

pub async fn put_external_ref(
    db: Arc<Db>,
    input: PutExternalRefInput,
) -> Result<PutExternalRefOutput, PutExternalRefError> {
    const OP: &str = "PutExternalRef";
    let key = ExternalKey::parse(&input.key).ok_or_else(|| {
        Failure::invalid(format!(
            "外の課題の Key の形が違います（ABC-12・owner/repo#12）: {}",
            input.key
        ))
    })?;
    if !input.url.starts_with("https://") {
        return Err(Failure::invalid("URL は https:// で始まる物だけを受けます").into());
    }
    let tool = match key {
        ExternalKey::Jira { .. } => "jira",
        ExternalKey::GitHub { .. } => "github",
    };
    let key = key.to_string();
    let copied_at = now();
    sqlx::query(
        "insert into external_refs (key, tool, url, title, state, copied_at) values (?1, ?2, ?3, ?4, ?5, ?6) \
         on conflict (key) do update set tool = excluded.tool, url = excluded.url, title = excluded.title, \
         state = excluded.state, copied_at = excluded.copied_at",
    )
    .bind(&key)
    .bind(tool)
    .bind(&input.url)
    .bind(&input.title)
    .bind(&input.state)
    .bind(&copied_at)
    .execute(db.write())
    .await
    .map_err(|e| Failure::db(OP, e))?;
    Ok(PutExternalRefOutput {
        r#ref: ExternalRef {
            key,
            tool: tool.to_owned(),
            url: input.url,
            title: input.title,
            state: input.state,
            copied_at: time(OP, &copied_at)?,
        },
    })
}
