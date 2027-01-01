//! 外へ出す字の当て（`CheckOutbound`）と、出してよい GitHub の owner の一覧（読む `GetAllowedOwners`。書くのは container の中の口
//! （[`crate::admin`]）だけ）。
//!
//! - 当てないのは、的が出してよい owner の repo の時だけ（一覧に無い owner の repo・的の無い送り・gist・一覧が空の時は、いつも当てる）。
//!   当たる物は、字の中の `local-<数>`（大文字・小文字を問わない）と、
//!   [`MIN_TITLE`] 字以上の課題の題（大文字・小文字を問わない）。短い題は、ふつうの字に紛れて当たりすぎるので当てない。
//!   対の課題の題は、写しの題（の頭の [`TITLE_MAX`] 字）と同じ時だけ当てない（もともと社の Jira・GitHub に在る字なので）。
//!   写しと違う題の対・子の課題の題・番号（対の番号も）は今どおり当てる。
//! - 受けた字は、記録にも DB にも残さない（問い合わせの記録は method と path だけ。字は本文で受ける）。
//!   答えも字を返さず、当たった課題の番号だけを返す。
//! - owner の一覧は、設定の表の `allowed_owners` の行（JSON の字の並び。小文字・名の順）。行がまだ無い時だけ、起こす時に
//!   環境変数 `LOCAL_ISSUES_ALLOWED_OWNERS` の名を入れる（[`seed_allowed_owners`]）。0.1.0 の `company_owners` の行は読まない
//!   （消さずに残すので、0.1.0 へ戻しても前のとおりに動く）。
use std::collections::BTreeSet;
use std::sync::Arc;

use local_issues_core::key::{LocalNumber, find_local_numbers, is_github_owner};
use local_issues_sdk::error::{CheckOutboundError, GetAllowedOwnersError};
use local_issues_sdk::input::{CheckOutboundInput, GetAllowedOwnersInput};
use local_issues_sdk::model::OutboundMatch;
use local_issues_sdk::output::{CheckOutboundOutput, GetAllowedOwnersOutput};
use sqlx::SqlitePool;

use crate::db::{Db, now};
use crate::errors::Failure;
use crate::issues::{TITLE_MAX, time};

/// 当てる題の短さの下（字の数）。
pub const MIN_TITLE: i64 = 8;

/// 設定の表の、出してよい owner の一覧の行の名。
const ALLOWED: &str = "allowed_owners";

/// 起こす時の初めの値で入れた行の `updated_by`（書いた道の名）。
pub const SEED_ACTOR: &str = "LOCAL_ISSUES_ALLOWED_OWNERS";

/// container の中の口（[`crate::admin`]）で書いた行の `updated_by`（書いた道の名。書いた人は確かめられないので名乗らせない）。
pub const ADMIN_ACTOR: &str = "admin-socket";

/// 一覧の行（名の並びと、最後に変えた時刻・道）。
pub struct AllowedRow {
    pub owners: Vec<String>,
    pub updated_at: String,
    pub updated_by: String,
}

/// 一覧の行を読む（無ければ `None`）。
pub async fn allowed_row(
    pool: &SqlitePool,
    operation: &str,
) -> Result<Option<AllowedRow>, Failure> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("select value, updated_at, updated_by from settings where name = ?1")
            .bind(ALLOWED)
            .fetch_optional(pool)
            .await
            .map_err(|e| Failure::db(operation, e))?;
    row.map(|(value, updated_at, updated_by)| {
        Ok(AllowedRow {
            owners: serde_json::from_str(&value).map_err(|e| Failure::internal(operation, &e))?,
            updated_at,
            updated_by,
        })
    })
    .transpose()
}

/// owner の一覧を読む（行が無ければ空）。
async fn owners(pool: &SqlitePool, operation: &str) -> Result<Vec<String>, Failure> {
    let value: Option<String> = sqlx::query_scalar("select value from settings where name = ?1")
        .bind(ALLOWED)
        .fetch_optional(pool)
        .await
        .map_err(|e| Failure::db(operation, e))?;
    match value {
        Some(v) => serde_json::from_str(&v).map_err(|e| Failure::internal(operation, &e)),
        None => Ok(Vec::new()),
    }
}

/// owner の名を確かめ、小文字に寄せて重なりを除く（名の順）。形の違う名があれば訳。
fn normalize<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Vec<String>, Failure> {
    let mut out = BTreeSet::new();
    for owner in names {
        if !is_github_owner(owner) {
            return Err(Failure::invalid(
                "GitHub の owner の名でない物があります（英数字と - と _。頭と終わりは - でない。39 字まで）",
            ));
        }
        out.insert(owner.to_ascii_lowercase());
    }
    Ok(out.into_iter().collect())
}

pub async fn get_allowed_owners(
    db: Arc<Db>,
    _input: GetAllowedOwnersInput,
) -> Result<GetAllowedOwnersOutput, GetAllowedOwnersError> {
    const OP: &str = "GetAllowedOwners";
    let Some(row) = allowed_row(db.read(), OP).await? else {
        return Ok(GetAllowedOwnersOutput {
            owners: Vec::new(),
            updated_at: None,
            updated_by: None,
        });
    };
    Ok(GetAllowedOwnersOutput {
        owners: row.owners,
        updated_at: Some(time(OP, &row.updated_at)?),
        updated_by: Some(row.updated_by),
    })
}

/// 一覧を置き換える（container の中の口だけが呼ぶ）。名を確かめ、小文字に寄せて重なりを除く。前の一覧と今の行を返す。
pub async fn set_allowed_owners(
    db: &Db,
    names: &[String],
) -> Result<(Vec<String>, AllowedRow), Failure> {
    const OP: &str = "SetAllowedOwners";
    let before = allowed_row(db.read(), OP)
        .await?
        .map(|r| r.owners)
        .unwrap_or_default();
    let owners = normalize(names.iter().map(String::as_str))?;
    let value = serde_json::to_string(&owners).map_err(|e| Failure::internal(OP, &e))?;
    let updated_at = now();
    sqlx::query(
        "insert into settings (name, value, updated_at, updated_by) values (?1, ?2, ?3, ?4) \
         on conflict (name) do update set value = excluded.value, updated_at = excluded.updated_at, \
         updated_by = excluded.updated_by",
    )
    .bind(ALLOWED)
    .bind(value)
    .bind(&updated_at)
    .bind(ADMIN_ACTOR)
    .execute(db.write())
    .await
    .map_err(|e| Failure::db(OP, e))?;
    Ok((
        before,
        AllowedRow {
            owners,
            updated_at,
            updated_by: ADMIN_ACTOR.to_owned(),
        },
    ))
}

/// 起こす時に、出してよい owner の一覧の行がまだ無ければ、`list`（`,` 区切り。前後の空白と空の名は除く）を入れる。
/// 行が在れば（空の一覧でも）替えない（起こし直すたびに、HUMAN が後で替えた一覧を戻さない）。入れた名を返す（替えなければ `None`）。
pub async fn seed_allowed_owners(db: &Db, list: &str) -> Result<Option<Vec<String>>, String> {
    const OP: &str = "seed";
    let names =
        normalize(list.split(',').map(str::trim).filter(|s| !s.is_empty())).map_err(|_| {
            "LOCAL_ISSUES_ALLOWED_OWNERS に GitHub の owner の名でない物があります".to_owned()
        })?;
    let value = serde_json::to_string(&names).map_err(|e| e.to_string())?;
    let done = sqlx::query(
        "insert into settings (name, value, updated_at, updated_by) values (?1, ?2, ?3, ?4) \
         on conflict (name) do nothing",
    )
    .bind(ALLOWED)
    .bind(value)
    .bind(now())
    .bind(SEED_ACTOR)
    .execute(db.write())
    .await
    .map_err(|e| format!("{OP}: {e}"))?;
    Ok((done.rows_affected() == 1).then_some(names))
}

pub async fn check_outbound(
    db: Arc<Db>,
    input: CheckOutboundInput,
) -> Result<CheckOutboundOutput, CheckOutboundError> {
    const OP: &str = "CheckOutbound";
    let owners = owners(db.read(), OP).await?;
    // 当てないのは、gist でなく、的の repo の owner が一覧に在る時だけ（的の無い送り・一覧が空も当てる）。
    let allowed = input
        .repo
        .as_deref()
        .and_then(|repo| repo.split_once('/'))
        .is_some_and(|(owner, _)| owners.iter().any(|o| o.eq_ignore_ascii_case(owner)));
    let checked = !allowed || input.gist.unwrap_or(false);
    let mut matches = Vec::new();
    if checked {
        let numbers: BTreeSet<LocalNumber> = find_local_numbers(&input.text).into_iter().collect();
        // 対の課題で、題が同じ Key の写しの題（課題の題に入れた頭の字）と同じ物は除く。
        let titles: Vec<(i64, String)> = sqlx::query_as(
            "select i.number, i.title from issues i where length(i.title) >= ?1 \
             and not (i.counterpart is not null and exists (select 1 from external_refs r \
                      where r.key = i.counterpart and substr(r.title, 1, ?2) = i.title)) \
             order by i.number",
        )
        .bind(MIN_TITLE)
        .bind(TITLE_MAX as i64)
        .fetch_all(db.read())
        .await
        .map_err(|e| Failure::db(OP, e))?;
        let text = input.text.to_lowercase();
        let by_title: BTreeSet<u64> = titles
            .into_iter()
            .filter(|(_, title)| text.contains(&title.to_lowercase()))
            .filter_map(|(n, _)| u64::try_from(n).ok())
            .collect();
        let mut all: BTreeSet<(u64, &str)> =
            numbers.into_iter().map(|n| (n.get(), "number")).collect();
        all.extend(by_title.into_iter().map(|n| (n, "title")));
        matches = all
            .into_iter()
            .map(|(n, by)| OutboundMatch {
                key: format!("local-{n}"),
                by: by.to_owned(),
            })
            .collect();
    }
    Ok(CheckOutboundOutput {
        checked,
        allowed_set: !owners.is_empty(),
        matches,
    })
}
