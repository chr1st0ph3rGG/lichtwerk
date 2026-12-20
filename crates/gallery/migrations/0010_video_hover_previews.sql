DELETE FROM previews WHERE variant = 'animated';

ALTER TABLE previews DROP CONSTRAINT previews_variant_check;
ALTER TABLE previews ADD CONSTRAINT previews_variant_check
    CHECK (variant IN ('grid', 'large', 'video-start', 'video-middle', 'video-end'));
