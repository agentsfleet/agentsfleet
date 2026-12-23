# afd_api

HTTP service assembly and route-level integration tests.

Run `cargo test -p afd_api --features openapi,test-util --test tenant_plane -- generated_file_` from `rustd` against a migrated test database. The tests drive the actual routes with a local S3 test server that handles single PUTs, multipart sessions and range GETs and check fencing, replay, access scope, ranges, cancellation and retirement.
