# afd_db

PostgreSQL schema, migrations and connection pools.

Each [generated file](schema/20261223090000_fleet_artifacts.sql) belongs to a winning turn and has one private object key. Its row tracks the acknowledged byte offset, active multipart ID and ordered R2 receipts. Publication clears the ID and receipts. SHA-256 digests remain for replay and range checks.

Cancellation, expiry and deletion enqueue cleanup in [checkpoint_purges](schema/20261122090400_runner_checkpoint_purges.sql). Only unfinished multipart uploads require an abort ID. The queue survives deletion of the turn.

Keep [migration order](src/migration.rs) and the [data model](../../../../docs/architecture/data_model.html) in sync. These pre-release schema files change in place. Recreate an existing dev database with the revised schema before deploying the matching daemon and runner.
