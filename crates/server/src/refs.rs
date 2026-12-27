//! 外の課題の写し（roster が読んで送る。local-issues は外へつながらない）。
//!
//! 受けるのは Key・URL・題・状態だけ（本文・コメントは定義に欄が無い）。Key は core の [`ExternalKey`] で読み、
//! GitHub の owner と repo は小文字に寄せる（`Org/Repo#1` と `org/repo#1` を 1 行にする）。道具は Key の形で決める。
//!
//! 対の課題の読み直し（`SyncCounterpart`）は、写しと、対の課題の題・状態・読めない印を 1 つの transaction で書く
//! （正本は Jira・GitHub。対の課題の題と状態を書くのは、ここと `PairIssue` だけ）。
use std::sync::Arc;

use local_issues_core::key::ExternalKey;
use local_issues_sdk::error::{PutExternalRefError, SyncCounterpartError};
use local_issues_sdk::input::{PutExternalRefInput, SyncCounterpartInput};
use local_issues_sdk::model::ExternalRef;
use local_issues_sdk::output::{PutExternalRefOutput, SyncCounterpartOutput};
use sqlx::SqliteExecutor;

use crate::db::{Db, now};
use crate::errors::Failure;
use crate::issues::{already_paired, begin, commit, copy_title, existing, load, paired, time};

/// 外の課題の Key を読み、整えた Key と道具（`jira`・`github`）を返す。
fn external_of(key: &str) -> Result<(String, &'static str), Failure> {
    let key = ExternalKey::parse(key).ok_or_else(|| {
        Failure::invalid(format!(
            "外の課題の Key の形が違います（ABC-12・owner/repo#12）: {key}"
        ))
    })?;
    let tool = match key {
        ExternalKey::Jira { .. } => "jira",
        ExternalKey::GitHub { .. } => "github",
    };
    Ok((key.to_string(), tool))
}

/// URL は `https://` で始まる物だけ。
fn check_url(url: &str) -> Result<(), Failure> {
    if !url.starts_with("https://") {
        return Err(Failure::invalid("URL は https:// で始まる物だけを受けます"));
    }
    Ok(())
}

/// 写しの行を入れる（在れば書き替える）。
async fn upsert<'e>(
    executor: impl SqliteExecutor<'e>,
    operation: &str,
    row: &ExternalRefRow<'_>,
) -> Result<(), Failure> {
    sqlx::query(
        "insert into external_refs (key, tool, url, title, state, copied_at) values (?1, ?2, ?3, ?4, ?5, ?6) \
         on conflict (key) do update set tool = excluded.tool, url = excluded.url, title = excluded.title, \
         state = excluded.state, copied_at = excluded.copied_at",
    )
    .bind(row.key)
    .bind(row.tool)
    .bind(row.url)
    .bind(row.title)
    .bind(row.state)
    .bind(row.copied_at)
    .execute(executor)
    .await
    .map_err(|e| Failure::db(operation, e))?;
    Ok(())
}

/// 入れる写しの行。
struct ExternalRefRow<'a> {
    key: &'a str,
    tool: &'a str,
    url: &'a str,
    title: &'a str,
    state: &'a str,
    copied_at: &'a str,
}

pub async fn put_external_ref(
    db: Arc<Db>,
    input: PutExternalRefInput,
) -> Result<PutExternalRefOutput, PutExternalRefError> {
    const OP: &str = "PutExternalRef";
    let (key, tool) = external_of(&input.key)?;
    check_url(&input.url)?;
    let copied_at = now();
    upsert(
        db.write(),
        OP,
        &ExternalRefRow {
            key: &key,
            tool,
            url: &input.url,
            title: &input.title,
            state: &input.state,
            copied_at: &copied_at,
        },
    )
    .await?;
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

pub async fn sync_counterpart(
    db: Arc<Db>,
    input: SyncCounterpartInput,
) -> Result<SyncCounterpartOutput, SyncCounterpartError> {
    const OP: &str = "SyncCounterpart";
    let (from, _) = external_of(&input.counterpart)?;
    // 移った先が無いか、今の Key と同じなら、Key は替えない。
    let (to, tool) = external_of(input.moved_to.as_deref().unwrap_or(&input.counterpart))?;
    check_url(&input.url)?;
    let (copy, title) = copy_title(&input.title)?;
    let lost = input.lost.unwrap_or(false);
    let at = now();
    let mut tx = begin(&db, OP).await?;
    let Some(number) = paired(&mut tx, OP, &from).await? else {
        return Err(Failure::not_found(format!("{from} の対の課題が在りません")).into());
    };
    let current = existing(&mut tx, OP, number).await?;
    if to != from {
        if let Some(other) = paired(&mut tx, OP, &to).await? {
            return Err(already_paired(&to, other).into());
        }
        // 前の Key の写しは消す（写しの Key を今の Key に替える）。結びの相手の Key は替えない。
        sqlx::query("delete from external_refs where key = ?1")
            .bind(&from)
            .execute(&mut *tx)
            .await
            .map_err(|e| Failure::db(OP, e))?;
    }
    upsert(
        &mut *tx,
        OP,
        &ExternalRefRow {
            key: &to,
            tool,
            url: &input.url,
            title: &copy,
            state: &input.state,
            copied_at: &at,
        },
    )
    .await?;
    // 外の状態の種類の名は、課題の状態の名と同じ（todo・in_progress・done）。無ければ替えない。
    // 読めない時（lost）は category を見ない（前に読んだ写しの種類で、訳を添えて閉じた対を開き直さないため）。
    let status = match input.category {
        Some(category) if !lost => category,
        _ => current.status.clone(),
    };
    // 読めない間は、初めに読めないと書いた時刻のまま（読み直すたびに変えた時刻を動かさない）。
    let lost_at = lost.then(|| {
        current
            .counterpart_lost_at
            .clone()
            .unwrap_or_else(|| at.clone())
    });
    let changed = current.counterpart.as_deref() != Some(to.as_str())
        || current.title != title
        || current.status != status
        || current.counterpart_lost_at != lost_at;
    if changed {
        sqlx::query(
            "update issues set counterpart = ?1, title = ?2, status = ?3, counterpart_lost_at = ?4, \
             updated_at = ?5, updated_by = ?6 where number = ?7",
        )
        .bind(&to)
        .bind(&title)
        .bind(&status)
        .bind(lost_at.as_deref())
        .bind(&at)
        .bind(&input.actor)
        .bind(number)
        .execute(&mut *tx)
        .await
        .map_err(|e| Failure::db(OP, e))?;
    }
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(SyncCounterpartOutput { issue })
}
