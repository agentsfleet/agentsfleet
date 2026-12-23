UPDATE fleet.artifacts SET interrupted_at=now(), updated_at=now()
WHERE id=$1 AND cancelled_at IS NULL AND stored_at IS NULL AND received_bytes=$2
