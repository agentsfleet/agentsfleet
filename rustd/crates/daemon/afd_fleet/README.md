# afd_fleet

Fleet runs, turn settlement and storage.

[Report settlement](src/run/report/mod.rs) reserves file metadata in one database call. The [transfer handler](src/upload/artifact/mod.rs) checks the runner and committed fence.

[Storage](src/upload/artifact/blocks.rs) verifies immutable blocks, advances the cursor and checks the complete digest. It releases database connections before bucket calls.
