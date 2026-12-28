use super::Ticket;

#[test]
fn ticket_from_revision_matches_only_its_recorded_run_version() {
    let ticket = Ticket::from_revision(42);
    assert!(ticket.permits_revision(42));
    assert!(!ticket.permits_revision(41));
    assert!(!ticket.permits_revision(43));
}
