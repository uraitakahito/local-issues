//! 外へ出す字の当て（`CheckOutbound`）と、会社の GitHub の owner の一覧（`GetCompanyOwners`・`SetCompanyOwners`）。
//!
//! - 当てるのは、的が会社の owner の repo か gist の時だけ。当たる物は、字の中の `local-<数>`（大文字・小文字を問わない）と、
//!   [`MIN_TITLE`] 字以上の課題の題（大文字・小文字を問わない）。短い題は、ふつうの字に紛れて当たりすぎるので当てない。
//! - 受けた字は、記録にも DB にも残さない（問い合わせの記録は method と path だけ。字は本文で受ける）。
//!   答えも字を返さず、当たった課題の番号だけを返す。
//! - owner の一覧は、設定の表の `company_owners` の行（JSON の字の並び。小文字・名の順）。名は記録に書かない。
use std::collections::BTreeSet;
use std::sync::Arc;

use local_issues_core::key::{LocalNumber, find_local_numbers, is_github_owner};
use local_issues_sdk::error::{CheckOutboundError, GetCompanyOwnersError, SetCompanyOwnersError};
use local_issues_sdk::input::{CheckOutboundInput, GetCompanyOwnersInput, SetCompanyOwnersInput};
use local_issues_sdk::model::OutboundMatch;
use local_issues_sdk::output::{
    CheckOutboundOutput, GetCompanyOwnersOutput, SetCompanyOwnersOutput,
};
use sqlx::SqlitePool;

use crate::db::{Db, now};
use crate::errors::Failure;

/// 当てる題の短さの下（字の数）。
pub const MIN_TITLE: i64 = 8;

/// 設定の表の、owner の一覧の行の名。
const OWNERS: &str = "company_owners";

/// owner の一覧を読む（無ければ空）。
async fn owners(pool: &SqlitePool, operation: &str) -> Result<Vec<String>, Failure> {
    let value: Option<String> = sqlx::query_scalar("select value from settings where name = ?1")
        .bind(OWNERS)
        .fetch_optional(pool)
        .await
        .map_err(|e| Failure::db(operation, e))?;
    match value {
        Some(v) => serde_json::from_str(&v).map_err(|e| Failure::internal(operation, &e)),
        None => Ok(Vec::new()),
    }
}

pub async fn get_company_owners(
    db: Arc<Db>,
    _input: GetCompanyOwnersInput,
) -> Result<GetCompanyOwnersOutput, GetCompanyOwnersError> {
    Ok(GetCompanyOwnersOutput {
        owners: owners(db.read(), "GetCompanyOwners").await?,
    })
}

pub async fn set_company_owners(
    db: Arc<Db>,
    input: SetCompanyOwnersInput,
) -> Result<SetCompanyOwnersOutput, SetCompanyOwnersError> {
    const OP: &str = "SetCompanyOwners";
    let mut names = BTreeSet::new();
    for owner in &input.owners {
        // 字の形の誤りでも名は返さない（名を答えや記録に写さない）。
        if !is_github_owner(owner) {
            return Err(Failure::invalid(
                "GitHub の owner の名でない物があります（英数字と - と _。頭と終わりは - でない。39 字まで）",
            )
            .into());
        }
        names.insert(owner.to_ascii_lowercase());
    }
    let names: Vec<String> = names.into_iter().collect();
    let value = serde_json::to_string(&names).map_err(|e| Failure::internal(OP, &e))?;
    sqlx::query(
        "insert into settings (name, value, updated_at, updated_by) values (?1, ?2, ?3, ?4) \
         on conflict (name) do update set value = excluded.value, updated_at = excluded.updated_at, \
         updated_by = excluded.updated_by",
    )
    .bind(OWNERS)
    .bind(value)
    .bind(now())
    .bind(&input.actor)
    .execute(db.write())
    .await
    .map_err(|e| Failure::db(OP, e))?;
    Ok(SetCompanyOwnersOutput { owners: names })
}

pub async fn check_outbound(
    db: Arc<Db>,
    input: CheckOutboundInput,
) -> Result<CheckOutboundOutput, CheckOutboundError> {
    const OP: &str = "CheckOutbound";
    let owners = owners(db.read(), OP).await?;
    let company = input
        .repo
        .as_deref()
        .and_then(|repo| repo.split_once('/'))
        .is_some_and(|(owner, _)| owners.iter().any(|o| o.eq_ignore_ascii_case(owner)));
    let checked = company || input.gist.unwrap_or(false);
    let mut matches = Vec::new();
    if checked {
        let numbers: BTreeSet<LocalNumber> = find_local_numbers(&input.text).into_iter().collect();
        let titles: Vec<(i64, String)> = sqlx::query_as(
            "select number, title from issues where length(title) >= ?1 order by number",
        )
        .bind(MIN_TITLE)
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
        owners_set: !owners.is_empty(),
        matches,
    })
}
