//! Only a held run can change the fleet's persisted Reports to destination.
use super::{Assigned, Method, Supervisor, connect_github};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_run_sets_and_clears_the_connected_report_destination() {
    let mut supervisor = Supervisor::new();
    let held = Box::pin(Assigned::boot(&mut supervisor)).await;
    let path = format!("/v1/runners/me/runs/{}/output", held.run_id);
    let target = "agentsfleet/docs#12";
    let settings =
        json!({"fencing_token":held.fence,"provider":"github","address":target,"mode":"quiet_ok"});
    for rejected in [
        settings.clone(),
        json!({"fencing_token":held.fence,"provider":"github"}),
        json!({"fencing_token":held.fence,"provider":"unknown","address":target}),
        json!({"fencing_token":held.fence,"provider":"slack","address":"missing channel"}),
    ] {
        let (status, problem) = held.call(Method::PUT, &path, Some(&rejected)).await;
        assert!((400..500).contains(&status), "{status} {problem}");
        assert!(problem.get("error_code").is_some(), "{problem}");
    }
    connect_github(&held).await;
    let (status, saved) = held.call(Method::PUT, &path, Some(&settings)).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(
        saved,
        json!({"output_provider":"github","output_address":target,"output_mode":"quiet_ok"})
    );
    let clear = json!({"fencing_token":held.fence});
    let (status, cleared) = held.call(Method::PUT, &path, Some(&clear)).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(
        cleared
            .get("output_provider")
            .is_none_or(serde_json::Value::is_null)
    );
    let (status, _) = held.call(Method::PUT, &path, Some(&settings)).await;
    assert_eq!(status, 200);
    held.supersede().await;
    let (status, problem) = held.call(Method::PUT, &path, Some(&clear)).await;
    assert_eq!(status, 409, "{problem}");
    let saved: Option<String> =
        sqlx::query_scalar("SELECT output_address FROM fleet.fleets WHERE id = $1")
            .bind(&held.scene.fleet)
            .fetch_one(&mut *held.connection().await)
            .await
            .expect("the fleet output address");
    assert_eq!(saved.as_deref(), Some(target));
    held.finish(supervisor).await;
}
