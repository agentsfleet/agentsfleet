# afd_db

PostgreSQL schema, migrations and connection pools.

[Generated file reservations](schema/20261223090000_fleet_artifacts.sql) bind a turn to its winning fence. Each [block](schema/20261223132500_fleet_artifact_blocks.sql) owns an immutable object ID.

PostgreSQL 19 returns the existing block on a matching retry without an UPDATE grant.

Deleting a reservation cascades through its blocks and queues object removal. Keep [migration order](src/migration.rs) and the [data model](../../../../docs/architecture/data_model.html) in sync.
