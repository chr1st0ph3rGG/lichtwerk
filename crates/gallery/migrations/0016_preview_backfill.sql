-- Bounded progress of the worker pass that queues missing grid thumbnails.
CREATE TABLE preview_backfill (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    cursor bigint NOT NULL DEFAULT 0,
    complete boolean NOT NULL DEFAULT false
);
INSERT INTO preview_backfill DEFAULT VALUES;
