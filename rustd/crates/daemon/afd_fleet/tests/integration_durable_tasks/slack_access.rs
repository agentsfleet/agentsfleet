//! Slack person access stays enforced after the `plan` column drop, while a
//! report-turn task stays allowed.

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskInputMode, DurableTaskInputReceiptInput,
};
use af_wire::turn::TurnKind;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::{IncomingTurn, Key, Producer, Reply};

use super::fixture::{Case, exercise};
use super::task_tools::{statement, task_start, valid};

async fn seed_slack_person(case: &Case) {
    let mut conn = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("slack seed connection");
    let install_id = afd_db::test_util::mint_id();
    let user_id = afd_db::test_util::mint_id();
    let subject = format!("slack-person-{}", user_id.as_str());
    let email = format!("slack-{}@example.test", user_id.as_str());
    afd_db::test_util::UserSeed::new(
        &user_id,
        &case.held.acquired.opened.tenant_id,
        &subject,
        &email,
    )
    .insert(&mut *conn)
    .await
    .expect("workspace tenant user");
    let tenant = &case.held.acquired.opened.tenant_id;
    sqlx::query(
        "INSERT INTO connector.installs \
         (id, provider, external_account_id, tenant_id, created_at, updated_at) \
         VALUES ($1, 'slack', 'T0001', $2, now(), now())",
    )
    .bind(&install_id)
    .bind(tenant)
    .execute(&mut *conn)
    .await
    .expect("slack install");
    sqlx::query(
        "INSERT INTO connector.person_links \
         (tenant_id, install_id, team_id, external_user_id, user_id, created_at, updated_at) \
         VALUES ($1, $2, 'T0001', 'U0001', $3, now(), now())",
    )
    .bind(tenant)
    .bind(&install_id)
    .bind(&user_id)
    .execute(&mut *conn)
    .await
    .expect("slack person link");
}

async fn start_from(
    case: &Case,
    turn: &Uuid7,
    title: &str,
    objective: &str,
    stmt: &str,
) -> (Uuid7, String) {
    let bound = case
        .tasks
        .interpret(
            case.run(),
            &valid(task_start(
                case,
                turn,
                &afd_db::test_util::mint_id(),
                title,
                objective,
                vec![statement(stmt)],
            )),
        )
        .await
        .expect("start task");
    let item = bound.items.first().expect("bound item");
    let task_id = Uuid7::parse(item.durable_task_id.as_deref().expect("task id")).expect("uuid7");
    (task_id, item.item_id.clone())
}

fn queued_receipt(
    case: &Case,
    turn: &Uuid7,
    item_id: &str,
    task_id: &Uuid7,
) -> garde::Valid<DurableTaskInputReceiptInput> {
    garde::Unvalidated::new(DurableTaskInputReceiptInput {
        fencing_token: case.run().fencing_token,
        operation_id: afd_db::test_util::mint_id().into(),
        source_turn_id: turn.to_string(),
        item_id: item_id.to_owned(),
        durable_task: Some(DecisionDurableTaskVersion {
            durable_task_id: task_id.to_string(),
            generation: 1,
        }),
        mode: DurableTaskInputMode::Queued,
        response_text: None,
    })
    .validate()
    .expect("valid receipt")
}

// Dimension 6.7 — unlinking a Slack sender refuses input acceptance for their
// task after the `plan` column drop, while a report-turn task stays allowed.
#[tokio::test]
async fn integration_a_task_from_a_slack_person_who_lost_access_is_refused() {
    exercise(async |case| {
        seed_slack_person(case).await;
        let slack_key = afd_db::test_util::mint_id();
        let slack_turn = case
            .turns
            .admit(IncomingTurn {
                producer: Producer::SlackMention,
                key: Key::Repeated(slack_key.as_str()),
                fleet: &case.scope.fleet_id,
                workspace: &case.scope.workspace_id,
                actor: "slack:T0001:U0001",
                event_type: TurnKind::Chat,
                request_json: r#"{"message":"[Slack] fix lint","human_message":"fix lint"}"#,
                reply: Reply::None,
                sender_id: None,
            })
            .await
            .expect("slack mention turn")
            .stored
            .id;
        case.assign(&slack_turn).await;
        let (slack_task, slack_item) =
            start_from(case, &slack_turn, "slack-task", "Fix lint", "lint").await;

        let report_turn = case
            .source(
                Producer::DurableTaskReport,
                &format!("durable_task:{slack_task}"),
            )
            .await;
        case.assign(&report_turn).await;
        let (report_task, report_item) = start_from(
            case,
            &report_turn,
            "report-task",
            "Follow-up from stop report",
            "follow",
        )
        .await;

        sqlx::query("DELETE FROM connector.person_links WHERE tenant_id = $1")
            .bind(&case.held.acquired.opened.tenant_id)
            .execute(
                &mut *case
                    .held
                    .fixtures
                    .database
                    .acquire()
                    .await
                    .expect("unlink connection"),
            )
            .await
            .expect("unlink slack sender");

        let refused = case
            .tasks
            .accept_input(
                case.run(),
                &queued_receipt(case, &slack_turn, &slack_item, &slack_task),
            )
            .await
            .expect_err("unlinked Slack sender is refused at input acceptance");
        assert_eq!(refused.code(), error_code::DURABLE_TASK_NOT_FOUND);

        case.tasks
            .accept_input(
                case.run(),
                &queued_receipt(case, &report_turn, &report_item, &report_task),
            )
            .await
            .expect("report-turn task stays allowed");

        let (slack_ok, report_ok): (bool, bool) = sqlx::query_as(
            "SELECT fleet.durable_task_person_allowed($1, $3, $4, $5, $6), \
                    fleet.durable_task_person_allowed($2, $3, $4, $5, $6)",
        )
        .bind(&slack_task)
        .bind(&report_task)
        .bind(Producer::SlackMention.as_str())
        .bind(afd_connector::Provider::Slack.id())
        .bind(afd_connector::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_connector::slack::PERSON_ACTOR_SEPARATOR)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("person_allowed connection"),
        )
        .await
        .expect("durable_task_person_allowed check");
        assert!(!slack_ok, "unlinked Slack originator is refused");
        assert!(report_ok, "report-turn task remains allowed");
    })
    .await;
}
