use super::OptionalHost;

fn active_row() -> OptionalHost {
    OptionalHost {
        status: Some(crate::sql::RUNNER_STATUS_ACTIVE.to_owned()),
        cordon_reason: None,
        degraded: Some(false),
        run_version: Some(9),
        decision_selected: Some(true),
        serves: Some(true),
        tenant_owned: Some(false),
        authorized: Some(true),
    }
}

#[test]
fn optional_host_into_held_maps_authorized_active_host() {
    let row = active_row();
    assert_ne!(format!("{row:?}"), "");
    assert!(row.into_held().is_some_and(|held| {
        held.can_assign()
            && held.run_version() == 9
            && held.decision_selected()
            && held.serves()
            && !held.tenant_owned()
    }));
}

#[test]
fn optional_host_into_held_refuses_absent_or_unauthorized_host() {
    let absent = OptionalHost {
        status: None,
        cordon_reason: None,
        degraded: None,
        run_version: None,
        decision_selected: None,
        serves: None,
        tenant_owned: None,
        authorized: None,
    };
    assert!(absent.into_held().is_none());

    let mut unauthorized = active_row();
    unauthorized.authorized = Some(false);
    assert!(unauthorized.into_held().is_none());
}

#[test]
fn optional_host_into_held_reflects_closed_and_tenant_flags() {
    let mut degraded = active_row();
    degraded.degraded = Some(true);
    assert!(degraded.into_held().is_some_and(|held| !held.can_assign()));

    let mut cordoned = active_row();
    cordoned.cordon_reason = Some("quarantine".to_owned());
    assert!(cordoned.into_held().is_some_and(|held| !held.can_assign()));

    let mut draining = active_row();
    draining.status = Some("draining".to_owned());
    assert!(draining.into_held().is_some_and(|held| !held.can_assign()));

    let mut tenant_host = active_row();
    tenant_host.serves = Some(false);
    tenant_host.tenant_owned = Some(true);
    tenant_host.decision_selected = Some(false);
    assert!(tenant_host.into_held().is_some_and(|held| {
        held.can_assign() && !held.serves() && held.tenant_owned() && !held.decision_selected()
    }));
}
