//! A Postgres trigger that refuses one fleet's chosen updates, removed on drop.
//!
//! Setup faults worth proving happen inside a committed sequence: the
//! activation update, or the receipt saved after an append. A trigger scoped
//! to one fixture fleet makes that single statement fail exactly where
//! production would see a lost connection or an aborted transaction, while
//! every other fleet in the shared lane is untouched.
//!
//! The setup suite and the router suite both drive it from here, so they
//! drive the same fault rather than two copies drifting apart.

use super::shared_table;

/// The event a trigger that could not be removed is logged under.
const NOT_REMOVED: &str = "test_refusal_not_removed";

/// One installed refusal: its trigger and function, dropped with the guard.
#[derive(Debug)]
#[must_use = "the trigger is removed when the guard drops, so bind it for the fault's life"]
pub struct Refusal {
    url: String,
    name: String,
    table: &'static str,
}

impl Refusal {
    /// Applies the fixture's static trigger effect to updates satisfying `when`.
    ///
    /// `kind` and `fleet` name the trigger, so two faults on one fleet never
    /// collide. Both, and `when`, come from the fixture's own minted IDs and
    /// constant SQL, as does `effect`, which is what makes interpolating them
    /// safe.
    ///
    /// # Errors
    /// The lane owner cannot connect or install the trigger; a suite fails
    /// its test on that rather than meeting a fault it never asked for.
    pub async fn install(
        url: &str,
        table: &'static str,
        kind: &str,
        fleet: &str,
        when: &str,
        effect: &'static str,
    ) -> sqlx::Result<Self> {
        let guard = Self {
            url: url.to_owned(),
            name: format!("afd_it_{kind}_{}", fleet.replace('-', "")),
            table,
        };
        let name = &guard.name;
        let install = [
            format!(
                "CREATE FUNCTION public.{name}() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN {effect}; END $$"
            ),
            format!(
                "CREATE TRIGGER {name} BEFORE UPDATE ON {table} FOR EACH ROW \
                 WHEN ({when}) EXECUTE FUNCTION public.{name}()"
            ),
        ];
        shared_table::change(url, &install).await?;
        Ok(guard)
    }
}

impl Drop for Refusal {
    fn drop(&mut self) {
        // A thread with a runtime of its own: a drop cannot await, and
        // blocking the test's runtime on its own connection would hang a
        // current-thread test.
        let (url, name, table) = (self.url.clone(), self.name.clone(), self.table);
        match std::thread::spawn(move || remove(&url, &name, table)).join() {
            Ok(Ok(())) => {}
            Ok(Err(cause)) => {
                tracing::warn!(event = NOT_REMOVED, trigger = %self.name, error = %cause);
            }
            Err(_panicked) => tracing::warn!(event = NOT_REMOVED, trigger = %self.name),
        }
    }
}

/// Drops the trigger `name` on `table` and its function.
fn remove(url: &str, name: &str, table: &str) -> sqlx::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let lift = [
        format!("DROP TRIGGER IF EXISTS {name} ON {table}"),
        format!("DROP FUNCTION IF EXISTS public.{name}()"),
    ];
    runtime.block_on(shared_table::change(url, &lift))
}

#[cfg(test)]
mod tests {
    use af_core::test_util::trace::Capture;

    use super::{NOT_REMOVED, Refusal};

    /// A guard whose lane went away before it dropped cannot remove its
    /// trigger; it says which trigger stayed rather than panicking mid-unwind.
    #[test]
    fn a_trigger_that_cannot_be_removed_is_named_in_a_line() {
        let capture = Capture::install();

        drop(Refusal {
            url: "postgres://owner:secret@127.0.0.1:1/agentsfleet".to_owned(),
            name: "afd_it_fixture_unremovable".to_owned(),
            table: "fleet.fleets",
        });

        let line = capture.only(NOT_REMOVED);
        assert_eq!(line.field("trigger"), Some("afd_it_fixture_unremovable"));
        assert!(line.field("error").is_some_and(|error| !error.is_empty()));
    }
}
