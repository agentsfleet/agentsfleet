# af_wire

Types shared by the daemon and runner.

[File delivery](src/artifact.rs) separates the completion manifest from part requests and progress replies. A manifest records a producer, a reference, a stable slot, length and digest.

A probe returns the next byte to send. Only appends carry bytes. Parts use the 8 MiB checkpoint width, growing only to stay within 10,000 native parts. Each part plus its header must fit a runner frame. Ship matching protocol versions together.
