-- Unrelated application tables must not be discovered as capture collections during upgrade (#712).
CREATE SCHEMA capture_upgrade_decoys;
DO $$ DECLARE n text; suffix text;
BEGIN
  FOREACH n IN ARRAY ARRAY['no_checkpoint','missing_companions','wrong_fk'] LOOP
    EXECUTE format('CREATE TABLE capture_upgrade_decoys.%I(recording_id text PRIMARY KEY%s)', n,
      CASE WHEN n='no_checkpoint' THEN '' ELSE ',checkpoint jsonb' END);
    EXECUTE format('CREATE TABLE capture_upgrade_decoys.%I(%I text REFERENCES capture_upgrade_decoys.%I(recording_id))',
      n||'_chunks', CASE WHEN n='wrong_fk' THEN 'other_id' ELSE 'recording_id' END, n);
    EXECUTE format('CREATE TABLE capture_upgrade_decoys.%I(x int)',n||'_captures');
    IF n <> 'missing_companions' THEN
      FOREACH suffix IN ARRAY ARRAY['_capture_series','_capture_setups','_cap_indicators','_acq','_acq_channels','_segments'] LOOP
        EXECUTE format('CREATE TABLE capture_upgrade_decoys.%I(x int)',n||suffix);
      END LOOP;
    END IF;
  END LOOP;
END $$;
