ALTER TABLE identity.workspaces ADD COLUMN default_http_egress TEXT;

ALTER TABLE fleet.fleets
    ADD COLUMN output_provider TEXT,
    ADD COLUMN output_address TEXT,
    ADD COLUMN output_mode TEXT;
