# afd_api_runner

Runner-facing HTTP handlers.

[File transfers](src/handler/runner/artifact.rs) take an authenticated runner and run ID. A newline separates the JSON transfer header from raw block bytes.

Probe and interrupt carry no bytes. The fleet store checks the winning report and returns its durable cursor.
