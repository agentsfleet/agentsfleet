SELECT EXISTS (
    SELECT 1 FROM loops.runs r JOIN loops.active_turns a ON a.id=r.turn_id AND a.run_fence=r.fencing_token
    WHERE r.id=$1 AND r.runner_id=$2 AND r.fencing_token=$3 AND r.settled_at IS NULL
        AND r.cancel_requested_at IS NULL
)
