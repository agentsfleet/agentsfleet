# afr_supervisor

Run lifecycle and background delivery.

[Capture](src/run_loop/delivery/mod.rs) checks the producing tool and seals private snapshots while the guest is available. The [worker](src/run_loop/delivery/worker.rs) scans the same directory after restart. It checks the saved offset before resuming, so a lost response never requires reading a newer guest file.

The guest read size is independent of the R2 part size. The worker reads directly into the retryable HTTP request and resumes at the offset the daemon confirms.

The [report encoder](src/report/sources.rs) checks files and citations against the same wire limit. An oversized manifest cannot prevent a reply from settling.

Run `cargo test -p afr_supervisor --lib -- generated_file_` from `rustd` to exercise a stalled store, a second chat, restart and retries.
