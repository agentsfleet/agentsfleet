//! A web call's receipt: a replacement run asking what a dead run of its turn
//! was already answered reads that answer, and no vendor is charged again.
//!
//! The key is the effect key ([`crate::run::effect::key`]): the turn, the
//! operation and the call less its fence and number. A replacement's nth ask
//! of a key reads the nth answer another run of the turn stored, as an
//! effect's does. A call that ended without an answer stores none, so asking
//! it again dispatches.

use af_core::id::Uuid7;
use serde::{Serialize, de::DeserializeOwned};

use super::{Claim, VendorName, failure::reservation};
use crate::{Result, run::Runs, run::effect};

/// Another run's answer to the same ask, and the vendor that gave it.
#[derive(sqlx::FromRow)]
struct Landed {
    vendor: String,
    response: String,
}

impl Claim<'_> {
    /// The call's number as its row binds it.
    pub(super) fn number(&self) -> i64 {
        i64::try_from(self.call_number).unwrap_or(i64::MAX)
    }

    /// The key this call's receipt is found by within `turn`.
    pub(super) fn key(&self, turn: &Uuid7, operation: &str) -> String {
        effect::key(turn, operation, &self.call)
    }

    /// The answer another run of `turn` stored for this ask, recorded as this
    /// call's own at a count of zero, so this run's next ask counts past it.
    ///
    /// # Errors
    /// Refuses as a reservation failure when the datastore would not answer.
    pub(super) async fn landed<T: DeserializeOwned>(
        &self,
        runs: &Runs,
        turn: &Uuid7,
        operation: &'static str,
    ) -> Result<Option<T>> {
        let key = self.key(turn, operation);
        let mut connection = runs.pool().acquire().await.map_err(reservation)?;
        let landed: Option<Landed> = sqlx::query_as(include_str!("sql/landed.sql"))
            .bind(&key)
            .bind(self.run)
            .bind(self.number())
            .fetch_optional(&mut *connection)
            .await
            .map_err(reservation)?;
        let Some(landed) = landed else {
            return Ok(None);
        };
        let answer =
            serde_json::from_str(&landed.response).map_err(af_core::json::Unreadable::from)?;
        sqlx::query(include_str!("sql/reuse.sql"))
            .bind(self.run)
            .bind(self.number())
            .bind(&landed.vendor)
            .bind(operation)
            .bind(&key)
            .bind(&landed.response)
            .execute(&mut *connection)
            .await
            .map_err(reservation)?;
        let (run_id, vendor, event) = (
            self.run.as_str(),
            landed.vendor.as_str(),
            "web_receipt_reused",
        );
        tracing::info!(run_id, vendor, operation, event);
        Ok(Some(answer))
    }

    /// Keeps `answer` as this call's receipt from `vendor`, on the row this
    /// ask reserved within `turn`.
    ///
    /// The vendor has already been charged, so a receipt that cannot be
    /// written still returns the answer; only a replacement run asking the
    /// same call would dispatch again.
    pub(super) async fn answered<T: Serialize + Sync>(
        &self,
        runs: &Runs,
        turn: &Uuid7,
        (vendor, operation): (VendorName, &'static str),
        answer: &T,
    ) {
        let kept = async {
            let response =
                serde_json::to_string(answer).map_err(af_core::json::Unreadable::from)?;
            let mut connection = runs.pool().acquire().await?;
            sqlx::query(include_str!("sql/answered.sql"))
                .bind(self.run)
                .bind(self.number())
                .bind(vendor.name())
                .bind(operation)
                .bind(response)
                .bind(self.key(turn, operation))
                .execute(&mut *connection)
                .await
                .map_err(reservation)?;
            Ok::<(), crate::Error>(())
        };
        if let Err(unkept) = kept.await {
            let (run_id, vendor, event) =
                (self.run.as_str(), vendor.name(), "web_receipt_unwritten");
            let error_code = unkept.code().as_str();
            tracing::warn!(run_id, vendor, operation, event, error_code);
        }
    }
}
