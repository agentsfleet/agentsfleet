-- Whether the turn's run already asked for access: a grant card carries the turn, whether
-- still awaiting a person or already resolved by the workspace's connection, so settling
-- `waiting` does not raise a second question card for the same turn.
--
-- $1 fleet · $2 turn · $3 the grant card's gate type
SELECT EXISTS (
    SELECT 1 FROM fleet.approval_gates g
     WHERE g.fleet_id = $1 AND g.turn_id = $2 AND g.gate_type = $3
)
