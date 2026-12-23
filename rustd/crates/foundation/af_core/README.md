# af_core

Shared domain types, identifiers and timing.

[Turn retention](src/timing/mod.rs) bounds how long the supervisor keeps an unfinished snapshot and how long the daemon accepts new blocks. A ready download follows its parent turn.
