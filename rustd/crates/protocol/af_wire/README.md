# af_wire

Types shared by the daemon and runner.

[File delivery](src/artifact.rs) separates the completion manifest from block requests and progress replies. A manifest records a producer, a reference, a stable slot, length and digest.

A probe returns the next byte to send. Only appends carry bytes. Ship matching protocol versions together.
