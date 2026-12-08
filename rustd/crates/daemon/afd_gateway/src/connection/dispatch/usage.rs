//! Mid-run usage reports (`Up::UsageReport`) record completed model requests
//! idempotently without modifying `thread.runs` or `thread.threads`.

use std::borrow::Cow;
use std::num::NonZeroU64;

use af_core::id::Uuid7;
use af_wire::{
    protocol::{Answer, UsageAckResponse},
    usage::RequestLines,
};

use super::super::{ConnectionServices, Message, context::answer};
use crate::{Operation, Result};

impl ConnectionServices {
    /// Records completed model request lines for one live attempt and answers
    /// the highest recorded request sequence.
    pub(in super::super) async fn usage_report(
        &self,
        request_id: NonZeroU64,
        attempt_id: Cow<'_, str>,
        fencing_token: u64,
        _seq: u32,
        lines: RequestLines,
    ) -> Result<()> {
        let id = match Uuid7::parse(attempt_id.as_ref()) {
            Ok(id) => id,
            Err(error) => {
                let error: crate::Error = error.into();
                crate::Gateway::observe(&error, Operation::Renewal);
                return self
                    .send(&Message::UsageAck {
                        request_id,
                        attempt_id,
                        answer: answer(Err(error)),
                    })
                    .await;
            }
        };
        let outcome = self
            .operation(Operation::Renewal, async {
                Ok(self
                    .runs
                    .record_usage_report(
                        &self.handle.runner,
                        &id,
                        fencing_token,
                        &lines.0,
                        self.gateway.inner.dependencies.wall_clock.now(),
                    )
                    .await?)
            })
            .await;
        let mut cancel_exhausted = false;
        let reply: Answer<'_, UsageAckResponse> = match outcome {
            Ok(recorded_through) => Answer::Ok {
                response: UsageAckResponse { recorded_through },
            },
            Err(error) => {
                crate::Gateway::observe(&error, Operation::Renewal);
                if error.code() == af_core::error_code::RUN_RENEWAL_NO_CREDITS {
                    cancel_exhausted = true;
                }
                if !error.retryable() {
                    self.cache.forget(&id);
                }
                answer(Err(error))
            }
        };
        self.send(&Message::UsageAck {
            request_id,
            attempt_id: attempt_id.clone(),
            answer: reply,
        })
        .await?;
        if cancel_exhausted {
            self.send(&Message::Cancel {
                run_id: attempt_id,
                error_code: af_core::error_code::RUN_RENEWAL_NO_CREDITS.as_str().into(),
            })
            .await?;
        }
        Ok(())
    }
}
