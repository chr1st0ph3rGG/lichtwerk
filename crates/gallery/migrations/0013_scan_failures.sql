-- Scans retry database errors while the database is briefly unavailable, but
-- stop after a bounded number of failed attempts instead of looping forever.
ALTER TABLE scans ADD COLUMN failures integer NOT NULL DEFAULT 0;
