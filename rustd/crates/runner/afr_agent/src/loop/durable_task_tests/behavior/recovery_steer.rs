//! Durable-task steered input isolation at the root execution boundary.

use super::recovery::{first_messages, user_text_count};
use super::recovery_fixture::*;
use super::*;

// A task reads the fleet's written input text alone and never the original user
// message from the source turn.
#[tokio::test]
async fn a_task_reads_the_text_the_fleet_wrote() -> crate::Result<()> {
    let mut native = receipts();
    native.goals.inputs.current_message = Some("tell the lint task to use pnpm".to_owned());
    let mut steered = accepted(ITEM, 1);
    steered.accepted_text = "use pnpm, not npm".to_owned();
    steered.interpretation = String::new();
    native.inputs = vec![steered];
    let script = Script::new([vec![say("Switched to pnpm."), ended(false)]]);
    let _output = execute(&script, &native, None).await?;
    let messages = first_messages(&script)?;
    assert!(user_text_count(&messages, "use pnpm, not npm") > 0);
    assert_eq!(user_text_count(&messages, "tell the lint task"), 0);
    Ok(())
}
