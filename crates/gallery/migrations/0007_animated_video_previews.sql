ALTER TABLE previews DROP CONSTRAINT previews_variant_check;
ALTER TABLE previews ADD CONSTRAINT previews_variant_check
    CHECK (variant IN ('grid', 'large', 'animated'));
