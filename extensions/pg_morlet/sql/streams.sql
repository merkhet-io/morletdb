-- Exact envelope search screening (morlet_core::envelope_screen): a parallel aggregate that bounds each
-- stored window's distance to a query envelope in float32 and keeps every window that could be among the
-- m nearest, as a JSON array of [recording_id, start_sample]. Used by morlet_envelope_ranked.
CREATE AGGREGATE public.morlet_envelope_screen(bytea,text,bigint,bytea,integer,integer,bigint) (
  SFUNC = public.morlet_envelope_screen_step, STYPE = internal,
  COMBINEFUNC = public.morlet_envelope_screen_combine,
  SERIALFUNC = public.morlet_envelope_screen_serial, DESERIALFUNC = public.morlet_envelope_screen_deserial,
  FINALFUNC = public.morlet_envelope_screen_final, FINALFUNC_MODIFY = READ_WRITE, PARALLEL = SAFE);

-- Interval statistics over encoded chunks, per bucket of the interval (morlet_core::intervalstats): each
-- chunk's part is accumulated alone, or taken from its stored summary when the chunk lies inside the
-- interval, and merged in start order (call with ORDER BY start_sample). Used by morlet_interval_stats
-- and morlet_interval_overview.
CREATE AGGREGATE public.morlet_interval_stats_agg(bytea,bytea,bigint,integer,bigint,bigint,integer) (
  SFUNC = public.morlet_interval_stats_step, STYPE = internal,
  FINALFUNC = public.morlet_interval_stats_final, FINALFUNC_MODIFY = READ_WRITE);

-- Exact merge of chunk summaries (version 1) and roll-ups (version 2) into one roll-up (morlet_core::exactstats,
-- #219). The result does not depend on the order of rows. Used by morlet_build_rollups.
CREATE AGGREGATE public.morlet_rollup_agg(bytea) (
  SFUNC = public.morlet_rollup_step, STYPE = bytea, PARALLEL = SAFE);

-- These tables are caller-owned. All functions use invoker privileges. New collections store a summary of every
-- chunk (SQL 0.3.5; morlet_enable_chunk_summaries adds them to older collections): interval statistics and
-- overviews then read summaries instead of decoding, for about 2% of ingestion speed and 1% of storage.
CREATE FUNCTION public.morlet_create_stream_collection(schema_name text,collection_name text)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF octet_length(collection_name)>46 OR collection_name='' THEN
    RAISE EXCEPTION 'stream collection name must contain 1..46 bytes';
  END IF;
  EXECUTE format('CREATE TABLE %I.%I (
    recording_id text PRIMARY KEY, sample_rate_hz float8 NOT NULL,
    channel text NOT NULL, unit text NOT NULL,
    metadata jsonb NOT NULL CHECK(jsonb_typeof(metadata)=''object''),
    checkpoint jsonb NOT NULL,
    sample_quantum float8 NOT NULL DEFAULT 1 CHECK(sample_quantum>0 AND sample_quantum<''Infinity''),
    end_sample bigint GENERATED ALWAYS AS ((checkpoint->>''end'')::bigint) STORED)',schema_name,collection_name);
  EXECUTE format('CREATE TABLE %I.%I (
    recording_id text NOT NULL REFERENCES %I.%I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 32768),
    encoded bytea COMPRESSION pglz NOT NULL CHECK(public.morlet_valid_encoded_chunk(encoded,sample_count)),
    summary bytea COMPRESSION pglz CHECK(summary IS NULL OR (octet_length(summary)=66 AND get_byte(summary,0)=1)),
    PRIMARY KEY(recording_id,start_sample))',schema_name,collection_name||'_chunks',schema_name,collection_name);
  EXECUTE format('CREATE TABLE %I.%I (
    recording_id text NOT NULL REFERENCES %I.%I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL CHECK(start_sample>=0),features float8[] COMPRESSION pglz NOT NULL,
    PRIMARY KEY(recording_id,start_sample))',schema_name,collection_name||'_segments',schema_name,collection_name);
  RETURN format('%I.%I',schema_name,collection_name)::regclass;
END $$;

-- A recording's end, the checkpoint's "end", is also a stored generated column, end_sample (SQL 0.3.21, #698): the
-- checkpoint carries the extractor's carry-over buffer, so reading one key of it detoasts a few kB per recording,
-- which dominated functions that scan a collection. The column cannot drift from the checkpoint. The extension update
-- adds it to every existing collection; this function adds it to one created or restored without it (it rewrites
-- the table). Returns false when the column is already there.
CREATE FUNCTION public.morlet_add_recording_end(collection regclass)
RETURNS boolean LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=collection AND attname='checkpoint' AND NOT attisdropped) THEN
    RAISE EXCEPTION '% is not a stream collection',collection;
  END IF;
  IF EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=collection AND attname='end_sample' AND NOT attisdropped) THEN
    IF NOT public.morlet_recording_end_valid(collection) THEN
      RAISE EXCEPTION '% has an end_sample column that is not the generated recording end',collection;
    END IF;
    RETURN false;
  END IF;
  EXECUTE format('ALTER TABLE %s ADD COLUMN end_sample bigint GENERATED ALWAYS AS ((checkpoint->>''end'')::bigint) STORED',
    collection);
  RETURN true;
END $$;

-- Whether the collection's end_sample is exactly the generated recording end: a stored generated bigint column with
-- this expression (any other column of that name is never read in its place).
CREATE FUNCTION public.morlet_recording_end_valid(collection regclass)
RETURNS boolean LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT EXISTS(SELECT 1 FROM pg_attribute a JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
    WHERE a.attrelid=collection AND a.attname='end_sample' AND NOT a.attisdropped AND a.attgenerated='s'
      AND a.atttypid='bigint'::regtype AND pg_get_expr(d.adbin,d.adrelid)='((checkpoint ->> ''end''::text))::bigint')
$$;

-- The SQL expression of a recording's end for queries that scan a collection: the generated column when the
-- collection has it and the caller may read it, else the checkpoint (same value, slower). alias is '' or a table
-- alias with its dot.
CREATE FUNCTION public.morlet_recording_end_sql(collection regclass,alias text)
RETURNS text LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT CASE WHEN public.morlet_recording_end_valid(collection)
      AND has_column_privilege(collection,'end_sample','SELECT')
    THEN alias||'end_sample' ELSE format('(%scheckpoint->>''end'')::bigint',alias) END
$$;

-- TOAST compression of the stored samples and everything derived from them is pinned to pglz (#280).
-- PostgreSQL 19 changes default_toast_compression to lz4; without a pin, storage on 19 would differ from
-- 17 and 18 and from every published figure, which were measured with pglz. Tables created by this
-- extension's functions name pglz in their column definitions; this function pins the columns of a
-- collection created before that (the extension update calls it for every existing collection) and of
-- legacy collections (morlet_create_collection). Catalog only: stored values are not rewritten and
-- read back unchanged. Returns the number of columns it changed; 0 when everything was already pinned.
CREATE FUNCTION public.morlet_pin_toast_compression(collection regclass)
RETURNS integer LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; col record; changed integer:=0;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace
    WHERE cl.oid=collection;
  FOR col IN SELECT a.attrelid::regclass AS rel,a.attname
    FROM (VALUES ('','samples'),('_chunks','encoded'),('_chunks','samples'),('_chunks','summary'),
                 ('_segments','features'),('_envelopes','envelope'),('_rollups','summary'),
                 ('_ctx_values','vals'),('_kept_summaries','summary')) v(suffix,attname)
    JOIN pg_class t ON t.relname=c||v.suffix AND t.relnamespace=(SELECT oid FROM pg_namespace WHERE nspname=s)
    JOIN pg_attribute a ON a.attrelid=t.oid AND a.attname=v.attname AND NOT a.attisdropped
    WHERE a.attcompression<>'p' AND a.atttypid IN ('bytea'::regtype,'float8[]'::regtype)
    ORDER BY 1,2
  LOOP
    EXECUTE format('ALTER TABLE %s ALTER COLUMN %I SET COMPRESSION pglz',col.rel,col.attname);
    changed:=changed+1;
  END LOOP;
  RETURN changed;
END $$;

-- Collections created before encoded storage keep float8[] chunks; the
-- expressions let every reader handle both layouts with one query text.
CREATE FUNCTION public.morlet_stream_relations(collection regclass)
RETURNS TABLE(chunks regclass,segments regclass,encoded boolean,samples_expr text,count_expr text,
  summarized boolean)
-- PL/pgSQL so the catalog query plan is cached per session; a SQL function with a
-- SET clause cannot be inlined and was re-planned on every call (~0.8 ms).
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  RETURN QUERY SELECT r.chunks,r.segments,e.encoded,
    CASE WHEN e.encoded THEN 'public.morlet_decode_chunk(c.encoded)' ELSE 'c.samples' END,
    CASE WHEN e.encoded THEN 'c.sample_count' ELSE 'cardinality(c.samples)' END,e.summarized
  FROM (SELECT format('%I.%I',n.nspname,c.relname||'_chunks')::regclass AS chunks,
      format('%I.%I',n.nspname,c.relname||'_segments')::regclass AS segments
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection) r
  CROSS JOIN LATERAL (SELECT coalesce(bool_or(a.attname='encoded'),false) AS encoded,
      coalesce(bool_or(a.attname='summary'),false) AS summarized
    FROM pg_attribute a WHERE a.attrelid=r.chunks AND a.attname IN ('encoded','summary') AND NOT a.attisdropped) e;
END $$;

CREATE FUNCTION public.morlet_start_recording(collection regclass,recording_id text,
  sample_rate_hz float8,channel text,unit text,metadata jsonb DEFAULT '{}'::jsonb,
  window_size integer DEFAULT 512,stride integer DEFAULT 256,normalization text DEFAULT 'zscore',
  extractor text DEFAULT 'morlet-energy-v1',sample_quantum float8 DEFAULT 1)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE initial jsonb; relations record;
BEGIN
  -- The checkpoint records the explicitly selected representation version.
  initial:=public.morlet_chunk_checkpoint(sample_rate_hz,window_size,stride,normalization,extractor);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF relations.encoded THEN
    EXECUTE format('INSERT INTO %s(recording_id,sample_rate_hz,channel,unit,metadata,checkpoint,sample_quantum) VALUES ($1,$2,$3,$4,$5,$6,$7)',collection)
      USING recording_id,sample_rate_hz,channel,unit,metadata,initial,sample_quantum;
  ELSIF sample_quantum<>1 THEN
    RAISE EXCEPTION 'sample_quantum requires a collection with encoded chunk storage';
  ELSE
    EXECUTE format('INSERT INTO %s(recording_id,sample_rate_hz,channel,unit,metadata,checkpoint) VALUES ($1,$2,$3,$4,$5,$6)',collection)
      USING recording_id,sample_rate_hz,channel,unit,metadata,initial;
  END IF;
END $$;

-- Ingest hold (#287): while this one-row table has its row, appends that would store new samples fail with SQLSTATE
-- 53100 (disk_full) and the reason; identical replays still succeed. The steward sets it when the disk reserve is
-- reached and releases it when space is free again, so PostgreSQL itself never runs out of disk. COPY or INSERT
-- straight into chunk tables bypasses it.
CREATE TABLE public.morlet_ingest_hold(id integer PRIMARY KEY DEFAULT 1 CHECK(id=1),
  reason text NOT NULL CHECK(reason<>''),set_by text NOT NULL DEFAULT current_user,
  since timestamptz NOT NULL DEFAULT now());
GRANT SELECT ON public.morlet_ingest_hold TO PUBLIC;

CREATE FUNCTION public.morlet_check_ingest_hold()
RETURNS void LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE h record;
BEGIN
  SELECT reason,since INTO h FROM public.morlet_ingest_hold WHERE id=1;
  IF h.reason IS NOT NULL THEN
    RAISE EXCEPTION 'new samples are refused since %: %',h.since,h.reason USING ERRCODE='53100',
      HINT='Free disk space; the steward releases the hold, or a privileged role calls morlet_release_ingest_hold().';
  END IF;
END $$;

-- Sets the hold (true) or updates its reason (false). Needs INSERT and UPDATE on morlet_ingest_hold.
CREATE FUNCTION public.morlet_set_ingest_hold(reason text)
RETURNS boolean LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE fresh boolean;
BEGIN
  INSERT INTO public.morlet_ingest_hold(id,reason) VALUES (1,reason)
    ON CONFLICT (id) DO UPDATE SET reason=EXCLUDED.reason RETURNING (xmax=0) INTO fresh;
  RETURN fresh;
END $$;

-- Releases the hold; returns whether one was set. Needs DELETE on morlet_ingest_hold.
CREATE FUNCTION public.morlet_release_ingest_hold()
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE n integer;
BEGIN
  DELETE FROM public.morlet_ingest_hold WHERE id=1;
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n>0;
END $$;

CREATE FUNCTION public.morlet_append_chunk(collection regclass,recording_id text,start_sample bigint,samples float8[])
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE state jsonb; quantum float8:=1; previous float8[]; result jsonb; relations record; updated_rows bigint;
BEGIN
  IF array_ndims(samples) IS DISTINCT FROM 1 OR array_lower(samples,1) IS DISTINCT FROM 1 THEN
    RAISE EXCEPTION 'chunk must be a one-dimensional array starting at 1';
  END IF;
  PERFORM public.morlet_valid_chunk(samples);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  -- Serializes concurrent appenders of the same recording, under READ COMMITTED.
  IF relations.encoded THEN
    EXECUTE format('SELECT checkpoint,sample_quantum FROM %s WHERE recording_id=$1 FOR UPDATE',collection)
      INTO state,quantum USING recording_id;
  ELSE
    EXECUTE format('SELECT checkpoint FROM %s WHERE recording_id=$1 FOR UPDATE',collection) INTO state USING recording_id;
  END IF;
  IF state IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  EXECUTE format('SELECT %s FROM %s c WHERE c.recording_id=$1 AND c.start_sample=$2',relations.samples_expr,relations.chunks)
    INTO previous USING recording_id,start_sample;
  IF previous IS NOT NULL THEN
    -- Bit for bit: array equality treats +0 and -0 as equal.
    IF public.morlet_float8_le_bytes(previous) IS DISTINCT FROM public.morlet_float8_le_bytes(samples) THEN
      RAISE EXCEPTION 'conflicting replay at chunk offset';
    END IF;
    RETURN (state->>'end')::bigint;
  END IF;
  PERFORM public.morlet_check_ingest_hold();   -- an identical replay (above) stores nothing and stays allowed
  result:=public.morlet_chunk_step(state,start_sample,samples);
  IF relations.summarized THEN
    -- With chunk summaries enabled, each chunk is stored with its summary.
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded,summary)
      VALUES ($1,$2,$3,public.morlet_encode_chunk($4,$5),public.morlet_chunk_summary($4))',relations.chunks)
      USING recording_id,start_sample,cardinality(samples),samples,quantum;
  ELSIF relations.encoded THEN
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded) VALUES ($1,$2,$3,public.morlet_encode_chunk($4,$5))',relations.chunks)
      USING recording_id,start_sample,cardinality(samples),samples,quantum;
  ELSE
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,samples) VALUES ($1,$2,$3)',relations.chunks)
      USING recording_id,start_sample,samples;
  END IF;
  EXECUTE format('INSERT INTO %s(recording_id,start_sample,features)
    SELECT $1,(s->>''start_sample'')::bigint,ARRAY(SELECT jsonb_array_elements_text(s->''features'')::float8)
    FROM jsonb_array_elements($2->''segments'') s',relations.segments) USING recording_id,result;
  EXECUTE format('UPDATE %s SET checkpoint=$2 WHERE recording_id=$1',collection)
    USING recording_id,result->'checkpoint';
  GET DIAGNOSTICS updated_rows = ROW_COUNT;
  IF updated_rows<>1 THEN RAISE EXCEPTION 'checkpoint update was not permitted'; END IF;
  RETURN (result->'checkpoint'->>'end')::bigint;
END $$;

CREATE FUNCTION public.morlet_stream_status(collection regclass,recording_id text)
RETURNS TABLE(received_samples bigint,next_window_start bigint,indexed_segments bigint,extractor_version text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  RETURN QUERY EXECUTE format('SELECT (r.checkpoint->>''end'')::bigint,(r.checkpoint->>''next_start'')::bigint,
    (SELECT count(*) FROM %s s WHERE s.recording_id=r.recording_id),r.checkpoint->>''extractor_version''
    FROM %s r WHERE r.recording_id=$1',relations.segments,collection) USING recording_id;
END $$;

CREATE FUNCTION public.morlet_stream_candidates(collection regclass,query_samples float8[],query_rate_hz float8,
  query_channel text,query_unit text,metadata_filter jsonb DEFAULT '{}'::jsonb,
  normalization text DEFAULT 'zscore',max_candidates integer DEFAULT 4096,
  extractor text DEFAULT 'morlet-energy-v1')
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,extractor_version text,metadata jsonb)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; query_features float8[]; width integer; candidates bigint; incompatible boolean;
BEGIN
  IF array_ndims(query_samples) IS DISTINCT FROM 1 OR array_lower(query_samples,1) IS DISTINCT FROM 1 THEN
    RAISE EXCEPTION 'query must be a one-dimensional array starting at 1';
  END IF;
  IF max_candidates NOT BETWEEN 1 AND 1000000 THEN
    RAISE EXCEPTION 'candidate budget must be 1..1000000';
  END IF;
  width:=cardinality(query_samples);
  IF width NOT BETWEEN 512 AND 4096 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid query size or metadata filter';
  END IF;
  query_features:=public.morlet_features(public.morlet_normalize(query_samples,normalization),query_rate_hz,extractor);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  -- Materialize compatibility once per visible recording. The checkpoint tail
  -- may be TOASTed; decoding it for every joined segment dominates small scans.
  EXECUTE format('WITH eligible AS MATERIALIZED (
    SELECT r.recording_id,((r.checkpoint->>''window'')::integer IS DISTINCT FROM $1
      OR r.checkpoint->>''normalization'' IS DISTINCT FROM $2
      OR r.checkpoint->>''extractor_version'' IS DISTINCT FROM $7) AS invalid
    FROM %2$s r WHERE r.sample_rate_hz=$3 AND r.channel=$4 AND r.unit=$5 AND r.metadata @> $6
      AND EXISTS(SELECT 1 FROM %1$s s WHERE s.recording_id=r.recording_id))
    SELECT coalesce(sum((SELECT count(*) FROM %1$s s WHERE s.recording_id=e.recording_id)),0)::bigint,
      coalesce(bool_or(e.invalid),false) FROM eligible e',relations.segments,collection)
    INTO candidates,incompatible USING width,normalization,query_rate_hz,query_channel,query_unit,metadata_filter,extractor;
  IF incompatible THEN RAISE EXCEPTION 'incompatible stream representation'; END IF;
  IF candidates>max_candidates THEN
    RAISE EXCEPTION 'stream search exceeds % segments; narrow the metadata filter',max_candidates;
  END IF;
  RETURN QUERY EXECUTE format('SELECT s.recording_id,s.start_sample,s.start_sample+$1,
    public.morlet_feature_vector_distance(s.features,$2) AS distance,$7,r.metadata
    FROM %s s JOIN %s r USING(recording_id)
    WHERE r.sample_rate_hz=$3 AND r.channel=$4 AND r.unit=$5 AND r.metadata @> $6
    ORDER BY distance,s.recording_id,s.start_sample',relations.segments,collection)
    USING width,query_features,query_rate_hz,query_channel,query_unit,metadata_filter,extractor;
END $$;

-- Compatibility entry point delegates all eligibility/scoring to one path.
CREATE FUNCTION public.morlet_search_streams(collection regclass,query_samples float8[],query_rate_hz float8,
  query_channel text,query_unit text,metadata_filter jsonb DEFAULT '{}'::jsonb,
  normalization text DEFAULT 'zscore',top_k integer DEFAULT 10,max_candidates integer DEFAULT 4096,
  extractor text DEFAULT 'morlet-energy-v1')
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,extractor_version text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF top_k NOT BETWEEN 1 AND 100 THEN RAISE EXCEPTION 'invalid top_k'; END IF;
  RETURN QUERY SELECT h.recording_id,h.start_sample,h.end_sample,h.distance,h.extractor_version
    FROM public.morlet_stream_candidates(collection,query_samples,query_rate_hz,query_channel,
      query_unit,metadata_filter,normalization,max_candidates,extractor) h
    ORDER BY h.distance,h.recording_id,h.start_sample LIMIT top_k;
END $$;

-- Idempotent recording creation for resumable importers. Existing acquisition
-- metadata/specification must match; checkpoint progress is deliberately ignored.
CREATE FUNCTION public.morlet_ensure_recording(collection regclass,recording_id text,
  sample_rate_hz float8,channel text,unit text,metadata jsonb DEFAULT '{}'::jsonb,
  window_size integer DEFAULT 512,stride integer DEFAULT 256,normalization text DEFAULT 'zscore',
  extractor text DEFAULT 'morlet-energy-v1',sample_quantum float8 DEFAULT 1)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE initial jsonb; existing record; relations record;
BEGIN
  initial:=public.morlet_chunk_checkpoint(sample_rate_hz,window_size,stride,normalization,extractor);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF relations.encoded THEN
    EXECUTE format('INSERT INTO %s(recording_id,sample_rate_hz,channel,unit,metadata,checkpoint,sample_quantum)
      VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(recording_id) DO NOTHING',collection)
      USING recording_id,sample_rate_hz,channel,unit,metadata,initial,sample_quantum;
    EXECUTE format('SELECT sample_rate_hz,channel,unit,metadata,checkpoint,sample_quantum FROM %s WHERE recording_id=$1 FOR UPDATE',collection)
      INTO existing USING recording_id;
  ELSIF sample_quantum<>1 THEN
    RAISE EXCEPTION 'sample_quantum requires a collection with encoded chunk storage';
  ELSE
    EXECUTE format('INSERT INTO %s(recording_id,sample_rate_hz,channel,unit,metadata,checkpoint)
      VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT(recording_id) DO NOTHING',collection)
      USING recording_id,sample_rate_hz,channel,unit,metadata,initial;
    EXECUTE format('SELECT sample_rate_hz,channel,unit,metadata,checkpoint,1::float8 AS sample_quantum FROM %s WHERE recording_id=$1 FOR UPDATE',collection)
      INTO existing USING recording_id;
  END IF;
  IF existing.checkpoint IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  IF existing.sample_rate_hz IS DISTINCT FROM sample_rate_hz OR existing.channel IS DISTINCT FROM channel
    OR existing.unit IS DISTINCT FROM unit OR existing.metadata IS DISTINCT FROM metadata
    OR existing.checkpoint->>'extractor_version' IS DISTINCT FROM initial->>'extractor_version'
    OR (existing.checkpoint->>'window')::integer IS DISTINCT FROM window_size
    OR (existing.checkpoint->>'stride')::integer IS DISTINCT FROM stride
    OR existing.checkpoint->>'normalization' IS DISTINCT FROM normalization
    OR existing.sample_quantum IS DISTINCT FROM sample_quantum THEN
    RAISE EXCEPTION 'recording metadata or extraction specification conflicts with import';
  END IF;
END $$;

CREATE TYPE public.morlet_input_chunk AS (start_sample bigint,samples float8[]);

-- One recording per batch keeps lock ordering explicit. Every element reuses the
-- validated durable append path; a later error rolls back the entire statement.
-- Lossless chunk shipping (#420), source side: a recording's stored chunks from from_sample on, as their encoded
-- bytes, in order, at most max_chunks (1..1000). Encoded collections only; privileges and row security apply.
CREATE FUNCTION public.morlet_encoded_chunks(collection regclass,recording_id text,from_sample bigint DEFAULT 0,
  max_chunks integer DEFAULT 64)
RETURNS TABLE(start_sample bigint,sample_count integer,encoded bytea)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record;
BEGIN
  IF max_chunks NOT BETWEEN 1 AND 1000 OR from_sample<0 THEN
    RAISE EXCEPTION 'max_chunks must be 1..1000 and from_sample nonnegative';
  END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'chunk shipping needs a collection with encoded chunks'; END IF;
  RETURN QUERY EXECUTE format('SELECT c.start_sample,c.sample_count,c.encoded FROM %s c WHERE c.recording_id=$1
    AND c.start_sample>=$2 ORDER BY c.start_sample LIMIT $3',relations.chunks) USING recording_id,from_sample,max_chunks;
END $$;

-- Lossless chunk shipping (#420), target side: appends a chunk that another MorletDB encoded, keeping its bytes.
-- The chunk is decoded, and the samples go through the same steps as morlet_append_chunk (offset at the checkpoint,
-- an identical replay is a no-op, different samples at a stored offset are refused, the ingest hold, the stream
-- checkpoint, the chunk summary); the stored bytes are the given ones, which the chunk table's CHECK verifies by
-- decoding them. Returns the recording's new end.
CREATE FUNCTION public.morlet_append_encoded_chunk(collection regclass,recording_id text,start_sample bigint,
  encoded bytea)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE state jsonb; samples float8[]; previous float8[]; result jsonb; relations record; updated_rows bigint;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'chunk shipping needs a collection with encoded chunks'; END IF;
  samples:=public.morlet_decode_chunk(encoded);
  PERFORM public.morlet_valid_chunk(samples);
  EXECUTE format('SELECT checkpoint FROM %s WHERE recording_id=$1 FOR UPDATE',collection) INTO state USING recording_id;
  IF state IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  EXECUTE format('SELECT %s FROM %s c WHERE c.recording_id=$1 AND c.start_sample=$2',relations.samples_expr,relations.chunks)
    INTO previous USING recording_id,start_sample;
  IF previous IS NOT NULL THEN
    IF public.morlet_float8_le_bytes(previous) IS DISTINCT FROM public.morlet_float8_le_bytes(samples) THEN
      RAISE EXCEPTION 'conflicting replay at chunk offset';
    END IF;
    RETURN (state->>'end')::bigint;
  END IF;
  PERFORM public.morlet_check_ingest_hold();
  result:=public.morlet_chunk_step(state,start_sample,samples);
  IF relations.summarized THEN
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded,summary) VALUES ($1,$2,$3,$4,
      public.morlet_chunk_summary($5))',relations.chunks)
      USING recording_id,start_sample,cardinality(samples),encoded,samples;
  ELSE
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded) VALUES ($1,$2,$3,$4)',relations.chunks)
      USING recording_id,start_sample,cardinality(samples),encoded;
  END IF;
  EXECUTE format('INSERT INTO %s(recording_id,start_sample,features)
    SELECT $1,(s->>''start_sample'')::bigint,ARRAY(SELECT jsonb_array_elements_text(s->''features'')::float8)
    FROM jsonb_array_elements($2->''segments'') s',relations.segments) USING recording_id,result;
  EXECUTE format('UPDATE %s SET checkpoint=$2 WHERE recording_id=$1',collection)
    USING recording_id,result->'checkpoint';
  GET DIAGNOSTICS updated_rows = ROW_COUNT;
  IF updated_rows<>1 THEN RAISE EXCEPTION 'checkpoint update was not permitted'; END IF;
  RETURN (result->'checkpoint'->>'end')::bigint;
END $$;

CREATE FUNCTION public.morlet_append_chunks(collection regclass,recording_id text,inputs public.morlet_input_chunk[])
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE item public.morlet_input_chunk; sample_count bigint:=0; received bigint;
BEGIN
  IF array_ndims(inputs) IS DISTINCT FROM 1 OR array_lower(inputs,1) IS DISTINCT FROM 1
    OR cardinality(inputs) NOT BETWEEN 1 AND 64 THEN
    RAISE EXCEPTION 'batch must contain 1..64 input chunks in a one-dimensional array';
  END IF;
  FOREACH item IN ARRAY inputs LOOP
    IF item.start_sample IS NULL OR item.samples IS NULL
      OR array_ndims(item.samples) IS DISTINCT FROM 1 OR array_lower(item.samples,1) IS DISTINCT FROM 1
      OR cardinality(item.samples) NOT BETWEEN 1 AND 32768 THEN
      RAISE EXCEPTION 'invalid batch chunk offset or sample array';
    END IF;
    sample_count:=sample_count+cardinality(item.samples);
  END LOOP;
  IF sample_count>262144 THEN RAISE EXCEPTION 'batch exceeds 262144 samples'; END IF;
  FOREACH item IN ARRAY inputs LOOP
    received:=public.morlet_append_chunk(collection,recording_id,item.start_sample,item.samples);
  END LOOP;
  RETURN received;
END $$;


-- Read a bounded half-open interval without exposing table internals. Both
-- parent and chunk privileges/RLS apply; missing or hidden chunks fail closed.
CREATE FUNCTION public.morlet_read_interval(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,samples float8[],
  sample_rate_hz float8,channel text,unit text,metadata jsonb,extractor_version text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; relations record; recovered float8[]; covered bigint;
BEGIN
  IF interval_start<0 OR interval_end<=interval_start OR interval_end-interval_start>32768 THEN
    RAISE EXCEPTION 'read interval must contain 1..32768 samples at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT r.sample_rate_hz,r.channel,r.unit,r.metadata,r.checkpoint FROM %s r WHERE r.recording_id=$1',collection)
    INTO source USING source_recording_id;
  IF source.checkpoint IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  IF interval_end>(source.checkpoint->>'end')::bigint THEN
    RAISE EXCEPTION 'source interval exceeds recording length';
  END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  -- Chunks hold at most 32768 samples, so the lower start bound is implied; it
  -- keeps reads late in long recordings to an index range instead of a prefix scan.
  -- Encoded chunks are decoded and sliced in one call; float8[] chunks go through SQL.
  IF relations.encoded THEN
    EXECUTE format('SELECT public.morlet_decode_interval(coalesce(array_agg(c.encoded ORDER BY c.start_sample),''{}''),
        coalesce(array_agg(c.start_sample ORDER BY c.start_sample),''{}''),$2,$3)
      FROM %1$s c WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample>$2-32768
        AND c.start_sample+c.sample_count>$2',relations.chunks)
      INTO recovered USING source_recording_id,interval_start,interval_end;
    covered:=coalesce(cardinality(recovered),0);
    IF covered<>interval_end-interval_start THEN
      PERFORM public.morlet_raise_incomplete(collection,source_recording_id,interval_start,interval_end);
    END IF;
    RETURN QUERY SELECT source_recording_id,interval_start,interval_end,recovered,
      source.sample_rate_hz,source.channel,source.unit,source.metadata,source.checkpoint->>'extractor_version';
    RETURN;
  END IF;
  EXECUTE format('SELECT array_agg(v.value ORDER BY c.start_sample,v.ordinality),count(*)
    FROM %1$s c CROSS JOIN LATERAL unnest((%2$s)[
      greatest(1,$2-c.start_sample+1)::integer:
      least((%3$s)::bigint,$3-c.start_sample)::integer
    ]) WITH ORDINALITY AS v(value,ordinality)
    WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample>$2-32768
      AND c.start_sample+(%3$s)>$2',relations.chunks,relations.samples_expr,relations.count_expr)
    INTO recovered,covered USING source_recording_id,interval_start,interval_end;
  IF covered<>interval_end-interval_start THEN
    PERFORM public.morlet_raise_incomplete(collection,source_recording_id,interval_start,interval_end);
  END IF;
  RETURN QUERY SELECT source_recording_id,interval_start,interval_end,recovered,
    source.sample_rate_hz,source.channel,source.unit,source.metadata,source.checkpoint->>'extractor_version';
END $$;

-- As morlet_append_chunk, with the samples as raw IEEE 754 float64 values, little-endian, 8 bytes each,
-- instead of a float8[]: a client sends the bytes of an array and the server skips per-element parsing.
-- The samples go through morlet_append_chunk unchanged: same checks, gaps, retries and conflicts.
CREATE FUNCTION public.morlet_append_chunk_raw(collection regclass,recording_id text,start_sample bigint,samples bytea)
RETURNS bigint LANGUAGE sql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT public.morlet_append_chunk(collection,recording_id,start_sample,public.morlet_float8_from_le_bytes(samples))
$$;

-- A run of consecutive chunks of one recording in one call (SQL 0.3.4, issue #233): raw little-endian
-- float64 samples cut into chunks of chunk_size samples, the last possibly shorter. Equivalent to calling
-- morlet_append_chunk_raw for each chunk in order: the same chunks, summaries, segments and checkpoint,
-- privileges and row security. A batch that starts at the recording's next sample offset is stored with
-- one statement per table; any other batch (a retry, an overlap, a gap, a float8[] collection or a
-- recording that is not visible) goes through morlet_append_chunk_raw chunk by chunk, which verifies
-- replays bit for bit and raises the same errors.
CREATE FUNCTION public.morlet_append_chunks_raw(collection regclass,recording_id text,start_sample bigint,
  samples bytea,chunk_size integer)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE state jsonb; quantum float8; relations record; b record; updated_rows bigint; total bigint; s integer:=0;
  received bigint;
BEGIN
  IF chunk_size NOT BETWEEN 1 AND 32768 THEN RAISE EXCEPTION 'chunk_size must be 1..32768'; END IF;
  total:=octet_length(samples);
  IF total=0 OR total%8<>0 THEN
    RAISE EXCEPTION 'raw samples must be a nonempty multiple of 8 bytes (little-endian float64)';
  END IF;
  total:=total/8;
  IF total>262144 THEN RAISE EXCEPTION 'batch exceeds 262144 samples'; END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF relations.encoded THEN
    -- Serializes concurrent appenders of the same recording, under READ COMMITTED.
    EXECUTE format('SELECT checkpoint,sample_quantum FROM %s WHERE recording_id=$1 FOR UPDATE',collection)
      INTO state,quantum USING recording_id;
  END IF;
  IF state IS NULL OR start_sample IS DISTINCT FROM (state->>'end')::bigint THEN
    WHILE s<total LOOP
      received:=public.morlet_append_chunk_raw(collection,recording_id,start_sample+s,
        substring(samples FROM 8*s+1 FOR 8*chunk_size));
      s:=s+chunk_size;
    END LOOP;
    RETURN received;
  END IF;
  PERFORM public.morlet_check_ingest_hold();
  SELECT * INTO b FROM public.morlet_chunk_batch(state,start_sample,samples,chunk_size,quantum,relations.summarized);
  IF relations.summarized THEN
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded,summary)
      SELECT $1,u.s,u.c,u.e,u.m FROM unnest($2::bigint[],$3::integer[],$4::bytea[],$5::bytea[]) u(s,c,e,m)',
      relations.chunks) USING recording_id,b.starts,b.counts,b.encoded,b.summaries;
  ELSE
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,encoded)
      SELECT $1,u.s,u.c,u.e FROM unnest($2::bigint[],$3::integer[],$4::bytea[]) u(s,c,e)',
      relations.chunks) USING recording_id,b.starts,b.counts,b.encoded;
  END IF;
  EXECUTE format('INSERT INTO %s(recording_id,start_sample,features)
    SELECT $1,(s->>''start_sample'')::bigint,ARRAY(SELECT jsonb_array_elements_text(s->''features'')::float8)
    FROM jsonb_array_elements($2->''segments'') s',relations.segments) USING recording_id,b.result;
  EXECUTE format('UPDATE %s SET checkpoint=$2 WHERE recording_id=$1',collection)
    USING recording_id,b.result->'checkpoint';
  GET DIAGNOSTICS updated_rows = ROW_COUNT;
  IF updated_rows<>1 THEN RAISE EXCEPTION 'checkpoint update was not permitted'; END IF;
  RETURN (b.result->'checkpoint'->>'end')::bigint;
END $$;

-- The samples of [interval_start, interval_end) as raw IEEE 754 float64 values, little-endian, 8 bytes
-- each, for clients that map bytes to arrays without parsing every element. Same visibility, coverage
-- and errors as morlet_read_interval; up to 16,777,216 samples per call; encoded collections only.
CREATE FUNCTION public.morlet_read_interval_raw(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint)
RETURNS bytea
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; relations record; recovered bytea;
BEGIN
  IF interval_start<0 OR interval_end<=interval_start OR interval_end-interval_start>16777216 THEN
    RAISE EXCEPTION 'raw read interval must contain 1..16777216 samples at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT r.checkpoint FROM %s r WHERE r.recording_id=$1',collection)
    INTO source USING source_recording_id;
  IF source.checkpoint IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  IF interval_end>(source.checkpoint->>'end')::bigint THEN
    RAISE EXCEPTION 'source interval exceeds recording length';
  END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN
    RAISE EXCEPTION 'raw reads need a collection with encoded chunks; use morlet_read_interval';
  END IF;
  EXECUTE format('SELECT public.morlet_decode_interval_raw(coalesce(array_agg(c.encoded ORDER BY c.start_sample),''{}''),
      coalesce(array_agg(c.start_sample ORDER BY c.start_sample),''{}''),$2,$3)
    FROM %1$s c WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample>$2-32768
      AND c.start_sample+c.sample_count>$2',relations.chunks)
    INTO recovered USING source_recording_id,interval_start,interval_end;
  IF coalesce(length(recovered),0)<>8*(interval_end-interval_start) THEN
    PERFORM public.morlet_raise_incomplete(collection,source_recording_id,interval_start,interval_end);
  END IF;
  RETURN recovered;
END $$;

-- Spectral analysis (#661, docs/spectral-analysis.md): computed on request from the stored samples, read with
-- morlet_read_interval_raw, so visibility, coverage and errors are those of the raw read. Nothing is stored. The segment
-- is given directly, by a resolution in Hz or by a number of analysis lines (at most one), or derived from the sample
-- rate (the smallest power of two resolving 1 Hz or finer, no longer than the interval); the result reports the values
-- used, the recording's unit and its interpretation revision (NULL without interpretation history).
CREATE FUNCTION public.morlet_spectrum(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,segment integer DEFAULT NULL,resolution_hz float8 DEFAULT NULL,lines integer DEFAULT NULL,
  overlap float8 DEFAULT 0.5,"window" text DEFAULT 'hann',scaling text DEFAULT 'amplitude',detrend text DEFAULT 'mean')
RETURNS TABLE(sample_rate_hz float8,segment_samples integer,segments_averaged integer,overlap_fraction float8,
  bin_width_hz float8,enbw_hz float8,window_function text,value_scaling text,trend_removal text,unit text,
  interpretation_revision integer,spectrum float8[])
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; seg integer; r record; rev integer; n bigint;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
     OR overlap IS NULL OR "window" IS NULL OR scaling IS NULL OR detrend IS NULL THEN
    RAISE EXCEPTION 'only segment, resolution_hz and lines may be NULL';
  END IF;
  n:=interval_end-interval_start;
  IF interval_start<0 OR n<=0 OR n>4194304 THEN
    RAISE EXCEPTION 'a spectrum interval must contain 1..4194304 samples at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT r.sample_rate_hz,r.unit FROM %s r WHERE r.recording_id=$1',collection)
    INTO rec USING source_recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  seg:=public.morlet_spectrum_segment(rec.sample_rate_hz,n,segment,resolution_hz,lines);
  SELECT * INTO r FROM public.morlet_spectrum_raw(
    public.morlet_read_interval_raw(collection,source_recording_id,interval_start,interval_end),
    rec.sample_rate_hz,seg,overlap,"window",scaling,detrend,0);
  SELECT v.revision INTO rev FROM public.morlet_interpretation_revisions(collection,ARRAY[source_recording_id]) v;
  RETURN QUERY SELECT rec.sample_rate_hz,seg,r.segments,overlap,r.resolution_hz,r.enbw_hz,"window",scaling,detrend,
    rec.unit,rev,r."values";
END $$;

-- Envelope (demodulation) spectrum (#661): as morlet_spectrum, but of the envelope of the band [band_low_hz,
-- band_high_hz) of each segment (morlet-core spectrum::envelope_spectrum), for bearing and gear impacts that ring a
-- resonance. The band is reported with the result.
CREATE FUNCTION public.morlet_envelope_spectrum(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,band_low_hz float8,band_high_hz float8,segment integer DEFAULT NULL,resolution_hz float8 DEFAULT NULL,
  lines integer DEFAULT NULL,overlap float8 DEFAULT 0.5,"window" text DEFAULT 'hann',scaling text DEFAULT 'amplitude')
RETURNS TABLE(sample_rate_hz float8,segment_samples integer,segments_averaged integer,overlap_fraction float8,
  bin_width_hz float8,enbw_hz float8,window_function text,value_scaling text,band_from_hz float8,band_to_hz float8,
  unit text,interpretation_revision integer,spectrum float8[])
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; seg integer; r record; rev integer; n bigint;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
     OR band_low_hz IS NULL OR band_high_hz IS NULL OR overlap IS NULL OR "window" IS NULL OR scaling IS NULL THEN
    RAISE EXCEPTION 'only segment, resolution_hz and lines may be NULL';
  END IF;
  n:=interval_end-interval_start;
  IF interval_start<0 OR n<=0 OR n>4194304 THEN
    RAISE EXCEPTION 'a spectrum interval must contain 1..4194304 samples at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT r.sample_rate_hz,r.unit FROM %s r WHERE r.recording_id=$1',collection)
    INTO rec USING source_recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  seg:=public.morlet_spectrum_segment(rec.sample_rate_hz,n,segment,resolution_hz,lines);
  SELECT * INTO r FROM public.morlet_envelope_spectrum_raw(
    public.morlet_read_interval_raw(collection,source_recording_id,interval_start,interval_end),
    rec.sample_rate_hz,seg,overlap,"window",scaling,band_low_hz,band_high_hz);
  SELECT v.revision INTO rev FROM public.morlet_interpretation_revisions(collection,ARRAY[source_recording_id]) v;
  RETURN QUERY SELECT rec.sample_rate_hz,seg,r.segments,overlap,r.resolution_hz,r.enbw_hz,"window",scaling,
    band_low_hz,band_high_hz,rec.unit,rev,r."values";
END $$;

-- Spectrogram (#661): the interval's segments are placed as for morlet_spectrum and grouped into at most max_columns
-- columns of consecutive segments, each the average spectrum of its group (never a subsample); a column has at most
-- max_bins values, adjacent bins summed in power (bin_factor bins each). Each column is read on its own, so an interval
-- may hold up to 67,108,864 samples while a column holds at most 4,194,304.
CREATE FUNCTION public.morlet_spectrogram(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,segment integer DEFAULT NULL,resolution_hz float8 DEFAULT NULL,lines integer DEFAULT NULL,
  overlap float8 DEFAULT 0.5,"window" text DEFAULT 'hann',scaling text DEFAULT 'amplitude',detrend text DEFAULT 'mean',
  max_columns integer DEFAULT 800,max_bins integer DEFAULT 512)
RETURNS TABLE(column_index integer,start_sample bigint,end_sample bigint,segments_averaged integer,bin_factor integer,
  bin_width_hz float8,segment_samples integer,sample_rate_hz float8,unit text,interpretation_revision integer,
  spectrum float8[])
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; seg integer; step bigint; total bigint; per bigint; cols bigint; c bigint; first bigint;
  last bigint; s0 bigint; s1 bigint; r record; rev integer; n bigint;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
     OR overlap IS NULL OR "window" IS NULL OR scaling IS NULL OR detrend IS NULL OR max_columns IS NULL
     OR max_bins IS NULL THEN
    RAISE EXCEPTION 'only segment, resolution_hz and lines may be NULL';
  END IF;
  n:=interval_end-interval_start;
  IF interval_start<0 OR n<=0 OR n>67108864 THEN
    RAISE EXCEPTION 'a spectrogram interval must contain 1..67108864 samples at nonnegative coordinates';
  END IF;
  IF max_columns NOT BETWEEN 1 AND 4096 OR max_bins NOT BETWEEN 1 AND 65537 THEN
    RAISE EXCEPTION 'max_columns must be in 1..4096 and max_bins in 1..65537';
  END IF;
  EXECUTE format('SELECT r.sample_rate_hz,r.unit FROM %s r WHERE r.recording_id=$1',collection)
    INTO rec USING source_recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  seg:=public.morlet_spectrum_segment(rec.sample_rate_hz,n,segment,resolution_hz,lines);
  step:=public.morlet_spectrum_step(seg,overlap);
  IF n<seg THEN
    RAISE EXCEPTION 'the interval has % samples, fewer than one segment of %',n,seg;
  END IF;
  total:=(n-seg)/step+1;
  IF total*seg>268435456 THEN
    RAISE EXCEPTION '% segments of % samples exceed the spectrogram work limit of 268435456 transformed samples: lower the overlap or shorten the interval',total,seg;
  END IF;
  per:=(total+max_columns-1)/max_columns;
  cols:=(total+per-1)/per;
  IF per*seg>67108864 THEN
    RAISE EXCEPTION 'a column of % segments of % samples exceeds the work limit of 67108864 transformed samples: raise max_columns, lower the overlap or shorten the interval',per,seg;
  END IF;
  IF (per-1)*step+seg>4194304 THEN
    RAISE EXCEPTION 'a column would span % samples (at most 4194304): raise max_columns or shorten the interval',
      (per-1)*step+seg;
  END IF;
  -- The requested interval is checked like every other read (#674): the samples after the last whole segment are no
  -- column's input, so read them once here; past the recording's end, unavailable or invisible, this raises the raw
  -- read's error before any column is computed.
  IF interval_start+(total-1)*step+seg<interval_end THEN
    PERFORM length(public.morlet_read_interval_raw(collection,source_recording_id,
      interval_start+(total-1)*step+seg,interval_end));
  END IF;
  SELECT v.revision INTO rev FROM public.morlet_interpretation_revisions(collection,ARRAY[source_recording_id]) v;
  FOR c IN 0..cols-1 LOOP
    first:=c*per;
    last:=least(first+per,total)-1;
    s0:=interval_start+first*step;
    s1:=interval_start+last*step+seg;
    SELECT * INTO r FROM public.morlet_spectrum_raw(public.morlet_read_interval_raw(collection,source_recording_id,s0,s1),
      rec.sample_rate_hz,seg,overlap,"window",scaling,detrend,max_bins);
    RETURN QUERY SELECT c::integer,s0,s1,r.segments,r.bin_factor,r.resolution_hz*r.bin_factor,seg,rec.sample_rate_hz,
      rec.unit,rev,r."values";
  END LOOP;
END $$;

-- Condition indicators of an interval (#661): peak, peak-to-peak, RMS, crest factor, skewness and kurtosis (Pearson,
-- 3 for a normal distribution), NULL where undefined; with bands (an n x 2 array of [low, high) in Hz), the RMS in each
-- band from the Welch PSD (Hann, half overlap, mean removed, the default segment unless one is given). Same reads as
-- morlet_spectrum, at most 4,194,304 samples. morlet_interval_stats and the metric bridge's calculation are unchanged.
CREATE FUNCTION public.morlet_interval_indicators(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,bands float8[] DEFAULT NULL,segment integer DEFAULT NULL)
RETURNS TABLE(sample_count bigint,mean float8,peak float8,peak_to_peak float8,rms float8,crest_factor float8,
  skewness float8,kurtosis float8,band_rms float8[],band_segment integer,unit text,interpretation_revision integer)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; raw bytea; ind float8[]; b float8[]; seg integer; rev integer; n bigint;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL THEN
    RAISE EXCEPTION 'only bands and segment may be NULL';
  END IF;
  n:=interval_end-interval_start;
  IF interval_start<0 OR n<=0 OR n>4194304 THEN
    RAISE EXCEPTION 'an indicator interval must contain 1..4194304 samples at nonnegative coordinates';
  END IF;
  IF bands IS NOT NULL AND cardinality(bands)>0 AND (array_ndims(bands)<>2 OR array_length(bands,2)<>2) THEN
    RAISE EXCEPTION 'bands must be an n x 2 array of [low, high) in Hz';
  END IF;
  EXECUTE format('SELECT r.sample_rate_hz,r.unit FROM %s r WHERE r.recording_id=$1',collection)
    INTO rec USING source_recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  raw:=public.morlet_read_interval_raw(collection,source_recording_id,interval_start,interval_end);
  ind:=public.morlet_indicators_raw(raw);
  IF bands IS NOT NULL AND cardinality(bands)>0 THEN
    seg:=public.morlet_spectrum_segment(rec.sample_rate_hz,n,segment,NULL,NULL);
    b:=public.morlet_band_rms_raw(raw,rec.sample_rate_hz,seg,0.5,'hann','mean',ARRAY(SELECT unnest(bands)));
  END IF;
  SELECT v.revision INTO rev FROM public.morlet_interpretation_revisions(collection,ARRAY[source_recording_id]) v;
  RETURN QUERY SELECT ind[1]::bigint,ind[2],ind[3],ind[4],ind[5],ind[6],ind[7],ind[8],b,seg,rec.unit,rev;
END $$;

-- Compressed transfer (docs/compressed-transfer.md): the encoded chunks of [interval_start, interval_end) in
-- one transfer frame, for a client that decodes them (the Python SDK's native decoder). Same limits, visibility,
-- coverage and errors as morlet_read_interval_raw, but nothing is decoded here: coverage is checked from the
-- stored sample counts, and the client verifies every chunk's checksum. The first and last chunks are sent
-- whole, so the frame can hold up to 32,767 samples of the same recording on either side of the interval; the
-- client cuts them off. If a chunk's format version is above max_chunk_version, the samples are decoded here and
-- sent in a raw frame instead, so a client never receives a chunk it cannot decode.
CREATE FUNCTION public.morlet_read_interval_encoded(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,max_chunk_version integer DEFAULT 3)
RETURNS bytea
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; relations record; frame bytea;
BEGIN
  IF interval_start<0 OR interval_end<=interval_start OR interval_end-interval_start>16777216 THEN
    RAISE EXCEPTION 'raw read interval must contain 1..16777216 samples at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT r.checkpoint FROM %s r WHERE r.recording_id=$1',collection)
    INTO source USING source_recording_id;
  IF source.checkpoint IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  IF interval_end>(source.checkpoint->>'end')::bigint THEN
    RAISE EXCEPTION 'source interval exceeds recording length';
  END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN
    RAISE EXCEPTION 'encoded reads need a collection with encoded chunks; use morlet_read_interval';
  END IF;
  EXECUTE format('SELECT public.morlet_frame_chunks(coalesce(array_agg(c.encoded ORDER BY c.start_sample),''{}''),
      coalesce(array_agg(c.start_sample ORDER BY c.start_sample),''{}''),
      coalesce(array_agg(c.sample_count ORDER BY c.start_sample),''{}''),$2,$3,$4)
    FROM %1$s c WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample>$2-32768
      AND c.start_sample+c.sample_count>$2',relations.chunks)
    INTO frame USING source_recording_id,interval_start,interval_end,max_chunk_version;
  IF frame IS NULL THEN
    PERFORM public.morlet_raise_incomplete(collection,source_recording_id,interval_start,interval_end);
  END IF;
  RETURN frame;
END $$;

-- Count, min, max, mean and RMS of the samples of [interval_start, interval_end), computed in one pass
-- while the chunks are decoded (no sample array is built). Same visibility, coverage and errors as
-- morlet_read_interval; up to 16,777,216 samples; encoded collections only. min and max are exact
-- sample values; mean is a compensated sum divided by the count; rms is scaled against overflow; any
-- NaN sample makes them NaN. Agreement with other summation orders is to a few units in the last place.
CREATE FUNCTION public.morlet_interval_stats(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint)
RETURNS TABLE(sample_count bigint,min float8,max float8,mean float8,rms float8)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE stats float8[];
BEGIN
  -- Fast path (#346): an interval shorter than a level-1 roll-up block (2^20 samples) cannot contain a whole roll-up
  -- block, and without kept summaries (memory levels) no chunk is compacted, so the statistics are the chunk
  -- aggregate of morlet_interval_buckets alone: the same rows in the same order, so the same result bit for bit.
  -- morlet_interval_stats_fast resolves the tables through the system caches and keeps its prepared query per
  -- session; it returns NULL for anything else (errors, missing or invisible samples, longer intervals, memory
  -- levels), which takes the general path.
  stats:=public.morlet_interval_stats_fast(collection::oid,source_recording_id,interval_start,interval_end);
  IF stats IS NOT NULL THEN
    RETURN QUERY SELECT stats[1]::bigint,stats[2],stats[3],stats[4],stats[5];
    RETURN;
  END IF;
  stats:=public.morlet_interval_buckets(collection,source_recording_id,interval_start,interval_end,1,'statistics');
  RETURN QUERY SELECT stats[3]::bigint,stats[4],stats[5],stats[6],stats[7];
END $$;

-- The newest samples of every recording (SQL 0.3.6, #206): "what is the current value of each sensor?". One row
-- per recording with samples whose metadata contains metadata_filter, in recording_id order:
--   n 1..32768  the last n samples (fewer when the recording is shorter), read as morlet_read_interval reads
--               them, with their statistics;
--   n = 0       no samples: statistics of the newest stored chunk (from its summary when summaries are enabled).
-- end_sample is the checkpoint end; end_time the time just after the last sample when the recording has a start
-- time (morlet_recording_start_ns). Cost per recording is a fixed number of index lookups, independent of how many
-- chunks it has. When the newest samples are not readable (compacted by a memory level, or a gap), samples and
-- statistics are NULL and note gives the reason; other recordings are unaffected. More than max_recordings
-- matching recordings is an error. Privileges and row security apply as for every reader.
-- morlet_latest_per_stream (SQL 0.3.14, #527): morlet_latest for the newest recording of each stream. stream_keys
-- are the metadata keys that identify a stream (for example network, station, location and channel). Recordings are
-- grouped by those metadata values, and only the newest matching recording with samples of each stream is read and
-- returned: the one with the latest start time (morlet_recording_start_ns), recordings without one after those with
-- one, then the greatest recording_id. A key a recording lacks counts as its own value (NULL). A collector that starts
-- a new recording per stream every day then reads the chunks of one recording per stream, however many days it has
-- stored; choosing it still reads the matching recordings' rows (one per stored day), not their chunks.
-- max_recordings bounds the streams returned. NULL stream_keys: one row per recording, which is morlet_latest (it
-- calls this function; a separate name, so clients that look morlet_latest up by name or signature still find it).
CREATE FUNCTION public.morlet_latest_per_stream(collection regclass,stream_keys text[],n integer DEFAULT 1,
  metadata_filter jsonb DEFAULT '{}'::jsonb,max_recordings integer DEFAULT 1000)
RETURNS TABLE(recording_id text,sample_rate_hz float8,channel text,unit text,start_sample bigint,end_sample bigint,
  end_time timestamptz,samples float8[],sample_count bigint,min float8,max float8,mean float8,rms float8,note text)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; r record; matching bigint; lo bigint; chunk_end bigint; st record; t numeric; pick text;
  ids text[]; ends text;
BEGIN
  IF collection IS NULL OR n IS NULL OR metadata_filter IS NULL OR max_recordings IS NULL THEN
    RAISE EXCEPTION 'collection, n, metadata_filter and max_recordings must not be NULL';
  END IF;
  IF stream_keys IS NOT NULL AND (cardinality(stream_keys)=0 OR array_position(stream_keys,NULL) IS NOT NULL
      OR array_position(stream_keys,'') IS NOT NULL) THEN
    RAISE EXCEPTION 'stream_keys must be NULL or a non-empty array of non-empty metadata keys';
  END IF;
  IF n NOT BETWEEN 0 AND 32768 THEN RAISE EXCEPTION 'n must be 0..32768'; END IF;
  IF jsonb_typeof(metadata_filter)<>'object' THEN RAISE EXCEPTION 'metadata_filter must be a JSON object'; END IF;
  IF max_recordings NOT BETWEEN 1 AND 100000 THEN RAISE EXCEPTION 'max_recordings must be 1..100000'; END IF;
  SELECT * INTO rel FROM public.morlet_stream_relations(collection);
  IF n=0 AND NOT rel.encoded THEN RAISE EXCEPTION 'n = 0 (chunk statistics) needs a collection with encoded chunks'; END IF;
  -- the recordings to read: every matching recording with samples, or (stream_keys) the newest of each stream
  ends:=public.morlet_recording_end_sql(collection,'t.');
  pick:=CASE WHEN stream_keys IS NULL THEN format('SELECT t.* FROM %s t WHERE t.metadata @> $1
      AND coalesce(%s,0)>0',collection,ends)
    ELSE format('SELECT DISTINCT ON (ARRAY(SELECT t.metadata->>k FROM unnest($2) k)) t.* FROM %s t
      WHERE t.metadata @> $1 AND coalesce(%s,0)>0
      ORDER BY ARRAY(SELECT t.metadata->>k FROM unnest($2) k),public.morlet_recording_start_ns(t.metadata) DESC NULLS LAST,
        t.recording_id DESC',collection,ends) END;
  -- chosen once, at most max_recordings + 1 of them, so an oversized call holds no more than that; the reads below
  -- use the same recordings. Only for the error are all matches counted.
  EXECUTE format('SELECT array_agg(x.recording_id ORDER BY x.recording_id) FROM (SELECT y.recording_id FROM (%s) y
      LIMIT $3) x',pick)
    INTO ids USING metadata_filter,stream_keys,max_recordings+1;
  matching:=coalesce(cardinality(ids),0);
  IF matching>max_recordings THEN
    EXECUTE format('SELECT count(*) FROM (%s) x',pick) INTO matching USING metadata_filter,stream_keys;
    RAISE EXCEPTION '% %, more than max_recordings (%)',matching,
      CASE WHEN stream_keys IS NULL THEN 'recordings match' ELSE 'streams match' END,max_recordings
      USING HINT='Narrow metadata_filter or pass a larger max_recordings.';
  END IF;
  FOR r IN EXECUTE format('SELECT t.recording_id,t.sample_rate_hz,t.channel,t.unit,t.metadata,
      %s AS e FROM %s t WHERE t.recording_id=ANY($1) ORDER BY t.recording_id',ends,collection)
      USING coalesce(ids,'{}') LOOP
    recording_id:=r.recording_id; sample_rate_hz:=r.sample_rate_hz; channel:=r.channel; unit:=r.unit;
    end_sample:=r.e; samples:=NULL; sample_count:=NULL; min:=NULL; max:=NULL; mean:=NULL; rms:=NULL; note:=NULL;
    t:=public.morlet_recording_start_ns(r.metadata);
    end_time:=CASE WHEN t IS NULL THEN NULL ELSE to_timestamp(((t+r.e*1e9/r.sample_rate_hz)/1e9)::float8) END;
    IF n>0 THEN
      start_sample:=greatest(0,r.e-n);
    ELSE
      EXECUTE format('SELECT c.start_sample,c.start_sample+%s FROM %s c WHERE c.recording_id=$1
          ORDER BY c.start_sample DESC LIMIT 1',rel.count_expr,rel.chunks)
        INTO lo,chunk_end USING r.recording_id;
      start_sample:=coalesce(lo,r.e);
      IF chunk_end IS DISTINCT FROM r.e THEN
        note:='the newest samples are not stored (compacted by a memory level, or a gap); no chunk ends at the checkpoint';
        RETURN NEXT; CONTINUE;
      END IF;
    END IF;
    BEGIN
      IF n>0 THEN
        SELECT i.samples INTO samples FROM public.morlet_read_interval(collection,r.recording_id,start_sample,r.e) i;
      END IF;
      IF rel.encoded THEN
        SELECT * INTO st FROM public.morlet_interval_stats(collection,r.recording_id,start_sample,r.e);
        sample_count:=st.sample_count; min:=st.min; max:=st.max; mean:=st.mean; rms:=st.rms;
      ELSE
        SELECT count(*),pg_catalog.min(v),pg_catalog.max(v),avg(v),sqrt(avg(v*v))
          INTO sample_count,min,max,mean,rms FROM unnest(samples) v;
      END IF;
    EXCEPTION WHEN raise_exception THEN
      samples:=NULL; sample_count:=NULL; min:=NULL; max:=NULL; mean:=NULL; rms:=NULL; note:=SQLERRM;
    END;
    RETURN NEXT;
  END LOOP;
END $$;
CREATE FUNCTION public.morlet_latest(collection regclass,n integer DEFAULT 1,metadata_filter jsonb DEFAULT '{}'::jsonb,
  max_recordings integer DEFAULT 1000)
RETURNS TABLE(recording_id text,sample_rate_hz float8,channel text,unit text,start_sample bigint,end_sample bigint,
  end_time timestamptz,samples float8[],sample_count bigint,min float8,max float8,mean float8,rms float8,note text)
LANGUAGE sql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT * FROM public.morlet_latest_per_stream(collection,NULL::text[],n,metadata_filter,max_recordings)
$$;

-- Shared body of morlet_interval_stats and morlet_interval_overview: per-bucket statistics as
-- [bucket_start, bucket_end, count, min, max, mean, rms] per non-empty bucket. With chunk summaries
-- enabled, chunks inside the interval are not decoded (morlet_enable_chunk_summaries), and the
-- interval may be of any length; otherwise it is limited to 16,777,216 samples. With roll-ups
-- (morlet_enable_rollups, #219), each part of the interval takes the coarsest stored roll-up that lies
-- inside it and inside one bucket, then finer ones at the edges, then chunks: pieces are merged exactly,
-- so the result is bitwise the same as from the chunks alone.
-- jit=off (#340): the chunk query below reads a few hundred rows through the index, but the planner cannot know how
-- many gaps it gets and estimates rows in proportion to the table, so on long recordings (about 10^9 samples) its
-- cost crossed jit_above_cost and every call spent about 5 ms compiling a 0.1 ms query.
CREATE FUNCTION public.morlet_interval_buckets(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,buckets integer,what text)
RETURNS float8[] LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog SET jit=off AS $$
DECLARE source record; relations record; stats float8[]; covered float8:=0; i integer; mem record; src text;
  cut bigint; roll regclass; gaps int8multirange; lvl integer; r_start bigint[]:='{}'; r_count bigint[]:='{}';
  r_sum bytea[]:='{}'; picked record;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  IF NOT relations.summarized AND (interval_start<0 OR interval_end<=interval_start OR interval_end-interval_start>16777216) THEN
    RAISE EXCEPTION '% interval must contain 1..16777216 samples at nonnegative coordinates',what
      USING HINT='With chunk summaries enabled (morlet_enable_chunk_summaries) the interval may be of any length.';
  ELSIF interval_start<0 OR interval_end<=interval_start THEN
    RAISE EXCEPTION '% interval must contain at least one sample at nonnegative coordinates',what;
  END IF;
  IF buckets NOT BETWEEN 1 AND 100000 THEN RAISE EXCEPTION 'buckets must be 1..100000'; END IF;
  EXECUTE format('SELECT r.checkpoint FROM %s r WHERE r.recording_id=$1',collection)
    INTO source USING source_recording_id;
  IF source.checkpoint IS NULL THEN RAISE EXCEPTION 'source recording does not exist or is not visible'; END IF;
  IF interval_end>(source.checkpoint->>'end')::bigint THEN
    RAISE EXCEPTION 'source interval exceeds recording length';
  END IF;
  IF NOT relations.encoded THEN
    RAISE EXCEPTION 'interval % need a collection with encoded chunks',what;
  END IF;
  -- With episodic memory, chunks compacted to levels 2 and 3 contribute their kept summaries; those are exact
  -- only for whole chunks, so an interval that cuts one is refused.
  IF mem.kept IS NOT NULL THEN
    EXECUTE format('SELECT k.start_sample FROM %s k WHERE k.recording_id=$1 AND k.start_sample<$3
        AND k.start_sample+k.sample_count>$2 AND (k.start_sample<$2 OR k.start_sample+k.sample_count>$3) LIMIT 1',mem.kept)
      INTO cut USING source_recording_id,interval_start,interval_end;
    IF cut IS NOT NULL THEN
      RAISE EXCEPTION 'the % interval cuts the compacted chunk at sample % of recording %',what,cut,source_recording_id
        USING HINT='Compacted chunks keep exact statistics for whole chunks only: widen or narrow the interval to chunk boundaries.';
    END IF;
    src:=format('(SELECT c.recording_id,c.start_sample,c.sample_count,c.encoded,%s AS summary FROM %s c
      UNION ALL SELECT k.recording_id,k.start_sample,k.sample_count,NULL::bytea,k.summary FROM %s k)',
      CASE WHEN relations.summarized THEN 'c.summary' ELSE 'NULL::bytea' END,relations.chunks,mem.kept);
  END IF;
  -- Roll-ups, coarsest first: a block is taken when it lies inside a part of the interval not yet covered and
  -- inside one bucket; what it covers is removed from the parts left for finer levels and for chunks.
  gaps:=int8multirange(int8range(interval_start,interval_end));
  roll:=public.morlet_rollup_relation(collection);
  -- A caller who may not read the roll-ups gets the same result from the chunks.
  IF roll IS NOT NULL AND has_table_privilege(roll,'SELECT') THEN
    -- Each gap is looked up on its own (OFFSET 0 keeps the subquery per gap), so the index on block is used and
    -- the cost follows the number of gaps, not the size of the table; a level's picks are collected in one go.
    FOR lvl IN REVERSE 3..1 LOOP
      EXIT WHEN isempty(gaps);
      EXECUTE format('SELECT array_agg(r.start_sample ORDER BY r.start_sample) AS s,
            array_agg(r.end_sample-r.start_sample ORDER BY r.start_sample) AS n,
            array_agg(r.summary ORDER BY r.start_sample) AS sm,range_agg(int8range(r.start_sample,r.end_sample)) AS covered
          FROM unnest($5::int8multirange) g, LATERAL (SELECT x.start_sample,x.end_sample,x.summary FROM %s x
            WHERE x.recording_id=$1 AND x.level=$6 AND x.block BETWEEN lower(g)>>(15+5*$6) AND (upper(g)-1)>>(15+5*$6)
              AND x.start_sample>=lower(g) AND x.end_sample<=upper(g)
              AND public.morlet_interval_bucket(x.start_sample,$2,$3,$4)=public.morlet_interval_bucket(x.end_sample-1,$2,$3,$4)
            OFFSET 0) r',roll)
        INTO picked USING source_recording_id,interval_start,interval_end,buckets,gaps,lvl;
      CONTINUE WHEN picked.covered IS NULL;
      r_start:=r_start||picked.s; r_count:=r_count||picked.n; r_sum:=r_sum||picked.sm;
      gaps:=gaps-picked.covered;
    END LOOP;
  END IF;
  -- A chunk's encoded bytes are read only when it is cut by the interval or has no summary.
  EXECUTE format('SELECT public.morlet_interval_stats_agg(
      CASE WHEN %2$s IS NULL OR c.start_sample<$2 OR c.start_sample+c.sample_count>$3 THEN c.encoded END,
      %2$s,c.start_sample,c.sample_count,$2,$3,$4 ORDER BY c.start_sample)
    FROM (SELECT c.* FROM unnest($5::int8multirange) g, LATERAL (SELECT c.* FROM %1$s c WHERE c.recording_id=$1
        AND c.start_sample<upper(g) AND c.start_sample>lower(g)-32768 AND c.start_sample+c.sample_count>lower(g) OFFSET 0) c
      UNION ALL SELECT $1,u.s,u.n::integer,NULL::bytea,u.sm FROM unnest($6,$7,$8) u(s,n,sm)) c',
    coalesce(src,format('(SELECT c.recording_id,c.start_sample,c.sample_count,c.encoded,%s AS summary FROM %s c)',
      CASE WHEN relations.summarized THEN 'c.summary' ELSE 'NULL::bytea' END,relations.chunks)),
    'c.summary')
    INTO stats USING source_recording_id,interval_start,interval_end,buckets,gaps,r_start,r_count,r_sum;
  FOR i IN 0..coalesce(cardinality(stats),0)/7-1 LOOP covered:=covered+stats[7*i+3]; END LOOP;
  IF covered<>interval_end-interval_start THEN
    PERFORM public.morlet_raise_incomplete(collection,source_recording_id,interval_start,interval_end);
  END IF;
  RETURN stats;
END $$;

-- An overview of an interval of any length: count, min, max, mean and RMS in up to `buckets` consecutive
-- parts, for example a waveform thumbnail of an hour of data. Each chunk's part falls into one bucket
-- (the one holding its middle), so bucket edges follow chunk edges. Fast with chunk summaries enabled.
CREATE FUNCTION public.morlet_interval_overview(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,buckets integer DEFAULT 100)
RETURNS TABLE(bucket_start bigint,bucket_end bigint,sample_count bigint,min float8,max float8,mean float8,rms float8)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE stats float8[]; i integer;
BEGIN
  stats:=public.morlet_interval_buckets(collection,source_recording_id,interval_start,interval_end,buckets,'overview');
  FOR i IN 0..cardinality(stats)/7-1 LOOP
    bucket_start:=stats[7*i+1]::bigint; bucket_end:=stats[7*i+2]::bigint; sample_count:=stats[7*i+3]::bigint;
    min:=stats[7*i+4]; max:=stats[7*i+5]; mean:=stats[7*i+6]; rms:=stats[7*i+7];
    RETURN NEXT;
  END LOOP;
END $$;

-- Stored-interval search uses the shared exact candidate scorer, then
-- applies source exclusion and greedy, rank-ordered non-overlap selection BEFORE
-- top_k. Fetching only top_k first could discard valid independent matches.
CREATE FUNCTION public.morlet_search_interval(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,
  top_k integer DEFAULT 10,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 4096)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,
  extractor_version text,sample_rate_hz float8,channel text,unit text,metadata jsonb)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; source_state jsonb; normalization text; extractor text; hit record;
  picked_ids text[]:=ARRAY[]::text[]; picked_starts bigint[]:=ARRAY[]::bigint[];
  picked_ends bigint[]:=ARRAY[]::bigint[]; picked integer:=0; idx integer; blocked boolean;
BEGIN
  IF interval_start<0 OR interval_end<=interval_start OR interval_end-interval_start NOT BETWEEN 512 AND 4096
    OR top_k NOT BETWEEN 1 AND 100 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid query interval, top_k or metadata filter';
  END IF;
  SELECT * INTO source FROM public.morlet_read_interval(collection,source_recording_id,interval_start,interval_end);
  EXECUTE format('SELECT checkpoint FROM %s WHERE recording_id=$1',collection)
    INTO source_state USING source_recording_id;
  IF source_state->>'extractor_version'='none' THEN
    RAISE EXCEPTION 'recording % stores raw samples only (extractor none); use morlet_search_envelope_interval or the context comparison',
      source_recording_id;
  END IF;
  IF (source_state->>'window')::bigint<>interval_end-interval_start THEN
    RAISE EXCEPTION 'query interval must match the stored representation window';
  END IF;
  normalization:=source_state->>'normalization';
  extractor:=source_state->>'extractor_version';
  FOR hit IN SELECT h.* FROM public.morlet_stream_candidates(collection,source.samples,
    source.sample_rate_hz,source.channel,source.unit,metadata_filter,normalization,max_candidates,extractor) h
    WHERE NOT exclude_source OR h.recording_id<>source_recording_id
      OR h.end_sample<=interval_start OR h.start_sample>=interval_end
    ORDER BY h.distance,h.recording_id,h.start_sample
  LOOP
    blocked:=false;
    IF suppress_overlaps AND picked>0 THEN
      FOR idx IN 1..picked LOOP
        IF picked_ids[idx]=hit.recording_id AND picked_starts[idx]<hit.end_sample AND picked_ends[idx]>hit.start_sample THEN
          blocked:=true; EXIT;
        END IF;
      END LOOP;
    END IF;
    IF blocked THEN CONTINUE; END IF;
    RETURN QUERY SELECT hit.recording_id,hit.start_sample,hit.end_sample,hit.distance,
      hit.extractor_version,source.sample_rate_hz,source.channel,source.unit,hit.metadata;
    picked:=picked+1;
    picked_ids:=array_append(picked_ids,hit.recording_id);
    picked_starts:=array_append(picked_starts,hit.start_sample);
    picked_ends:=array_append(picked_ends,hit.end_sample);
    EXIT WHEN picked=top_k;
  END LOOP;
END $$;

-- Per-recording value sizes. encoded_bytes is the logical encoded payload
-- (NULL for float8[] collections); stored_value_bytes is each value's datum size
-- after any TOAST compression. Neither includes tuple, page, TOAST-chunk or index
-- overhead, which is shared across recordings: see morlet_collection_storage.
CREATE FUNCTION public.morlet_recording_storage(collection regclass,recording_id text)
RETURNS TABLE(chunks bigint,samples bigint,grid_chunks bigint,float_chunks bigint,raw_chunks bigint,
  original_float64_bytes bigint,encoded_bytes bigint,stored_value_bytes bigint,stored_value_bits_per_sample float8)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  RETURN QUERY EXECUTE format('SELECT count(*),coalesce(sum(%2$s),0)::bigint,%3$s,%4$s,%5$s,
      8*coalesce(sum(%2$s),0)::bigint,%6$s,coalesce(sum(pg_column_size(%7$s)),0)::bigint,
      (8.0*sum(pg_column_size(%7$s))/nullif(sum(%2$s),0))::float8
    FROM %1$s c WHERE c.recording_id=$1',relations.chunks,relations.count_expr,
    CASE WHEN relations.encoded THEN 'count(*) FILTER (WHERE public.morlet_encoded_chunk_kind(c.encoded)=''grid'')' ELSE 'NULL::bigint' END,
    CASE WHEN relations.encoded THEN 'count(*) FILTER (WHERE public.morlet_encoded_chunk_kind(c.encoded)=''float'')' ELSE 'NULL::bigint' END,
    CASE WHEN relations.encoded THEN 'count(*) FILTER (WHERE public.morlet_encoded_chunk_kind(c.encoded)=''raw'')' ELSE 'NULL::bigint' END,
    CASE WHEN relations.encoded THEN 'coalesce(sum(octet_length(c.encoded)),0)::bigint' ELSE 'NULL::bigint' END,
    CASE WHEN relations.encoded THEN 'c.encoded' ELSE 'c.samples' END) USING recording_id;
END $$;

-- Physical collection footprint: pg_total_relation_size (heap, TOAST, indexes)
-- of each sibling table. Samples are the received counts of visible recordings.
-- Operational status of a collection: progress of raw data, envelopes and probe rows, and
-- bytes per structure. One row per stored envelope window size (one row with NULL window_size
-- when envelopes are not enabled or not built). The envelope stride is not stored, so the
-- backlog is given in raw samples not yet covered by an envelope window; it includes each
-- recording's partial tail shorter than one stride, which is never built. Under episodic memory
-- the backlog counts only samples at level 0 (#488): samples out of search or removed (level 1 to 4)
-- are never built, so they are not backlog; morlet_coverage reports them by state. raw_samples
-- stays the received count.
CREATE FUNCTION public.morlet_collection_status(collection regclass)
RETURNS TABLE(window_size integer,recordings bigint,raw_samples bigint,envelopes bigint,
  recordings_without_envelopes bigint,unbuilt_samples bigint,probe_rows bigint,probe_backlog bigint,
  row_security boolean,recordings_bytes bigint,chunk_bytes bigint,segment_bytes bigint,
  envelope_bytes bigint,probe_table_bytes bigint,probe_index_bytes bigint)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rels record; env regclass; probes regclass; w integer; n_rec bigint; n_samples bigint; mem record;
  forgotten text; ends text;
BEGIN
  SELECT * INTO rels FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  -- Samples of a recording in [f, e) out of search at memory level 1 or more: inside an episode at level 1 or
  -- more and inside none at level 0 (the rule of morlet_coverage); f and e are columns of the queries below. A role
  -- that may not read the episodes gets the count without them, as before 0.3.12.
  IF mem.episodes IS NOT NULL AND NOT has_table_privilege(mem.episodes,'SELECT') THEN mem.episodes:=NULL; END IF;
  forgotten:=CASE WHEN mem.episodes IS NULL THEN '0' ELSE format('coalesce((SELECT sum(upper(x)-lower(x)) FROM unnest((
      SELECT (coalesce(range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level>=1),''{}'')
        -coalesce(range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=0),''{}''))
        *int8multirange(int8range(least(b.f,b.e),b.e))
      FROM %s o WHERE o.recording_id=b.recording_id AND o.end_sample>b.f)) x),0)',mem.episodes) END;
  SELECT to_regclass(format('%I.%I',ns.nspname,cl.relname||'_envelopes')) INTO env
    FROM pg_class cl JOIN pg_namespace ns ON ns.oid=cl.relnamespace WHERE cl.oid=collection;
  ends:=public.morlet_recording_end_sql(collection,'r.');
  EXECUTE format('SELECT count(*),coalesce(sum(%s),0)::bigint FROM %s r',ends,collection) INTO n_rec,n_samples;
  row_security:=public.morlet_row_security_enabled(collection);
  recordings:=n_rec; raw_samples:=n_samples;
  recordings_bytes:=pg_total_relation_size(collection);
  chunk_bytes:=pg_total_relation_size(rels.chunks);
  segment_bytes:=pg_total_relation_size(rels.segments);
  envelope_bytes:=CASE WHEN env IS NULL THEN 0 ELSE pg_total_relation_size(env) END;
  FOR w IN EXECUTE CASE WHEN env IS NULL THEN 'SELECT NULL::integer WHERE false'
      ELSE format('SELECT DISTINCT window_size FROM %s ORDER BY 1',env) END LOOP
    window_size:=w;
    EXECUTE format('SELECT count(*) FROM %s WHERE window_size=$1',env) INTO envelopes USING w;
    -- f: the end of a recording's last window (0 without one), e: its end.
    EXECUTE format('WITH last AS (SELECT recording_id,max(start_sample) s FROM %s WHERE window_size=$1 GROUP BY 1),
        b AS (SELECT r.recording_id,l.s,coalesce(l.s+$1,0) AS f,coalesce(%s,0) AS e
          FROM %s r LEFT JOIN last l ON l.recording_id=r.recording_id)
      SELECT count(*) FILTER (WHERE b.s IS NULL),coalesce(sum(greatest(0,b.e-b.f)-%s),0)::bigint FROM b',
      env,ends,collection,forgotten)
      INTO recordings_without_envelopes,unbuilt_samples USING w;
    probes:=public.morlet_envelope_probe_relation(collection,w);
    IF probes IS NULL THEN
      probe_rows:=NULL; probe_backlog:=NULL; probe_table_bytes:=NULL; probe_index_bytes:=NULL;
    ELSE
      EXECUTE format('SELECT count(*) FROM %s',probes) INTO probe_rows;
      probe_backlog:=envelopes-probe_rows;
      probe_table_bytes:=pg_table_size(probes);
      SELECT coalesce(sum(pg_relation_size(i.indexrelid)),0) INTO probe_index_bytes FROM pg_index i WHERE i.indrelid=probes;
    END IF;
    RETURN NEXT;
  END LOOP;
  IF NOT FOUND THEN
    window_size:=NULL; envelopes:=0; recordings_without_envelopes:=n_rec; unbuilt_samples:=n_samples;
    IF mem.episodes IS NOT NULL THEN
      EXECUTE format('WITH b AS (SELECT r.recording_id,0::bigint AS f,coalesce(%s,0) AS e
        FROM %s r) SELECT coalesce(sum(b.e-%s),0)::bigint FROM b',ends,collection,forgotten) INTO unbuilt_samples;
    END IF;
    probe_rows:=NULL; probe_backlog:=NULL; probe_table_bytes:=NULL; probe_index_bytes:=NULL;
    RETURN NEXT;
  END IF;
END $$;

CREATE FUNCTION public.morlet_collection_storage(collection regclass)
RETURNS TABLE(recordings bigint,samples bigint,original_float64_bytes bigint,recordings_table_bytes bigint,
  chunk_table_bytes bigint,segment_table_bytes bigint,envelope_table_bytes bigint,total_bytes bigint,
  chunk_table_bits_per_sample float8,total_bits_per_sample float8)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; n bigint; total bigint; r bigint; c bigint; g bigint; e bigint; envelopes regclass;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  EXECUTE format('SELECT count(*),coalesce(sum(%s),0)::bigint FROM %s',
    public.morlet_recording_end_sql(collection,''),collection)
    INTO recordings,n;
  SELECT to_regclass(format('%I.%I',ns.nspname,cl.relname||'_envelopes')) INTO envelopes
    FROM pg_class cl JOIN pg_namespace ns ON ns.oid=cl.relnamespace WHERE cl.oid=collection;
  r:=pg_total_relation_size(collection); c:=pg_total_relation_size(relations.chunks);
  g:=pg_total_relation_size(relations.segments);
  e:=CASE WHEN envelopes IS NULL THEN 0 ELSE pg_total_relation_size(envelopes) END; total:=r+c+g+e;
  RETURN QUERY SELECT recordings,n,8*n,r,c,g,e,total,(8.0*c/nullif(n,0))::float8,(8.0*total/nullif(n,0))::float8;
END $$;

-- Whether a row was inserted by the current transaction or one of its subtransactions (row_xmin is the
-- row's xmin): a row we can see whose inserting transaction is still in progress is ours. Used by the
-- acquisition row-security policy so that a new acquisition is visible to its creator until its first
-- channel is added. Fails closed (false) when no transaction ID is assigned yet and across an xid epoch boundary.
CREATE FUNCTION public.morlet_inserted_by_current_transaction(row_xmin xid)
RETURNS boolean LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE top bigint; x bigint;
BEGIN
  top:=pg_current_xact_id_if_assigned()::text::bigint;
  x:=row_xmin::text::bigint;
  IF top IS NULL OR x IS NULL OR x<(top&4294967295) THEN RETURN false; END IF;
  RETURN pg_xact_status(((top>>32<<32)|x)::text::xid8)='in progress';
END $$;

-- Materialized envelopes (xc-envelope-f16-v1): an opt-in, rebuildable
-- representation stored next to raw chunks; not an index. Rows hold binary16
-- envelopes of fixed windows; the payload's first byte is its encoding version.
-- Whether an acquisition has a channel visible to the caller (under the caller's row security).
CREATE FUNCTION public.morlet_acquisition_has_visible_channel(channels regclass,acquisition_id text)
RETURNS boolean LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE found boolean;
BEGIN
  EXECUTE format('SELECT EXISTS(SELECT 1 FROM %s WHERE acquisition_id=$1)',channels) INTO found USING acquisition_id;
  RETURN found;
END $$;

-- Row-level security for companion tables (opt-in). Search and read functions are
-- SECURITY INVOKER and need SELECT on the companion tables, which would otherwise let a
-- role read every recording's chunks, envelopes, probe vectors and context directly. This
-- adds one policy per companion table: a row is visible and writable only when its parent
-- recording is visible to the caller in the collection table, so the collection's own RLS
-- policies (for example one per tenant) govern every table. Idempotent; once used, the
-- enable functions apply it to companion tables created later. Table owners bypass RLS.
CREATE FUNCTION public.morlet_enable_row_security(collection regclass)
RETURNS integer LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; t record; covered integer:=0; cond text; chk text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  FOR t IN SELECT cl.relname FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace
      WHERE n.nspname=s AND cl.relkind='r' AND (cl.relname IN (c||'_chunks',c||'_segments',c||'_envelopes',c||'_ctx',
        c||'_ctx_segments',c||'_ctx_values',c||'_labels',c||'_acq',c||'_acq_channels',c||'_rollups',
        c||'_episodes',c||'_ledger',c||'_kept_summaries',c||'_memory_runs',c||'_time_anchors',c||'_interpretation',c||'_calibration_sets',c||'_calibration_refs',
        c||'_captures',c||'_capture_series',c||'_capture_setups',c||'_cap_indicators') OR (left(cl.relname,length(c)+8)=c||'_probes_' AND substr(cl.relname,length(c)+9) ~ '^[0-9]+$'))
      ORDER BY cl.relname LOOP
    IF t.relname=c||'_captures' THEN
      -- Triggered captures (#688): a capture row follows its acquisition, visible through a visible channel; it is
      -- written after the channels, so writing one needs that too.
      cond:=format('public.morlet_acquisition_has_visible_channel(%L::regclass,%I.acquisition_id)',
        format('%I.%I',s,c||'_acq_channels'),t.relname);
      chk:=cond;
    ELSIF t.relname=c||'_capture_series' THEN
      -- A series has no recording of its own: visible to the role that created it (created_by, set by the database)
      -- and to roles that see one of its captures; only its creator's name can be written.
      cond:=format('%I.created_by=current_user OR EXISTS(SELECT 1 FROM %I.%I k WHERE k.series_id=%I.series_id)',
        t.relname,s,c||'_captures',t.relname);
      chk:=format('%I.created_by=current_user',t.relname);
    ELSIF t.relname=c||'_capture_setups' THEN
      -- A setup is visible through a visible capture that uses it. Inserting one is allowed: the table's check
      -- recomputes the fingerprint from the setup, so a row cannot claim another setup's fingerprint.
      cond:=format('EXISTS(SELECT 1 FROM %I.%I k WHERE k.fingerprint=%I.fingerprint)',s,c||'_captures',t.relname);
      chk:='true';
    ELSIF t.relname=c||'_calibration_sets' THEN
      -- A manifest is indivisible: never disclose a partly visible multi-recording set. Deleting a member recording
      -- cuts its reference (ON DELETE SET NULL), and a later recording under the same ID does not restore it, so
      -- evidence never follows a reused identifier (references are written with the revision and only cut after).
      chk:=format('recording_ids <@ ARRAY(SELECT x.recording_id FROM %s x)',collection);
      cond:=format('%s AND NOT EXISTS(SELECT 1 FROM %I.%I r WHERE r.ref_key=%I.ref_key AND r.live IS NULL
        AND r.recording_id=ANY(%I.recording_ids))',chk,s,c||'_calibration_refs',t.relname,t.relname);
    ELSIF t.relname=c||'_ctx_values' THEN
      cond:=format('EXISTS(SELECT 1 FROM %I.%I x WHERE x.segment_id=%I.segment_id)',s,c||'_ctx_segments',t.relname);
      chk:=cond;
    ELSIF t.relname=c||'_acq' THEN
      -- visible through a visible channel, and to its creator until it has one (inserting an acquisition
      -- precedes its channels)
      -- (the channel lookup runs in a function: the channel policy refers to this table, and a subquery here
      -- would make the policies recursive)
      cond:=format('public.morlet_acquisition_has_visible_channel(%L::regclass,%I.acquisition_id)
        OR public.morlet_inserted_by_current_transaction(%I.xmin)',format('%I.%I',s,c||'_acq_channels'),t.relname,t.relname);
      chk:='true';
    ELSIF t.relname=c||'_memory_runs' THEN
      -- Episodic memory (#438): a run has no recording of its own and may span several, so it is visible to the
      -- role that started it; its ledger rows follow their recordings. Older tables get the column here.
      EXECUTE format('ALTER TABLE %I.%I ADD COLUMN IF NOT EXISTS started_by name NOT NULL DEFAULT current_user',s,t.relname);
      cond:=format('%I.started_by = current_user',t.relname);
      chk:=cond;
    ELSIF t.relname=c||'_acq_channels' THEN
      -- a channel row follows its recording; adding or moving one also needs its acquisition to be visible,
      -- so a recording cannot join another tenant's acquisition by naming its ID (a foreign key is not
      -- an authorization check)
      cond:=format('%I.recording_id = ANY (ARRAY(SELECT x.recording_id FROM %s x))',t.relname,collection);
      chk:=format('%s AND EXISTS(SELECT 1 FROM %I.%I a WHERE a.acquisition_id=%I.acquisition_id)',
        cond,s,c||'_acq',t.relname);
    ELSE
      -- An uncorrelated ARRAY(...) becomes an InitPlan, which keeps scans parallel; a correlated
      -- EXISTS compiled to a parallel-restricted SubPlan and made exact search 3x slower.
      cond:=format('%I.recording_id = ANY (ARRAY(SELECT x.recording_id FROM %s x))',t.relname,collection);
      chk:=cond;
    END IF;
    EXECUTE format('ALTER TABLE %I.%I ENABLE ROW LEVEL SECURITY',s,t.relname);
    EXECUTE format('DROP POLICY IF EXISTS morlet_follows_recording ON %I.%I',s,t.relname);
    EXECUTE format('CREATE POLICY morlet_follows_recording ON %I.%I USING (%s) WITH CHECK (%s)',s,t.relname,cond,chk);
    covered:=covered+1;
  END LOOP;
  RETURN covered;
END $$;

-- Whether morlet_enable_row_security has been applied to this collection.
CREATE FUNCTION public.morlet_row_security_enabled(collection regclass)
RETURNS boolean LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT EXISTS(SELECT 1 FROM pg_policy p JOIN pg_class cl ON cl.oid=p.polrelid
    WHERE p.polname='morlet_follows_recording' AND cl.relnamespace=(SELECT relnamespace FROM pg_class WHERE oid=collection)
      AND cl.relname=(SELECT relname FROM pg_class WHERE oid=collection)||'_chunks')
$$;

CREATE FUNCTION public.morlet_enable_envelopes(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE schema_name text; collection_name text;
BEGIN
  SELECT n.nspname,c.relname INTO schema_name,collection_name
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  EXECUTE format('CREATE TABLE %I.%I (
    recording_id text NOT NULL REFERENCES %I.%I(recording_id) ON DELETE CASCADE,
    window_size integer NOT NULL CHECK(window_size IN (512,1024,2048,4096,8192,16384,32768)),
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    envelope bytea COMPRESSION pglz NOT NULL CHECK(octet_length(envelope)=1+2*((window_size+9)/10) AND get_byte(envelope,0)=1),
    PRIMARY KEY(recording_id,window_size,start_sample))',schema_name,collection_name||'_envelopes',schema_name,collection_name);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
  RETURN format('%I.%I',schema_name,collection_name||'_envelopes')::regclass;
END $$;

CREATE FUNCTION public.morlet_envelope_relation(collection regclass)
RETURNS regclass LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  SELECT to_regclass(format('%I.%I',n.nspname,c.relname||'_envelopes')) INTO rel
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  IF rel IS NULL THEN RAISE EXCEPTION 'envelopes are not enabled for this collection (morlet_enable_envelopes)'; END IF;
  RETURN rel;
END $$;

-- Per-chunk summaries (encoded collections; stored by every collection created with SQL 0.3.5 or later,
-- added to older ones by this function): count, min, max and compensated sums of every stored chunk, 66 bytes in a `summary` column of the chunk table (morlet_core::intervalstats), so
-- interval statistics and overviews read summaries instead of decoding chunks inside the interval.
-- Results are bitwise the same with and without them. Adding the column does not rewrite the table;
-- appends then store each new chunk's summary, and morlet_build_chunk_summaries covers chunks stored
-- before. Summaries follow their chunks' privileges and row-level security.
CREATE FUNCTION public.morlet_enable_chunk_summaries(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'chunk summaries need a collection with encoded chunks'; END IF;
  EXECUTE format('ALTER TABLE %s ADD COLUMN IF NOT EXISTS summary bytea COMPRESSION pglz
    CHECK(summary IS NULL OR (octet_length(summary)=66 AND get_byte(summary,0)=1))',relations.chunks);
  RETURN relations.chunks;
END $$;

-- Writes summaries of up to max_chunks stored chunks of a recording that have none, in start order.
-- Returns the number written; 0 means the recording is covered.
CREATE FUNCTION public.morlet_build_chunk_summaries(collection regclass,recording_id text,
  max_chunks integer DEFAULT 100000)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; written bigint;
BEGIN
  IF max_chunks NOT BETWEEN 1 AND 10000000 THEN RAISE EXCEPTION 'max_chunks must be 1..10000000'; END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.summarized THEN
    RAISE EXCEPTION 'chunk summaries are not enabled for this collection (morlet_enable_chunk_summaries)';
  END IF;
  EXECUTE format('UPDATE %1$s c SET summary=public.morlet_encoded_chunk_summary(c.encoded)
    FROM (SELECT x.start_sample FROM %1$s x WHERE x.recording_id=$1 AND x.summary IS NULL
          ORDER BY x.start_sample LIMIT $2) t
    WHERE c.recording_id=$1 AND c.start_sample=t.start_sample',relations.chunks) USING recording_id,max_chunks;
  GET DIAGNOSTICS written = ROW_COUNT;
  RETURN written;
END $$;

-- Exact roll-ups of chunk summaries (SQL 0.3.6, #219): one row per recording, level and block, holding the exact
-- merge (morlet_core::exactstats) of every chunk that starts in the block. Level L has blocks of 2^(15+5L)
-- samples (level 1: 1,048,576; level 2: 33,554,432; level 3: 1,073,741,824), so each block of a level is 32
-- blocks of the level below. Interval statistics and overviews then read a few roll-ups instead of every chunk
-- summary, with bitwise the same results. Roll-ups need chunk summaries (morlet_enable_chunk_summaries), are
-- built by morlet_build_rollups, survive memory levels 2 and 3 (they hold the same summaries that are kept), and
-- are deleted with the summaries they contain at level 4. They follow their recordings' privileges and row
-- security.
CREATE FUNCTION public.morlet_enable_rollups(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; schema_name text; collection_name text;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.summarized THEN
    RAISE EXCEPTION 'roll-ups need chunk summaries (morlet_enable_chunk_summaries)';
  END IF;
  SELECT n.nspname,c.relname INTO schema_name,collection_name
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  EXECUTE format('CREATE TABLE IF NOT EXISTS %1$I.%2$I (
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    level smallint NOT NULL CHECK(level BETWEEN 1 AND 3),
    block bigint NOT NULL CHECK(block>=0),
    start_sample bigint NOT NULL, end_sample bigint NOT NULL,
    summary bytea COMPRESSION pglz NOT NULL CHECK(get_byte(summary,0)=2),
    CHECK(start_sample>=block<<(15+5*level) AND start_sample<(block+1)<<(15+5*level) AND end_sample>start_sample),
    PRIMARY KEY(recording_id,level,block))',schema_name,collection_name||'_rollups',collection_name);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
  RETURN format('%I.%I',schema_name,collection_name||'_rollups')::regclass;
END $$;

-- The roll-up table of a collection, or NULL when roll-ups are not enabled.
CREATE FUNCTION public.morlet_rollup_relation(collection regclass)
RETURNS regclass LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT to_regclass(format('%I.%I',n.nspname,c.relname||'_rollups'))
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection
$$;

-- Builds the roll-ups of up to max_blocks complete level-1 blocks of a recording after the last one stored, then
-- every level-2 and level-3 block whose 32 blocks below are all stored. A block is complete when the recording
-- has reached its end, so no chunk can start in it any more. A block whose chunks are not all stored (samples
-- forgotten at memory level 4) is not built, and neither are the blocks above it: statistics there come from
-- what is stored, as without roll-ups. Returns the number of roll-ups written; 0 means the recording is covered.
-- Resumable; one builder per recording at a time.
CREATE FUNCTION public.morlet_build_rollups(collection regclass,recording_id text,max_blocks integer DEFAULT 1000)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE roll regclass; relations record; mem record; rec_end bigint; written bigint:=0; n bigint; first bigint;
  last bigint; lvl integer; src text;
BEGIN
  IF max_blocks NOT BETWEEN 1 AND 1000000 THEN RAISE EXCEPTION 'max_blocks must be 1..1000000'; END IF;
  roll:=public.morlet_rollup_relation(collection);
  IF roll IS NULL THEN RAISE EXCEPTION 'roll-ups are not enabled for this collection (morlet_enable_rollups)'; END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  EXECUTE format('SELECT (checkpoint->>''end'')::bigint FROM %s WHERE recording_id=$1',collection)
    INTO rec_end USING recording_id;
  IF rec_end IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-rollup/'||collection::oid||'/'||recording_id,0));
  src:=format('SELECT c.start_sample,c.sample_count,coalesce(c.summary,public.morlet_encoded_chunk_summary(c.encoded)) AS summary
    FROM %s c WHERE c.recording_id=$1',relations.chunks);
  IF mem.kept IS NOT NULL THEN
    src:=src||format(' UNION ALL SELECT k.start_sample,k.sample_count,k.summary FROM %s k WHERE k.recording_id=$1',mem.kept);
  END IF;
  -- Level 1 from chunks: each stored row must start where the one before ends (the first at 0) and be followed by
  -- one that starts where it ends, unless it ends the recording; so a block holds every chunk that starts in it.
  EXECUTE format('SELECT coalesce(max(block)+1,0) FROM %s WHERE recording_id=$1 AND level=1',roll) INTO first USING recording_id;
  last:=least(rec_end/1048576-1,first+max_blocks-1);
  IF last>=first THEN
    EXECUTE format('WITH r AS (SELECT x.start_sample s,x.start_sample+x.sample_count e,x.summary,
          lag(x.start_sample+x.sample_count) OVER w AS pe,lead(x.start_sample) OVER w AS ns
        FROM (%s) x WHERE x.start_sample>=($2<<20)-32768 AND x.start_sample<(($3+1)<<20)+32768 WINDOW w AS (ORDER BY x.start_sample))
      INSERT INTO %s(recording_id,level,block,start_sample,end_sample,summary)
      SELECT $1,1,r.s>>20,min(r.s),max(r.e),public.morlet_rollup_agg(r.summary) FROM r
      WHERE r.s>>20 BETWEEN $2 AND $3
      GROUP BY r.s>>20
      HAVING bool_and((r.pe=r.s OR (r.pe IS NULL AND r.s=0)) AND (r.ns=r.e OR (r.ns IS NULL AND r.e=$4)))
      ON CONFLICT DO NOTHING',src,roll) USING recording_id,first,last,rec_end;
    GET DIAGNOSTICS n = ROW_COUNT; written:=written+n;
  END IF;
  -- Levels 2 and 3 from the level below: a block is built once all 32 blocks below are stored.
  FOR lvl IN 2..3 LOOP
    EXECUTE format('SELECT coalesce(max(block)+1,0) FROM %s WHERE recording_id=$1 AND level=$2',roll)
      INTO first USING recording_id,lvl;
    last:=(rec_end>>(15+5*lvl))-1;
    CONTINUE WHEN last<first;
    EXECUTE format('INSERT INTO %1$s(recording_id,level,block,start_sample,end_sample,summary)
      SELECT $1,$2,x.block>>5,min(x.start_sample),max(x.end_sample),public.morlet_rollup_agg(x.summary)
      FROM %1$s x WHERE x.recording_id=$1 AND x.level=$2-1 AND x.block BETWEEN $3*32 AND $4*32+31
      GROUP BY x.block>>5 HAVING count(*)=32
      ON CONFLICT DO NOTHING',roll) USING recording_id,lvl,first,last;
    GET DIAGNOSTICS n = ROW_COUNT; written:=written+n;
  END LOOP;
  RETURN written;
END $$;

-- Builds envelopes for complete windows on the grid start_sample = k*stride,
-- resuming after the last stored window of this size. At most max_windows per
-- call, so long recordings can be built in bounded transactions. Returns the
-- number of rows written; 0 means the recording is up to date. Windows the builder
-- skips under episodic memory (out of search, or samples removed) are not written
-- and not counted (#488): they cannot be built, so they are not work.
CREATE FUNCTION public.morlet_build_envelopes(collection regclass,recording_id text,
  window_size integer DEFAULT 4096,stride integer DEFAULT 2048,max_windows integer DEFAULT 10000)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; recording_end bigint; s bigint; last bigint; written bigint:=0; probes regclass; vschema text;
  rels record; n integer; hi bigint; mem record; sup boolean:=false; skip boolean; k integer; w bigint; done bigint;
BEGIN
  IF window_size NOT IN (512,1024,2048,4096,8192,16384,32768) OR stride NOT BETWEEN 1 AND 32768
    OR max_windows NOT BETWEEN 1 AND 1000000 THEN
    RAISE EXCEPTION 'window_size must be a power of two in 512..32768, stride 1..32768, max_windows 1..1000000';
  END IF;
  rel:=public.morlet_envelope_relation(collection);
  -- With probe search enabled for this window size, each new envelope's vector row is
  -- written in the same transaction (morlet_enable_envelope_probes).
  probes:=public.morlet_envelope_probe_relation(collection,window_size);
  IF probes IS NOT NULL THEN
    SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
  END IF;
  EXECUTE format('SELECT (checkpoint->>''end'')::bigint FROM %s WHERE recording_id=$1',collection)
    INTO recording_end USING recording_id;
  IF recording_end IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  -- One builder per recording and window size at a time (#225): the stride check and the inserts below run
  -- after any concurrent builder committed, so two incompatible grids cannot both commit, and an identical
  -- concurrent build resumes after the other's windows. (READ COMMITTED: later statements see its rows.)
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-env/'||collection::oid||'/'||recording_id||'/'||window_size,0));
  EXECUTE format('SELECT max(start_sample) FROM %s WHERE recording_id=$1 AND window_size=$2',rel)
    INTO last USING recording_id,window_size;
  -- The grid starts at 0 and its stride is fixed by the first build: the smallest positive stored start
  -- is the stride in use. Building on with another stride would report completion without the requested
  -- windows, or mix two grids, so it is an error.
  SELECT * INTO rels FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  EXECUTE format('SELECT start_sample FROM %s WHERE recording_id=$1 AND window_size=$2 AND start_sample>0
    ORDER BY start_sample LIMIT 1',rel) INTO hi USING recording_id,window_size;
  IF hi IS NOT NULL AND hi<>stride THEN
    -- Episodic memory removes windows (level 1 and up), the first ones included (#441). The stored windows are
    -- still this stride's grid when every one of them lies on it and every grid position without a window up to
    -- the last one is a position the builder itself skips (out of search, or samples removed). Another stride's
    -- grid always leaves such a position unexplained.
    sup:=false;
    IF mem.episodes IS NOT NULL THEN
      EXECUTE format('WITH w AS (SELECT start_sample AS st,lag(start_sample,1,0::bigint) OVER (ORDER BY start_sample) AS prev
            FROM %1$s WHERE recording_id=$1 AND window_size=$2),
          gap AS (SELECT g FROM w,generate_series(w.prev+$3,w.st-$3,$3) g)
        SELECT bool_and(w.st%%$3=0) AND NOT EXISTS (SELECT 1 FROM gap WHERE NOT (
            (coalesce(int8range(g,g+$2) <@ (SELECT range_agg(int8range(o.start_sample,o.end_sample)) FROM %2$s o
               WHERE o.recording_id=$1 AND o.level>=1 AND o.start_sample<g+$2 AND o.end_sample>g),false)
             AND NOT EXISTS (SELECT 1 FROM %2$s o WHERE o.recording_id=$1 AND o.level=0
               AND o.start_sample<g+$2 AND o.end_sample>g))
            OR coalesce((SELECT sum(least(c.start_sample+c.sample_count,g+$2)-greatest(c.start_sample,g)) FROM %3$s c
               WHERE c.recording_id=$1 AND c.start_sample<g+$2 AND c.start_sample+c.sample_count>g
                 AND c.start_sample>g-32768),0)<$2))
        FROM w',rel,mem.episodes,rels.chunks) INTO sup USING recording_id,window_size,stride;
    END IF;
    IF NOT coalesce(sup,false) THEN
      RAISE EXCEPTION 'envelopes of window % for recording % were built with stride %, not %',window_size,recording_id,hi,stride
        USING HINT='Keep the stride, or delete this recording''s envelopes of this window size and build again.';
    END IF;
    sup:=false;
  END IF;
  s:=CASE WHEN last IS NULL THEN 0 ELSE (last/stride+1)*stride END;
  -- Encoded collections: batches of up to 256 windows from chunks decoded once
  -- (morlet_envelopes_from_chunks); the bytes equal the per-window path below.
  WHILE rels.encoded AND s+window_size<=recording_end AND written<max_windows LOOP
    n:=least(max_windows-written,256,(recording_end-window_size-s)/stride+1);
    hi:=s+(n-1)::bigint*stride+window_size;
    -- Episodic memory: windows inside an episode at level 1 or more are not built (not searchable), nor windows
    -- touching samples removed at level 2 or more; such batches are built window by window.
    IF mem.episodes IS NOT NULL THEN
      EXECUTE format('SELECT EXISTS (SELECT 1 FROM %s o WHERE o.recording_id=$1 AND o.level>=1
        AND o.start_sample<$3 AND o.end_sample>$2)',mem.episodes) INTO sup USING recording_id,s,hi;
    END IF;
    -- A batch without any stored sample (removed at level 2 or more, or never stored) has nothing to build.
    IF sup THEN
      EXECUTE format('SELECT NOT EXISTS (SELECT 1 FROM %s c WHERE c.recording_id=$1 AND c.start_sample<$3
        AND c.start_sample+c.sample_count>$2 AND c.start_sample>$2-32768)',rels.chunks) INTO skip USING recording_id,s,hi;
    END IF;
    done:=0;
    IF sup AND skip THEN
      NULL;
    ELSIF sup THEN
      FOR k IN 0..n-1 LOOP
        w:=s+k::bigint*stride;
        -- Same rule as morlet_set_level: a window is not searchable when episodes at level 1 or more cover it
        -- completely and no episode at level 0 overlaps it; and it cannot be built when samples are missing.
        EXECUTE format('SELECT (coalesce(int8range($2,$2+$3) <@ (SELECT range_agg(int8range(o.start_sample,o.end_sample))
              FROM %1$s o WHERE o.recording_id=$1 AND o.level>=1 AND o.start_sample<$2+$3 AND o.end_sample>$2),false)
            AND NOT EXISTS (SELECT 1 FROM %1$s o WHERE o.recording_id=$1 AND o.level=0
              AND o.start_sample<$2+$3 AND o.end_sample>$2))
          OR coalesce((SELECT sum(least(c.start_sample+c.sample_count,$2+$3)-greatest(c.start_sample,$2)) FROM %2$s c
              WHERE c.recording_id=$1 AND c.start_sample<$2+$3 AND c.start_sample+c.sample_count>$2
                AND c.start_sample>$2-32768),0)<$3',mem.episodes,rels.chunks)
          INTO skip USING recording_id,w,window_size;
        IF NOT skip THEN
          EXECUTE format('INSERT INTO %s(recording_id,window_size,start_sample,envelope)
            SELECT $1,$2,$3,public.morlet_envelope_encode(i.samples)
            FROM public.morlet_read_interval($4,$1,$3,$3+$2) i ON CONFLICT DO NOTHING',rel)
            USING recording_id,window_size,w,collection;
          done:=done+1;
          -- As on the batch path: probe search may have been enabled while this insert waited for its lock (#722).
          IF probes IS NULL THEN
            probes:=public.morlet_envelope_probe_relation(collection,window_size);
            IF probes IS NOT NULL THEN
              SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
            END IF;
          END IF;
          IF probes IS NOT NULL THEN
            EXECUTE format('INSERT INTO %s SELECT recording_id,window_size,start_sample,public.morlet_envelope_decode(envelope)::%I.halfvec
              FROM %s WHERE recording_id=$1 AND window_size=$2 AND start_sample=$3 ON CONFLICT DO NOTHING',probes,vschema,rel)
              USING recording_id,window_size,w;
          END IF;
        END IF;
      END LOOP;
    ELSE
      EXECUTE format('WITH c AS (SELECT array_agg(c.encoded ORDER BY c.start_sample) enc,
          array_agg(c.start_sample ORDER BY c.start_sample) st
          FROM %s c WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample+c.sample_count>$2)
        INSERT INTO %s(recording_id,window_size,start_sample,envelope)
        SELECT $1,$4,$2+(w.k-1)*$5,w.envelope
        FROM c, unnest(public.morlet_envelopes_from_chunks(c.enc,c.st,$2,$3,$4,$5,$6)) WITH ORDINALITY w(envelope,k)
        ON CONFLICT DO NOTHING',rels.chunks,rel)
        USING recording_id,s,hi,window_size,stride,n;
      -- Probe search may have been enabled by a transaction that committed while this insert waited
      -- for its lock; re-check so that these windows get their vector rows (no lasting probe_backlog).
      IF probes IS NULL THEN
        probes:=public.morlet_envelope_probe_relation(collection,window_size);
        IF probes IS NOT NULL THEN
          SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
        END IF;
      END IF;
      IF probes IS NOT NULL THEN
        EXECUTE format('INSERT INTO %s SELECT recording_id,window_size,start_sample,public.morlet_envelope_decode(envelope)::%I.halfvec
          FROM %s WHERE recording_id=$1 AND window_size=$2 AND start_sample BETWEEN $3 AND $4 ON CONFLICT DO NOTHING',probes,vschema,rel)
          USING recording_id,window_size,s,s+(n-1)::bigint*stride;
      END IF;
      done:=n;
    END IF;
    written:=written+done;
    s:=s+n::bigint*stride;
  END LOOP;
  -- Legacy float8[] collections: one window at a time.
  WHILE NOT rels.encoded AND s+window_size<=recording_end AND written<max_windows LOOP
    EXECUTE format('INSERT INTO %s(recording_id,window_size,start_sample,envelope)
      SELECT $1,$2,$3,public.morlet_envelope_encode(i.samples)
      FROM public.morlet_read_interval($4,$1,$3,$3+$2) i ON CONFLICT DO NOTHING',rel)
      USING recording_id,window_size,s,collection;
    -- Probe search may have been enabled by a transaction that committed while this insert waited
    -- for its lock; re-check so that these windows get their vector rows (no lasting probe_backlog).
    IF probes IS NULL THEN
      probes:=public.morlet_envelope_probe_relation(collection,window_size);
      IF probes IS NOT NULL THEN
        SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
      END IF;
    END IF;
    IF probes IS NOT NULL THEN
      EXECUTE format('INSERT INTO %s SELECT recording_id,window_size,start_sample,public.morlet_envelope_decode(envelope)::%I.halfvec
        FROM %s WHERE recording_id=$1 AND window_size=$2 AND start_sample=$3 ON CONFLICT DO NOTHING',probes,vschema,rel)
        USING recording_id,window_size,s;
    END IF;
    written:=written+1;
    s:=s+stride;
  END LOOP;
  RETURN written;
END $$;

-- Exact scan of every eligible stored envelope (same rate, channel, unit and
-- window; metadata containment), scored in Rust against the query's
-- full-precision envelope. Lag tolerance is a fraction of the envelope length
-- (0.075 reproduces the evaluated +/-30 envelope samples at 4096-sample windows). Above max_candidates the
-- call fails rather than sampling. Source exclusion uses the optional
-- exclude_* arguments (NULL disables it). Overlapping windows of one recording
-- are suppressed greedily in rank order before top_k.
-- The scan is one statement fetching the best m rows into arrays (not a cursor
-- loop), so PostgreSQL can run it with parallel workers. Suppression then walks
-- those rows; if it uses them up before top_k survive while more candidates
-- remain, the statement is repeated with 4x m. Results equal a full ordered scan.
-- Recording start time in nanoseconds since 1970 from its metadata: `start_ns` (exact, as the Python SDK
-- writes it), else the first of `start`, `starttime`, `start_time` (ISO 8601, as the importers write it),
-- as the SDK and the MCP server read it; NULL when none is present and valid.
CREATE FUNCTION public.morlet_recording_start_ns(metadata jsonb) RETURNS numeric
-- PL/pgSQL, not SQL: an inlined SQL CASE can have its casts folded at plan time (PostgreSQL 18) before the
-- validity test runs.
LANGUAGE plpgsql STABLE PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE v text;
BEGIN
  IF pg_input_is_valid(metadata->>'start_ns','numeric') THEN RETURN (metadata->>'start_ns')::numeric; END IF;
  v:=coalesce(nullif(metadata->>'start',''),nullif(metadata->>'starttime',''),nullif(metadata->>'start_time',''));
  IF pg_input_is_valid(v,'timestamptz') THEN RETURN extract(epoch FROM v::timestamptz)*1000000000; END IF;
  RETURN NULL;
END $$;

-- A sample rate as the exact fraction the user meant (#343). Rates are float8, and 1/60 Hz is not exactly a float;
-- computing with float8::numeric (15 digits: 0.0166666666666667, above 1/60) put a time exactly at a sample instant
-- on the next sample. The rate's shortest decimal (float8::text) is read as the simplest fraction within 4e-16 of
-- it whose denominator is at most 10^6 (1/60, 1/7, 2/3), else as that exact decimal (12345.678901234); a decimal
-- with at most 6 places (25600, 0.5) is read as written without searching.
CREATE FUNCTION public.morlet_rate_ratio(sample_rate_hz float8,OUT num numeric,OUT den numeric)
LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE x numeric; a numeric; q numeric; h0 numeric:=0; h1 numeric:=1; k0 numeric:=1; k1 numeric:=0; t numeric;
BEGIN
  IF NOT (sample_rate_hz>0 AND sample_rate_hz<'Infinity') THEN
    RAISE EXCEPTION 'sample rate must be positive and finite';
  END IF;
  x:=sample_rate_hz::text::numeric;
  IF x=trunc(x) THEN                         -- an integer rate (25600, 64000)
    num:=trunc(x); den:=1;
    RETURN;
  END IF;
  IF scale(x)<=6 THEN                        -- a short decimal (25600, 44100, 0.5) is its own exact fraction
    den:=power(10::numeric,scale(x))::numeric(1000,0);
    num:=(x*den)::numeric(1000,0);
    RETURN;
  END IF;
  a:=x;
  FOR i IN 1..64 LOOP
    q:=floor(a);
    t:=h1; h1:=q*h1+h0; h0:=t;
    t:=k1; k1:=q*k1+k0; k0:=t;
    EXIT WHEN k1>1000000;
    IF abs(h1/k1-x)<=x*0.0000000000000004 THEN
      num:=h1; den:=k1;
      RETURN;
    END IF;
    EXIT WHEN a=q;
    a:=1/(a-q);
  END LOOP;
  den:=power(10::numeric,scale(x))::numeric(1000,0);
  num:=(x*den)::numeric(1000,0);
END $$;

-- The first sample at or after (round_up) or the last sample at or before a time, ns after sample 0: exactly
-- ceil/floor(ns * num / (den * 1e9)) for the rate's fraction num/den. The quotient is computed in numeric and then
-- corrected by the exact products, so rounding in the division cannot move a boundary.
CREATE FUNCTION public.morlet_ns_to_samples(ns numeric,sample_rate_hz float8,round_up boolean)
RETURNS numeric LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE r record; a numeric; b numeric; k numeric;
BEGIN
  SELECT * INTO r FROM public.morlet_rate_ratio(sample_rate_hz);
  a:=ns*r.num; b:=r.den*1000000000;
  IF round_up THEN
    k:=ceil(a/b);
    RETURN CASE WHEN (k-1)*b>=a THEN k-1 WHEN k*b<a THEN k+1 ELSE k END;
  END IF;
  k:=floor(a/b);
  RETURN CASE WHEN (k+1)*b<=a THEN k+1 WHEN k*b>a THEN k-1 ELSE k END;
END $$;

-- The time of a sample in ns after sample 0 (exact for decimal rates and for fractions with a terminating decimal).
CREATE FUNCTION public.morlet_samples_to_ns(samples numeric,sample_rate_hz float8)
RETURNS numeric LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE r record;
BEGIN
  SELECT * INTO r FROM public.morlet_rate_ratio(sample_rate_hz);
  RETURN samples*1000000000*r.den/r.num;
END $$;

-- Time filters of the search functions as per-recording window-start bounds: windows of `window_size`
-- samples of an eligible recording whose whole span lies in [from_ns, to_ns) start in [lo, hi]. Recordings
-- without a start time (morlet_recording_start_ns) have no row, so time filters exclude them.
CREATE FUNCTION public.morlet_time_bounds(collection regclass,sample_rate_hz float8,channel text,unit text,
  metadata_filter jsonb,window_size integer,from_ns numeric,to_ns numeric)
RETURNS TABLE(recording_id text,lo bigint,hi bigint)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  RETURN QUERY EXECUTE format('SELECT x.recording_id,x.lo,x.hi FROM (
      SELECT r.recording_id,
        CASE WHEN $5 IS NULL THEN 0 ELSE greatest(0,CASE WHEN (w.klo-1)*w.b>=w.alo THEN w.klo-1 WHEN w.klo*w.b<w.alo THEN w.klo+1 ELSE w.klo END) END::bigint AS lo,
        CASE WHEN $6 IS NULL THEN 9223372036854775807 ELSE least(9223372036854775807,
          CASE WHEN (w.khi+1)*w.b<=w.ahi THEN w.khi+1 WHEN w.khi*w.b>w.ahi THEN w.khi-1 ELSE w.khi END-$7) END::bigint AS hi
      FROM (SELECT c.recording_id,c.sample_rate_hz,public.morlet_recording_start_ns(c.metadata) AS t FROM %s c
            WHERE c.sample_rate_hz=$1 AND c.channel=$2 AND c.unit=$3 AND c.metadata @> $4) r
        CROSS JOIN public.morlet_rate_ratio($1) q
        CROSS JOIN LATERAL (SELECT v.alo,v.ahi,v.b,ceil(v.alo/v.b) AS klo,floor(v.ahi/v.b) AS khi FROM (SELECT
          ($5-r.t)*q.num AS alo,($6-r.t)*q.num AS ahi,q.den*1000000000 AS b) v) w
      WHERE r.t IS NOT NULL) x WHERE x.hi>=x.lo',collection)
    USING sample_rate_hz,channel,unit,metadata_filter,from_ns,to_ns,window_size;
END $$;

-- Nanoseconds since 1970 of a timestamp (microsecond precision), for the search time filters.
CREATE FUNCTION public.morlet_time_ns(t timestamptz) RETURNS numeric
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT extract(epoch FROM t)*1000000000
$$;

-- Upper time bound for before_only: the start of the query interval in its recording's time.
CREATE FUNCTION public.morlet_before_ns(metadata jsonb,sample_rate_hz float8,interval_start bigint) RETURNS numeric
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE t numeric:=public.morlet_recording_start_ns(metadata);
BEGIN
  IF t IS NULL THEN
    RAISE EXCEPTION 'before_only needs the query recording''s start time (metadata start_ns or start)';
  END IF;
  RETURN t+public.morlet_samples_to_ns(interval_start,sample_rate_hz);
END $$;

-- Raises when more windows are eligible than max_candidates; returns the count otherwise.
CREATE FUNCTION public.morlet_check_candidates(candidates bigint,max_candidates integer) RETURNS bigint
LANGUAGE plpgsql STABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
BEGIN
  IF candidates>max_candidates THEN
    RAISE EXCEPTION '% windows are eligible, more than max_candidates (%)',candidates,max_candidates
      USING HINT=format('Pass max_candidates => %s, narrow the metadata filter, or enable probe search '
        '(morlet_enable_envelope_probes) and use morlet_search_similar.',candidates);
  END IF;
  RETURN candidates;
END $$;

-- Whether the window [start_sample, end_sample) of recording_id overlaps one of the ranges (ids[i], [lo[i], hi[i]))
-- (#384). A whole recording is the range [0, 9223372036854775807).
CREATE FUNCTION public.morlet_in_ranges(recording_id text,start_sample bigint,end_sample bigint,ids text[],
  lo bigint[],hi bigint[])
RETURNS boolean LANGUAGE sql IMMUTABLE PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT EXISTS(SELECT 1 FROM unnest(ids,lo,hi) x(r,l,h) WHERE x.r=recording_id AND end_sample>x.l AND start_sample<x.h)
$$;

CREATE FUNCTION public.morlet_envelope_ranked(collection regclass,query_samples float8[],query_rate_hz float8,
  query_channel text,query_unit text,metadata_filter jsonb,top_k integer,max_lag_fraction float8,
  suppress_overlaps boolean,max_candidates integer,
  exclude_recording_id text,exclude_start bigint,exclude_end bigint,time_from_ns numeric,time_to_ns numeric,
  exclude_ids text[] DEFAULT NULL,exclude_starts bigint[] DEFAULT NULL,exclude_ends bigint[] DEFAULT NULL)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; width integer; query_envelope float8[]; lag integer; candidates bigint; m bigint;
  ids text[]; starts bigint[]; ends bigint[]; dists float8[]; metas jsonb[]; n integer; i integer;
  picked integer[]; idx integer; blocked boolean; screened boolean; kept jsonb;
  b_ids text[]; b_lo bigint[]; b_hi bigint[]; tjoin text:=''; xclause text:=''; whole text[];
BEGIN
  IF collection IS NULL OR query_samples IS NULL OR query_channel IS NULL OR query_unit IS NULL THEN
    RAISE EXCEPTION 'collection, query samples, channel and unit must not be NULL';
  END IF;
  IF top_k IS NULL OR top_k NOT BETWEEN 1 AND 100 OR metadata_filter IS NULL OR jsonb_typeof(metadata_filter)<>'object'
    OR max_lag_fraction IS NULL OR NOT (max_lag_fraction BETWEEN 0 AND 0.5) OR max_candidates IS NULL OR max_candidates<1
    OR query_rate_hz IS NULL OR suppress_overlaps IS NULL THEN
    RAISE EXCEPTION 'invalid top_k, metadata filter, max_lag_fraction (0..0.5) or max_candidates';
  END IF;
  rel:=public.morlet_envelope_relation(collection);
  width:=cardinality(query_samples);
  query_envelope:=public.morlet_envelope(query_samples);
  lag:=floor(max_lag_fraction*cardinality(query_envelope));
  -- Time filters become per-recording window-start bounds, joined as a relation (keeps the scan parallel).
  IF time_from_ns IS NOT NULL OR time_to_ns IS NOT NULL THEN
    SELECT coalesce(array_agg(b.recording_id),'{}'),coalesce(array_agg(b.lo),'{}'),coalesce(array_agg(b.hi),'{}')
      INTO b_ids,b_lo,b_hi
      FROM public.morlet_time_bounds(collection,query_rate_hz,query_channel,query_unit,metadata_filter,width,
        time_from_ns,time_to_ns) b;
    tjoin:=' JOIN unnest($%1$s::text[],$%2$s::bigint[],$%3$s::bigint[]) b(rid,lo,hi) ON b.rid=e.recording_id AND e.start_sample BETWEEN b.lo AND b.hi';
  END IF;
  -- Further excluded sample ranges (morlet_search_similar_excluding, #384), only in the statements when given, so
  -- searches without them run the same statements as before. They are part of the scan's condition, so excluded
  -- windows are neither scanned for scoring nor counted against max_candidates, as in probe search's routing.
  -- Recordings excluded whole are a plain comparison; other ranges are checked per window.
  IF exclude_ids IS NOT NULL THEN
    whole:=ARRAY(SELECT x.r FROM unnest(exclude_ids,exclude_starts,exclude_ends) x(r,l,h)
      WHERE x.l<=0 AND x.h=9223372036854775807);
    SELECT coalesce(array_agg(x.r),'{}'),coalesce(array_agg(x.l),'{}'),coalesce(array_agg(x.h),'{}')
      INTO exclude_ids,exclude_starts,exclude_ends FROM unnest(exclude_ids,exclude_starts,exclude_ends) x(r,l,h)
      WHERE NOT (x.l<=0 AND x.h=9223372036854775807);
    IF cardinality(whole)>0 THEN xclause:=format(' AND e.recording_id<>ALL(%L::text[])',whole); END IF;
    IF cardinality(exclude_ids)>0 THEN
      xclause:=xclause||' AND NOT public.morlet_in_ranges(e.recording_id,e.start_sample,e.start_sample+e.window_size,$%1$s,$%2$s,$%3$s)';
    END IF;
  END IF;
  -- Screened path (default): a parallel aggregate bounds every eligible window's distance in float32 and
  -- keeps each window that could be among the m nearest (morlet_core::envelope_screen); only those are
  -- scored by morlet_envelope_distance, sorted and cut as in the full path, so results are identical. The
  -- same scan counts the eligible windows for the max_candidates check, which raises before any window is
  -- scored; once a scan has seen more than max_candidates windows it stops screening and only counts.
  -- SET morlet.exact_screen = off scores every eligible window (the previous path), and so does a
  -- query too large to prepare for screening (window 32768 from lag fraction 0.1, 16384 at 0.5).
  screened:=coalesce(current_setting('morlet.exact_screen',true),'on')<>'off'
    AND public.morlet_envelope_screen_supported(cardinality(query_envelope),lag);
  IF NOT screened THEN
    EXECUTE format('SELECT count(*) FROM %s e JOIN %s r ON r.recording_id=e.recording_id%s
      WHERE e.window_size=$1 AND r.sample_rate_hz=$2 AND r.channel=$3 AND r.unit=$4 AND r.metadata @> $5%s',rel,collection,
      format(tjoin,6,7,8),format(xclause,9,10,11))
      INTO candidates USING width,query_rate_hz,query_channel,query_unit,metadata_filter,b_ids,b_lo,b_hi,
        exclude_ids,exclude_starts,exclude_ends;
    PERFORM public.morlet_check_candidates(candidates,max_candidates);
  END IF;
  m:=CASE WHEN suppress_overlaps THEN greatest(200,20*top_k) ELSE top_k END;
  LOOP
    IF screened THEN
      -- Screen and count in one scan, refuse over budget, and only then score the kept windows (#279): the
      -- budget check never waits for scoring.
      EXECUTE format('SELECT count(*),public.morlet_envelope_screen(e.envelope,e.recording_id,
            e.start_sample,public.morlet_float8_le_bytes($6),$7,$8::integer,$9::bigint)
            FILTER (WHERE $10::text IS NULL OR e.recording_id<>$10 OR e.start_sample+e.window_size<=$11 OR e.start_sample>=$12)
          FROM %1$s e JOIN %2$s r ON r.recording_id=e.recording_id%3$s
          WHERE e.window_size=$1 AND r.sample_rate_hz=$2 AND r.channel=$3 AND r.unit=$4 AND r.metadata @> $5%4$s',
          rel,collection,format(tjoin,13,14,15),format(xclause,16,17,18))
        INTO candidates,kept
        USING width,query_rate_hz,query_channel,query_unit,metadata_filter,query_envelope,lag,m,max_candidates,
          exclude_recording_id,exclude_start,exclude_end,b_ids,b_lo,b_hi,exclude_ids,exclude_starts,exclude_ends;
      PERFORM public.morlet_check_candidates(candidates,max_candidates);
      EXECUTE format('WITH k AS (SELECT x->>0 AS recording_id,(x->>1)::bigint AS start_sample FROM jsonb_array_elements($4) x)
        SELECT array_agg(s.recording_id ORDER BY s.o),array_agg(s.start_sample ORDER BY s.o),
          array_agg(s.end_sample ORDER BY s.o),array_agg(s.distance ORDER BY s.o),array_agg(s.metadata ORDER BY s.o)
        FROM (SELECT t.*,row_number() OVER (ORDER BY t.distance,t.recording_id,t.start_sample) AS o FROM (
          SELECT e.recording_id,e.start_sample,e.start_sample+e.window_size AS end_sample,
            public.morlet_envelope_distance($2,e.envelope,$3) AS distance,r.metadata
          FROM k JOIN %1$s e ON e.recording_id=k.recording_id AND e.window_size=$1 AND e.start_sample=k.start_sample
          JOIN %2$s r ON r.recording_id=e.recording_id
          ORDER BY distance,e.recording_id,e.start_sample LIMIT $5) t) s',rel,collection)
        INTO ids,starts,ends,dists,metas
        USING width,query_envelope,lag,coalesce(kept,'[]'::jsonb),m;
    ELSE
    EXECUTE format('SELECT array_agg(s.recording_id ORDER BY s.o),array_agg(s.start_sample ORDER BY s.o),
        array_agg(s.end_sample ORDER BY s.o),array_agg(s.distance ORDER BY s.o),array_agg(s.metadata ORDER BY s.o)
      FROM (SELECT t.*,row_number() OVER (ORDER BY t.distance,t.recording_id,t.start_sample) AS o FROM (
        SELECT e.recording_id,e.start_sample,e.start_sample+e.window_size AS end_sample,
          public.morlet_envelope_distance($6,e.envelope,$7) AS distance,r.metadata
        FROM %s e JOIN %s r ON r.recording_id=e.recording_id%s
        WHERE e.window_size=$1 AND r.sample_rate_hz=$2 AND r.channel=$3 AND r.unit=$4 AND r.metadata @> $5
          AND ($8::text IS NULL OR e.recording_id<>$8 OR e.start_sample+e.window_size<=$9 OR e.start_sample>=$10)%4$s
        ORDER BY distance,e.recording_id,e.start_sample LIMIT $11) t) s',rel,collection,format(tjoin,12,13,14),
        format(xclause,15,16,17))
      INTO ids,starts,ends,dists,metas
      USING width,query_rate_hz,query_channel,query_unit,metadata_filter,query_envelope,lag,
        exclude_recording_id,exclude_start,exclude_end,m,b_ids,b_lo,b_hi,exclude_ids,exclude_starts,exclude_ends;
    END IF;
    n:=coalesce(cardinality(ids),0);
    picked:=ARRAY[]::integer[];
    FOR i IN 1..n LOOP
      blocked:=false;
      IF suppress_overlaps THEN
        FOREACH idx IN ARRAY picked LOOP
          IF ids[idx]=ids[i] AND starts[idx]<ends[i] AND ends[idx]>starts[i] THEN
            blocked:=true; EXIT;
          END IF;
        END LOOP;
      END IF;
      CONTINUE WHEN blocked;
      picked:=picked||i;
      EXIT WHEN cardinality(picked)=top_k;
    END LOOP;
    EXIT WHEN cardinality(picked)=top_k OR n<m;
    m:=m*4;
  END LOOP;
  RETURN QUERY SELECT ids[p],starts[p],ends[p],dists[p],metas[p] FROM unnest(picked) WITH ORDINALITY u(p,k) ORDER BY k;
END $$;

CREATE FUNCTION public.morlet_search_envelopes(collection regclass,query_samples float8[],query_rate_hz float8,
  query_channel text,query_unit text,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,suppress_overlaps boolean DEFAULT true,max_candidates integer DEFAULT 1000000,
  time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE sql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT * FROM public.morlet_envelope_ranked(collection,query_samples,query_rate_hz,query_channel,query_unit,
    metadata_filter,top_k,max_lag_fraction,suppress_overlaps,max_candidates,NULL,NULL,NULL,
    public.morlet_time_ns(time_from),public.morlet_time_ns(time_to))
$$;

-- Query by a stored interval. With exclude_source, windows overlapping the
-- source interval in its own recording are not returned. Time filters (SQL 0.3.3) keep windows whose span
-- lies in [time_from, time_to); before_only keeps windows that end before the query interval starts. Both
-- use recording start times from the metadata (morlet_recording_start_ns) and exclude recordings without.
CREATE FUNCTION public.morlet_search_envelope_interval(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 1000000,time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,
  before_only boolean DEFAULT false)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; to_ns numeric;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
    OR exclude_source IS NULL OR before_only IS NULL THEN
    RAISE EXCEPTION 'only time_from and time_to may be NULL';
  END IF;
  SELECT * INTO source FROM public.morlet_read_interval(collection,source_recording_id,interval_start,interval_end);
  to_ns:=public.morlet_time_ns(time_to);
  IF before_only THEN
    to_ns:=least(to_ns,public.morlet_before_ns(source.metadata,source.sample_rate_hz,interval_start));
  END IF;
  RETURN QUERY SELECT * FROM public.morlet_envelope_ranked(collection,source.samples,source.sample_rate_hz,
    source.channel,source.unit,metadata_filter,top_k,max_lag_fraction,suppress_overlaps,max_candidates,
    CASE WHEN exclude_source THEN source_recording_id END,interval_start,interval_end,
    public.morlet_time_ns(time_from),to_ns);
END $$;

-- Why a stored window scored as it did against a stored query interval (#573, experimental). Only the pair asked for, by
-- the scorer's own arithmetic; ranking and stored data are untouched. Contributions explain the similarity score, not a
-- fault's cause, and normalized envelopes say nothing about amplitude: the raw statistics are reported beside them, and
-- are NULL with match_raw_status 'unavailable' where the match's raw chunks were removed or are hidden from this role.
CREATE FUNCTION public.morlet_explain_match(collection regclass,query_recording_id text,query_start bigint,query_end bigint,
  match_recording_id text,match_start bigint,max_lag_fraction float8 DEFAULT 0.075,contribution_bins integer DEFAULT 32,
  include_envelopes boolean DEFAULT false)
RETURNS TABLE(representation text,window_size integer,step_samples integer,distance float8,lag_steps integer,
  lag_samples bigint,max_lag_steps integer,zero_lag_correlation float8,best_correlation float8,overlap_steps integer,
  envelope_steps integer,bin_start integer[],bin_end integer[],contributions float8[],contribution_residual float8,
  query_envelope float8[],stored_envelope float8[],query_stats float8[],match_stats float8[],match_raw_status text)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE src record; m record; rel record; env regclass; qe float8[]; width integer; allowed integer; stored bytea; raw bigint;
  qs float8[]; ms float8[];
BEGIN
  IF collection IS NULL OR query_recording_id IS NULL OR query_start IS NULL OR query_end IS NULL
    OR match_recording_id IS NULL OR match_start IS NULL OR include_envelopes IS NULL THEN
    RAISE EXCEPTION 'collection, the query interval, the match and include_envelopes must not be NULL'
      USING ERRCODE='invalid_parameter_value';
  END IF;
  IF max_lag_fraction IS NULL OR NOT (max_lag_fraction BETWEEN 0 AND 0.5) OR contribution_bins IS NULL
    OR contribution_bins NOT BETWEEN 1 AND 1024 THEN
    RAISE EXCEPTION 'max_lag_fraction must be in 0..0.5 and contribution_bins in 1..1024'
      USING ERRCODE='invalid_parameter_value';
  END IF;
  IF query_end-query_start NOT IN (512,1024,2048,4096,8192,16384,32768) THEN
    RAISE EXCEPTION 'the query interval must be a stored window size: a power of two in 512..32768 samples'
      USING ERRCODE='invalid_parameter_value';
  END IF;
  env:=public.morlet_envelope_relation(collection);
  SELECT * INTO src FROM public.morlet_read_interval(collection,query_recording_id,query_start,query_end);
  width:=cardinality(src.samples);
  qe:=public.morlet_envelope(src.samples);
  allowed:=floor(max_lag_fraction*cardinality(qe));
  EXECUTE format('SELECT t.sample_rate_hz,t.channel,t.unit FROM %s t WHERE t.recording_id=$1',collection) INTO m
    USING match_recording_id;
  IF m.sample_rate_hz IS NULL THEN
    RAISE EXCEPTION 'recording % does not exist or is not visible',match_recording_id USING ERRCODE='no_data_found';
  END IF;
  IF (m.sample_rate_hz,m.channel,m.unit) IS DISTINCT FROM (src.sample_rate_hz,src.channel,src.unit) THEN
    RAISE EXCEPTION 'recording % is not comparable with the query: rate, channel and unit must be equal',match_recording_id
      USING ERRCODE='invalid_parameter_value';
  END IF;
  EXECUTE format('SELECT e.envelope FROM %s e WHERE e.recording_id=$1 AND e.window_size=$2 AND e.start_sample=$3',env)
    INTO stored USING match_recording_id,width,match_start;
  IF stored IS NULL THEN
    RAISE EXCEPTION 'no stored envelope of % samples at sample % of recording %',width,match_start,match_recording_id
      USING ERRCODE='no_data_found';
  END IF;
  SELECT * INTO rel FROM public.morlet_stream_relations(collection);
  EXECUTE format('SELECT coalesce(sum(least(c.start_sample+%2$s,$2+$3)-greatest(c.start_sample,$2)),0) FROM %1$s c
    WHERE c.recording_id=$1 AND c.start_sample>$2-32768 AND c.start_sample<$2+$3 AND c.start_sample+%2$s>$2',rel.chunks,rel.count_expr)
    INTO raw USING match_recording_id,match_start,width::bigint;
  -- float8, not jsonb: json has no negative zero. Interval statistics need encoded chunks; on an older float8[]
  -- collection they stay NULL and the score is still explained.
  IF rel.encoded THEN
    SELECT ARRAY[s.min,s.max,s.mean,s.rms] INTO qs
      FROM public.morlet_interval_stats(collection,query_recording_id,query_start,query_end) s;
    IF raw=width THEN
      SELECT ARRAY[s.min,s.max,s.mean,s.rms] INTO ms
        FROM public.morlet_interval_stats(collection,match_recording_id,match_start,match_start+width) s;
    END IF;
  END IF;
  RETURN QUERY SELECT public.morlet_envelope_version()::text,width,x.step_samples,x.distance,x.lag,x.lag*x.step_samples::bigint,allowed,
    x.zero_lag_correlation,x.best_correlation,x.overlap,cardinality(qe),x.bin_start,x.bin_end,x.contributions,
    x.contribution_residual,CASE WHEN include_envelopes THEN qe END,CASE WHEN include_envelopes THEN x.stored_envelope END,
    qs,ms,CASE WHEN raw=width THEN 'available' ELSE 'unavailable' END
    FROM public.morlet_envelope_explain(qe,stored,allowed,contribution_bins) x;
END $$;

-- Probe search (opt-in; needs pgvector). A float16 vector copy of one window size's
-- envelopes with an inner-product HNSW index. Each lag term of morlet_envelope_distance is
-- the inner product of the stored envelope with a zero-padded shifted query
-- (morlet_envelope_probe), so a grid of shifted probes retrieves candidates that the exact
-- scorer then re-ranks. Approximate: see docs/durable-ingestion.md#probe-search. Objects
-- that use pgvector are created with dynamic SQL so pg_morlet does not depend on it.
CREATE FUNCTION public.morlet_envelope_probe_relation(collection regclass,window_size integer)
RETURNS regclass LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  SELECT to_regclass(format('%I.%I',n.nspname,c.relname||'_probes_'||window_size)) INTO rel
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  RETURN rel;
END $$;

-- Creates <collection>_probes_<window_size>, fills it from the stored envelopes and builds
-- the index. Afterwards morlet_build_envelopes keeps it current; rows follow their envelope
-- (foreign key, ON DELETE CASCADE). DROP TABLE disables it.
CREATE FUNCTION public.morlet_enable_envelope_probes(collection regclass,window_size integer DEFAULT 4096)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE env regclass; vschema text; schema_name text; collection_name text; rel regclass;
BEGIN
  IF window_size NOT IN (512,1024,2048,4096,8192,16384,32768) THEN
    RAISE EXCEPTION 'window_size must be a power of two in 512..32768';
  END IF;
  env:=public.morlet_envelope_relation(collection);
  SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
  IF vschema IS NULL THEN
    RAISE EXCEPTION 'probe search needs the pgvector extension (CREATE EXTENSION vector)';
  END IF;
  IF public.morlet_envelope_probe_relation(collection,window_size) IS NOT NULL THEN
    RAISE EXCEPTION 'probe search is already enabled for window_size %',window_size;
  END IF;
  SELECT n.nspname,c.relname INTO schema_name,collection_name
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    recording_id text NOT NULL,
    window_size integer NOT NULL CHECK(window_size=%5$s),
    start_sample bigint NOT NULL,
    v %3$I.halfvec(%4$s) NOT NULL,
    PRIMARY KEY(recording_id,start_sample),
    FOREIGN KEY(recording_id,window_size,start_sample) REFERENCES %6$s(recording_id,window_size,start_sample) ON DELETE CASCADE)',
    schema_name,collection_name||'_probes_'||window_size,vschema,(window_size+9)/10,window_size,env);
  rel:=public.morlet_envelope_probe_relation(collection,window_size);
  EXECUTE format('INSERT INTO %s SELECT recording_id,window_size,start_sample,public.morlet_envelope_decode(envelope)::%I.halfvec
    FROM %s WHERE window_size=$1',rel,vschema,env) USING window_size;
  EXECUTE format('CREATE INDEX ON %s USING hnsw (v %I.halfvec_ip_ops) WITH (m=16,ef_construction=64)',rel,vschema);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
  RETURN rel;
END $$;

-- The body of morlet_search_envelope_probes, with optional further excluded ranges (exclude_ids, exclude_starts,
-- exclude_ends; #384) for morlet_search_similar_excluding.
CREATE FUNCTION public.morlet_probe_search(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  per_probe integer DEFAULT 50,probe_step integer DEFAULT 5,exact_threshold integer DEFAULT 5000,
  time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,before_only boolean DEFAULT false,
  max_candidates integer DEFAULT 1000000,exclude_ids text[] DEFAULT NULL,exclude_starts bigint[] DEFAULT NULL,
  exclude_ends bigint[] DEFAULT NULL)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; env regclass; probes regclass; vschema text; q float8[]; width integer; lag integer;
  l integer; lags integer[]; ids text[]:=ARRAY[]::text[]; starts bigint[]:=ARRAY[]::bigint[]; got_ids text[];
  got_starts bigint[]; ef text; its text; eligible text[]; eligible_windows bigint; hit record; picked_ids text[]:=ARRAY[]::text[]; picked_starts bigint[]:=ARRAY[]::bigint[];
  picked_ends bigint[]:=ARRAY[]::bigint[]; picked integer:=0; idx integer; blocked boolean;
  from_ns numeric; to_ns numeric; b_lo bigint[]; b_hi bigint[]; bounded boolean; whole text[]; xclause text:='';
  route_cap bigint; total_windows float8;
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
    OR metadata_filter IS NULL OR top_k IS NULL OR max_lag_fraction IS NULL OR exclude_source IS NULL
    OR suppress_overlaps IS NULL OR per_probe IS NULL OR probe_step IS NULL OR exact_threshold IS NULL
    OR before_only IS NULL OR max_candidates IS NULL THEN
    RAISE EXCEPTION 'only time_from and time_to may be NULL';
  END IF;
  IF top_k NOT BETWEEN 1 AND 100 OR jsonb_typeof(metadata_filter)<>'object' OR NOT (max_lag_fraction BETWEEN 0 AND 0.5)
    OR per_probe NOT BETWEEN 1 AND 1000 OR probe_step<1 OR exact_threshold NOT BETWEEN 0 AND 1000000 OR max_candidates<1 THEN
    RAISE EXCEPTION 'invalid top_k (1..100), metadata filter, max_lag_fraction (0..0.5), per_probe (1..1000), probe_step (>= 1), exact_threshold (0..1000000) or max_candidates (>= 1)';
  END IF;
  SELECT * INTO source FROM public.morlet_read_interval(collection,source_recording_id,interval_start,interval_end);
  env:=public.morlet_envelope_relation(collection);
  width:=cardinality(source.samples);
  probes:=public.morlet_envelope_probe_relation(collection,width);
  IF probes IS NULL THEN
    RAISE EXCEPTION 'probe search is not enabled for window_size % (morlet_enable_envelope_probes)',width;
  END IF;
  SELECT e.extnamespace::regnamespace::text INTO vschema FROM pg_extension e WHERE e.extname='vector';
  q:=public.morlet_envelope(source.samples);
  lag:=floor(max_lag_fraction*cardinality(q));
  lags:=ARRAY(SELECT generate_series(-lag,lag,probe_step));
  IF lags[cardinality(lags)]<>lag THEN lags:=lags||lag; END IF;
  -- Routing (#717). The probe index filters after its scan, so under a filter that admits E of the N
  -- indexed windows each probe walks about min(N, ef*N/E) entries (ef = hnsw.ef_search below,
  -- greatest(per_probe,100)), while the exact path scores the E windows. The exact path is chosen when
  -- E <= route_cap: exact_threshold, raised to sqrt(3*probes*ef*N) but not above max_candidates. The
  -- factor 3 is the cost of one index entry relative to one exactly scored window, measured on
  -- development data (about 11.5 us against 3.5 us). N is the planner's estimate for the probe table;
  -- without one (reltuples <= 0) only exact_threshold applies. exact_threshold 0 forces the probe path.
  route_cap:=exact_threshold;
  IF exact_threshold>0 THEN
    SELECT c.reltuples INTO total_windows FROM pg_class c WHERE c.oid=probes;
    IF total_windows>0 THEN
      route_cap:=greatest(exact_threshold::bigint,least(max_candidates::bigint,
        floor(sqrt(3*cardinality(lags)::float8*greatest(per_probe,100)*total_windows))::bigint));
    END IF;
  END IF;
  from_ns:=public.morlet_time_ns(time_from);
  to_ns:=public.morlet_time_ns(time_to);
  IF before_only THEN
    to_ns:=least(to_ns,public.morlet_before_ns(source.metadata,source.sample_rate_hz,interval_start));
  END IF;
  bounded:=from_ns IS NOT NULL OR to_ns IS NOT NULL;
  IF bounded THEN
    -- Time filters: eligible recordings with their window-start bounds, applied in the index scans below.
    SELECT coalesce(array_agg(b.recording_id),'{}'),coalesce(array_agg(b.lo),'{}'),coalesce(array_agg(b.hi),'{}')
      INTO eligible,b_lo,b_hi
      FROM public.morlet_time_bounds(collection,source.sample_rate_hz,source.channel,source.unit,metadata_filter,
        width,from_ns,to_ns) b;
    EXECUTE format('SELECT count(*) FROM (SELECT 1 FROM %s e JOIN unnest($1::text[],$4::bigint[],$5::bigint[]) b(rid,lo,hi)
        ON b.rid=e.recording_id AND e.start_sample BETWEEN b.lo AND b.hi WHERE e.window_size=$2 LIMIT $3) x',env)
      INTO eligible_windows USING eligible,width,route_cap+1,b_lo,b_hi;
  ELSE
    EXECUTE format('SELECT array_agg(r.recording_id) FROM %s r WHERE r.sample_rate_hz=$1 AND r.channel=$2 AND r.unit=$3
      AND r.metadata @> $4',collection) INTO eligible USING source.sample_rate_hz,source.channel,source.unit,metadata_filter;
    eligible:=coalesce(eligible,ARRAY[]::text[]);
    -- Counting stops after route_cap+1 windows, so routing costs at most that many index entries.
    EXECUTE format('SELECT count(*) FROM (SELECT 1 FROM %s e WHERE e.recording_id=ANY($1) AND e.window_size=$2 LIMIT $3) x',env)
      INTO eligible_windows USING eligible,width,route_cap+1;
  END IF;
  IF exclude_ids IS NOT NULL THEN
    -- Excluded ranges (#384): recordings excluded whole leave the eligible set, so the index scans and the
    -- routing count skip them; other ranges are filtered in the index scans and the re-ranking.
    whole:=ARRAY(SELECT x.r FROM unnest(exclude_ids,exclude_starts,exclude_ends) x(r,l,h)
      WHERE x.l<=0 AND x.h=9223372036854775807);
    IF cardinality(whole)>0 THEN
      SELECT coalesce(array_agg(u.r ORDER BY u.k),'{}'),
          CASE WHEN bounded THEN coalesce(array_agg(b_lo[u.k] ORDER BY u.k),'{}') END,
          CASE WHEN bounded THEN coalesce(array_agg(b_hi[u.k] ORDER BY u.k),'{}') END
        INTO eligible,b_lo,b_hi FROM unnest(eligible) WITH ORDINALITY u(r,k) WHERE u.r<>ALL(whole);
      IF bounded THEN
        EXECUTE format('SELECT count(*) FROM (SELECT 1 FROM %s e JOIN unnest($1::text[],$4::bigint[],$5::bigint[]) b(rid,lo,hi)
            ON b.rid=e.recording_id AND e.start_sample BETWEEN b.lo AND b.hi WHERE e.window_size=$2 LIMIT $3) x',env)
          INTO eligible_windows USING eligible,width,route_cap+1,b_lo,b_hi;
      ELSE
        EXECUTE format('SELECT count(*) FROM (SELECT 1 FROM %s e WHERE e.recording_id=ANY($1) AND e.window_size=$2 LIMIT $3) x',env)
          INTO eligible_windows USING eligible,width,route_cap+1;
      END IF;
    END IF;
    xclause:=' AND NOT public.morlet_in_ranges(%1$s,%2$s,%2$s+%3$s,$%4$s,$%5$s,$%6$s)';
  END IF;
  IF eligible_windows<=route_cap THEN
    -- Small or selective gallery: exact search under the caller's budget (#226), the same contract as the exact path:
    -- more eligible windows than max_candidates is an error, never a silent prefix.
    RETURN QUERY SELECT * FROM public.morlet_envelope_ranked(collection,source.samples,source.sample_rate_hz,
      source.channel,source.unit,metadata_filter,top_k,max_lag_fraction,suppress_overlaps,max_candidates,
      CASE WHEN exclude_source THEN source_recording_id END,interval_start,interval_end,from_ns,to_ns,
      exclude_ids,exclude_starts,exclude_ends);
    RETURN;
  END IF;
  -- Probe search scores at most per_probe candidates per probe exactly; that is its share of the budget (#226).
  IF cardinality(lags)::bigint*per_probe>max_candidates THEN
    RAISE EXCEPTION 'probe search scores up to % candidate windows (% probes x per_probe %), more than max_candidates (%)',
      cardinality(lags)::bigint*per_probe,cardinality(lags),per_probe,max_candidates
      USING HINT='Pass a larger max_candidates, or a smaller per_probe or max_lag_fraction.';
  END IF;
  -- The index returns at most hnsw.ef_search rows per scan. Use max(per_probe, 100), as in
  -- the evaluated configuration, for this call only.
  ef:=current_setting('hnsw.ef_search',true);
  its:=current_setting('hnsw.iterative_scan',true);
  PERFORM set_config('hnsw.ef_search',greatest(per_probe,100)::text,true);
  PERFORM set_config('hnsw.iterative_scan','relaxed_order',true);
  FOREACH l IN ARRAY lags LOOP
    -- With time filters the bounds are part of the scan's filter, so the iterative scan keeps going
    -- until it has per_probe windows inside them.
    EXECUTE format('SELECT array_agg(p.recording_id),array_agg(p.start_sample) FROM (SELECT recording_id,start_sample
      FROM %s WHERE recording_id=ANY($3)%s%s ORDER BY v OPERATOR(%I.<#>) $1::%I.halfvec LIMIT $2) p',probes,
      CASE WHEN bounded THEN ' AND start_sample BETWEEN $4[array_position($3,recording_id)] AND $5[array_position($3,recording_id)]' ELSE '' END,
      format(xclause,'recording_id','start_sample','window_size',6,7,8),vschema,vschema)
      INTO got_ids,got_starts USING public.morlet_envelope_probe(q,l),per_probe,eligible,b_lo,b_hi,
        exclude_ids,exclude_starts,exclude_ends;
    ids:=ids||coalesce(got_ids,ARRAY[]::text[]);
    starts:=starts||coalesce(got_starts,ARRAY[]::bigint[]);
  END LOOP;
  PERFORM set_config('hnsw.ef_search',coalesce(nullif(ef,''),'40'),true);
  PERFORM set_config('hnsw.iterative_scan',coalesce(nullif(its,''),'off'),true);
  FOR hit IN EXECUTE format('SELECT e.recording_id,e.start_sample,e.start_sample+e.window_size AS end_sample,
      public.morlet_envelope_distance($1,e.envelope,$2) AS distance,r.metadata
    FROM (SELECT DISTINCT * FROM unnest($3::text[],$4::bigint[]) c(recording_id,start_sample)) c
    JOIN %s e ON e.recording_id=c.recording_id AND e.start_sample=c.start_sample AND e.window_size=$5
    JOIN %s r ON r.recording_id=e.recording_id
    WHERE r.sample_rate_hz=$6 AND r.channel=$7 AND r.unit=$8 AND r.metadata @> $9
      AND (NOT $10 OR e.recording_id<>$11 OR e.start_sample+e.window_size<=$12 OR e.start_sample>=$13)%s
    ORDER BY distance,e.recording_id,e.start_sample',env,collection,
      format(xclause,'e.recording_id','e.start_sample','e.window_size',14,15,16))
    USING q,lag,ids,starts,width,source.sample_rate_hz,source.channel,source.unit,metadata_filter,exclude_source,
      source_recording_id,interval_start,interval_end,exclude_ids,exclude_starts,exclude_ends
  LOOP
    blocked:=false;
    IF suppress_overlaps AND picked>0 THEN
      FOR idx IN 1..picked LOOP
        IF picked_ids[idx]=hit.recording_id AND picked_starts[idx]<hit.end_sample AND picked_ends[idx]>hit.start_sample THEN
          blocked:=true; EXIT;
        END IF;
      END LOOP;
    END IF;
    IF blocked THEN CONTINUE; END IF;
    RETURN QUERY SELECT hit.recording_id,hit.start_sample,hit.end_sample,hit.distance,hit.metadata;
    picked:=picked+1;
    picked_ids:=array_append(picked_ids,hit.recording_id);
    picked_starts:=array_append(picked_starts,hit.start_sample);
    picked_ends:=array_append(picked_ends,hit.end_sample);
    EXIT WHEN picked=top_k;
  END LOOP;
END $$;

-- Query by a stored interval, like morlet_search_envelope_interval. Routing (evaluation
-- SS3, #717): when at most exact_threshold windows are eligible, or the filter is so selective that
-- the index walk would cost more than exact scoring (see morlet_probe_search), the exact search runs
-- instead. Otherwise candidates come from shifted probes at lags -L, -L+probe_step, ..., L
-- (L = floor(max_lag_fraction*n)), per_probe each from the index, each probe scan restricted
-- to eligible recordings (iterative scan); their union is re-ranked by the exact scorer with
-- the same eligibility, exclusion, ordering and overlap suppression.
CREATE FUNCTION public.morlet_search_envelope_probes(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  per_probe integer DEFAULT 50,probe_step integer DEFAULT 5,exact_threshold integer DEFAULT 5000,
  time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,before_only boolean DEFAULT false,
  max_candidates integer DEFAULT 1000000)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE sql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT * FROM public.morlet_probe_search(collection,source_recording_id,interval_start,interval_end,metadata_filter,
    top_k,max_lag_fraction,exclude_source,suppress_overlaps,per_probe,probe_step,exact_threshold,time_from,time_to,
    before_only,max_candidates)
$$;

-- One entry point for interval search: probe search when it is enabled for the window size (it routes
-- small or selective galleries to exact search itself), otherwise exact search. Same result contract as
-- both; the existing functions remain for callers who choose the path explicitly.
CREATE FUNCTION public.morlet_search_similar(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 1000000,time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,
  before_only boolean DEFAULT false)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF interval_start IS NULL OR interval_end IS NULL THEN RAISE EXCEPTION 'only time_from and time_to may be NULL'; END IF;
  -- One budget contract on both routes (#226): max_candidates bounds the windows scored exactly.
  IF max_candidates IS NULL OR max_candidates<1 THEN RAISE EXCEPTION 'max_candidates must be at least 1'; END IF;
  IF interval_end-interval_start BETWEEN 1 AND 32768
    AND public.morlet_envelope_probe_relation(collection,(interval_end-interval_start)::integer) IS NOT NULL THEN
    RETURN QUERY SELECT * FROM public.morlet_search_envelope_probes(collection,source_recording_id,interval_start,
      interval_end,metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,
      time_from=>time_from,time_to=>time_to,before_only=>before_only,max_candidates=>max_candidates);
  ELSE
    RETURN QUERY SELECT * FROM public.morlet_search_envelope_interval(collection,source_recording_id,interval_start,
      interval_end,metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,max_candidates,
      time_from,time_to,before_only);
  END IF;
END $$;

-- The body of morlet_search_similar_evidence, the hits from morlet_similar_route (#384).
CREATE FUNCTION public.morlet_similar_evidence(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 1000000,time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,
  before_only boolean DEFAULT false,overview_buckets integer DEFAULT 16,exclude_ids text[] DEFAULT NULL,
  exclude_starts bigint[] DEFAULT NULL,exclude_ends bigint[] DEFAULT NULL)
RETURNS TABLE(rank integer,recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb,
  start_utc timestamptz,end_utc timestamptz,sample_count bigint,min float8,max float8,mean float8,rms float8,
  overview jsonb)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE hit record; k integer:=0; encoded boolean; rate float8; t0 numeric; b float8[]; i integer;
BEGIN
  IF overview_buckets IS NULL OR overview_buckets NOT BETWEEN 1 AND 1024 THEN
    RAISE EXCEPTION 'overview_buckets must be 1..1024';
  END IF;
  SELECT r.encoded INTO encoded FROM public.morlet_stream_relations(collection) r;
  FOR hit IN SELECT * FROM public.morlet_similar_route(collection,source_recording_id,interval_start,interval_end,
      metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,max_candidates,time_from,time_to,before_only,
      exclude_ids,exclude_starts,exclude_ends)
  LOOP
    k:=k+1;
    rank:=k; recording_id:=hit.recording_id; start_sample:=hit.start_sample; end_sample:=hit.end_sample;
    distance:=hit.distance; metadata:=hit.metadata;
    EXECUTE format('SELECT sample_rate_hz FROM %s WHERE recording_id=$1',collection) INTO rate USING hit.recording_id;
    t0:=public.morlet_recording_start_ns(hit.metadata);
    start_utc:=to_timestamp((t0+public.morlet_samples_to_ns(hit.start_sample,rate))/1000000000);
    end_utc:=to_timestamp((t0+public.morlet_samples_to_ns(hit.end_sample,rate))/1000000000);
    sample_count:=NULL; min:=NULL; max:=NULL; mean:=NULL; rms:=NULL; overview:=NULL;
    IF encoded THEN
      b:=public.morlet_interval_buckets(collection,hit.recording_id,hit.start_sample,hit.end_sample,1,'evidence');
      sample_count:=b[3]::bigint; min:=b[4]; max:=b[5]; mean:=b[6]; rms:=b[7];
    END IF;
    -- The overview splits the matched samples into equal parts (at most 32,768 samples are read).
    SELECT public.morlet_samples_overview(x.samples,overview_buckets) INTO b
      FROM public.morlet_read_interval(collection,hit.recording_id,hit.start_sample,hit.end_sample) x;
    SELECT jsonb_agg(jsonb_build_array(hit.start_sample+b[5*j+1]::bigint,hit.start_sample+b[5*j+2]::bigint,
        b[5*j+3],b[5*j+4],b[5*j+5]) ORDER BY j)
      INTO overview FROM generate_series(0,cardinality(b)/5-1) j;
    RETURN NEXT;
  END LOOP;
END $$;

-- Similar intervals with their evidence inline (SQL 0.3.3), so a reader or an agent can judge each match
-- without further calls: UTC start and end (when the recording has a start time), count, min, max, mean and
-- RMS of the matched interval, and an overview of `overview_buckets` equal parts as [[start, end, min, max,
-- rms], ...]. Same arguments and order as morlet_search_similar. The statistics need encoded chunks (NULL
-- otherwise); they equal morlet_interval_stats of the match.
CREATE FUNCTION public.morlet_search_similar_evidence(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,metadata_filter jsonb DEFAULT '{}'::jsonb,top_k integer DEFAULT 10,
  max_lag_fraction float8 DEFAULT 0.075,exclude_source boolean DEFAULT true,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 1000000,time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,
  before_only boolean DEFAULT false,overview_buckets integer DEFAULT 16)
RETURNS TABLE(rank integer,recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb,
  start_utc timestamptz,end_utc timestamptz,sample_count bigint,min float8,max float8,mean float8,rms float8,
  overview jsonb)
LANGUAGE sql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT * FROM public.morlet_similar_evidence(collection,source_recording_id,interval_start,interval_end,
    metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,max_candidates,time_from,time_to,
    before_only,overview_buckets,NULL,NULL,NULL)
$$;

-- morlet_search_similar with optional further excluded ranges (#384): without them it is morlet_search_similar
-- itself; with them the same routing (probe search when enabled for the window size, otherwise exact search) and
-- the same checks, the ranges passed to either path.
CREATE FUNCTION public.morlet_similar_route(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,metadata_filter jsonb,top_k integer,max_lag_fraction float8,exclude_source boolean,
  suppress_overlaps boolean,max_candidates integer,time_from timestamptz,time_to timestamptz,before_only boolean,
  exclude_ids text[],exclude_starts bigint[],exclude_ends bigint[])
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE source record; to_ns numeric;
BEGIN
  IF exclude_ids IS NULL THEN
    RETURN QUERY SELECT * FROM public.morlet_search_similar(collection,source_recording_id,interval_start,interval_end,
      metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,max_candidates,time_from,time_to,before_only);
    RETURN;
  END IF;
  IF cardinality(exclude_ids) IS DISTINCT FROM cardinality(exclude_starts)
    OR cardinality(exclude_ids) IS DISTINCT FROM cardinality(exclude_ends) THEN
    RAISE EXCEPTION 'excluded ranges need as many starts and ends as recording IDs';
  END IF;
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL
    OR exclude_source IS NULL OR before_only IS NULL THEN
    RAISE EXCEPTION 'only time_from and time_to may be NULL';
  END IF;
  IF max_candidates IS NULL OR max_candidates<1 THEN RAISE EXCEPTION 'max_candidates must be at least 1'; END IF;
  IF interval_end-interval_start BETWEEN 1 AND 32768
    AND public.morlet_envelope_probe_relation(collection,(interval_end-interval_start)::integer) IS NOT NULL THEN
    RETURN QUERY SELECT * FROM public.morlet_probe_search(collection,source_recording_id,interval_start,
      interval_end,metadata_filter,top_k,max_lag_fraction,exclude_source,suppress_overlaps,
      time_from=>time_from,time_to=>time_to,before_only=>before_only,max_candidates=>max_candidates,
      exclude_ids=>exclude_ids,exclude_starts=>exclude_starts,exclude_ends=>exclude_ends);
    RETURN;
  END IF;
  -- exact search, as morlet_search_envelope_interval
  SELECT * INTO source FROM public.morlet_read_interval(collection,source_recording_id,interval_start,interval_end);
  to_ns:=public.morlet_time_ns(time_to);
  IF before_only THEN
    to_ns:=least(to_ns,public.morlet_before_ns(source.metadata,source.sample_rate_hz,interval_start));
  END IF;
  RETURN QUERY SELECT * FROM public.morlet_envelope_ranked(collection,source.samples,source.sample_rate_hz,
    source.channel,source.unit,metadata_filter,top_k,max_lag_fraction,suppress_overlaps,max_candidates,
    CASE WHEN exclude_source THEN source_recording_id END,interval_start,interval_end,
    public.morlet_time_ns(time_from),to_ns,exclude_ids,exclude_starts,exclude_ends);
END $$;

-- What morlet_search_similar_excluding leaves out (#384), as sample ranges per recording, and whether the source
-- window itself is excluded (exclude_source). 'window': the windows overlapping the query interval in its own
-- recording (morlet_search_similar's exclude_source); 'recording': the whole source recording; 'occurrence': every
-- current context segment, in any recording, whose occurrence (e.g. {"part": "SN-0042"}) equals that of a current
-- segment of the source recording overlapping the query interval, as the history comparison excludes the same
-- occurrence, plus the query window; 'none': nothing.
CREATE FUNCTION public.morlet_search_exclusions(collection regclass,source_recording_id text,interval_start bigint,
  interval_end bigint,exclude text,OUT exclude_source boolean,OUT ids text[],OUT starts bigint[],OUT ends bigint[])
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; occs jsonb[];
BEGIN
  IF collection IS NULL OR source_recording_id IS NULL OR interval_start IS NULL OR interval_end IS NULL THEN
    RAISE EXCEPTION 'only time_from and time_to may be NULL';
  END IF;
  CASE exclude
  WHEN 'window' THEN exclude_source:=true;
  WHEN 'none' THEN exclude_source:=false;
  WHEN 'recording' THEN
    exclude_source:=false; ids:=ARRAY[source_recording_id]; starts:=ARRAY[0::bigint]; ends:=ARRAY[9223372036854775807];
  WHEN 'occurrence' THEN
    SELECT * INTO rel FROM public.morlet_context_relations(collection);
    EXECUTE format('SELECT array_agg(DISTINCT s.occurrence) FROM %s s WHERE s.recording_id=$1 AND NOT s.stale
        AND s.start_sample<$3 AND s.end_sample>$2 AND s.occurrence<>''{}''::jsonb',rel.segments)
      INTO occs USING source_recording_id,interval_start,interval_end;
    IF occs IS NULL THEN
      RAISE EXCEPTION 'no current context segment with an occurrence overlaps the query interval of recording %',
        source_recording_id
        USING HINT='Add context with an occurrence (morlet_add_context) and build segments, or exclude ''recording''.';
    END IF;
    exclude_source:=true;
    EXECUTE format('SELECT coalesce(array_agg(s.recording_id ORDER BY s.recording_id,s.start_sample),''{}''),
        coalesce(array_agg(s.start_sample ORDER BY s.recording_id,s.start_sample),''{}''),
        coalesce(array_agg(s.end_sample ORDER BY s.recording_id,s.start_sample),''{}'')
      FROM %s s WHERE NOT s.stale AND s.occurrence=ANY($1)',rel.segments) INTO ids,starts,ends USING occs;
  ELSE
    RAISE EXCEPTION 'exclude must be ''window'', ''occurrence'', ''recording'' or ''none'', not %',coalesce(exclude,'NULL');
  END CASE;
END $$;

-- Similar intervals with their evidence, like morlet_search_similar_evidence, choosing what to leave out (#384):
-- exclude 'window' (the default; the same results as morlet_search_similar_evidence), 'occurrence' (the same part
-- or occurrence, in any recording: needs context segments with an occurrence), 'recording' (the whole source
-- recording, for cyclic production where the useful answer is the same cut on earlier parts) or 'none'. Windows it
-- leaves out are not scored and do not count against max_candidates (the source window under 'window' does, as in
-- morlet_search_similar_evidence). Experimental (SQL 0.3.11).
CREATE FUNCTION public.morlet_search_similar_excluding(collection regclass,source_recording_id text,
  interval_start bigint,interval_end bigint,exclude text DEFAULT 'window',metadata_filter jsonb DEFAULT '{}'::jsonb,
  top_k integer DEFAULT 10,max_lag_fraction float8 DEFAULT 0.075,suppress_overlaps boolean DEFAULT true,
  max_candidates integer DEFAULT 1000000,time_from timestamptz DEFAULT NULL,time_to timestamptz DEFAULT NULL,
  before_only boolean DEFAULT false,overview_buckets integer DEFAULT 16)
RETURNS TABLE(rank integer,recording_id text,start_sample bigint,end_sample bigint,distance float8,metadata jsonb,
  start_utc timestamptz,end_utc timestamptz,sample_count bigint,min float8,max float8,mean float8,rms float8,
  overview jsonb)
LANGUAGE sql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT e.* FROM public.morlet_search_exclusions(collection,source_recording_id,interval_start,interval_end,exclude) x,
    LATERAL public.morlet_similar_evidence(collection,source_recording_id,interval_start,interval_end,metadata_filter,
      top_k,max_lag_fraction,x.exclude_source,suppress_overlaps,max_candidates,time_from,time_to,before_only,
      overview_buckets,x.ids,x.starts,x.ends) e
  ORDER BY e.rank
$$;

-- Context model, phase 1 (docs/context-model.md): a context timeline, context
-- segments, simple-v1 values and compare-to-history, on single recordings in
-- sample coordinates. Opt-in per collection; all tables are caller-owned.
CREATE FUNCTION public.morlet_enable_context(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    ctx_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    kind text NOT NULL CHECK(kind IN (''interval'',''event'')),
    key text NOT NULL CHECK(key<>''''),
    value jsonb NOT NULL,
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    end_sample bigint CHECK(end_sample>start_sample),
    batch_id text NOT NULL,
    supersedes bigint REFERENCES %1$I.%2$I(ctx_id),
    retracted boolean NOT NULL DEFAULT false,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    recorded_by text NOT NULL DEFAULT current_user,
    CHECK((kind=''event'')=(end_sample IS NULL)))',s,c||'_ctx',c);
  EXECUTE format('CREATE INDEX ON %I.%I(recording_id,key,start_sample)',s,c||'_ctx');
  EXECUTE format('CREATE UNIQUE INDEX ON %I.%I(supersedes) WHERE supersedes IS NOT NULL',s,c||'_ctx');
  -- morlet_add_context looks a batch up by its id on every call (#414)
  EXECUTE format('CREATE INDEX ON %I.%I(batch_id)',s,c||'_ctx');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    segment_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    end_sample bigint NOT NULL CHECK(end_sample>start_sample),
    context jsonb NOT NULL, occurrence jsonb NOT NULL, ctx_ids bigint[] NOT NULL, spec jsonb NOT NULL,
    stale boolean NOT NULL DEFAULT false,
    UNIQUE(recording_id,start_sample,end_sample,spec))',s,c||'_ctx_segments',c);
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    segment_id bigint NOT NULL REFERENCES %1$I.%3$I(segment_id) ON DELETE CASCADE,
    representation text NOT NULL, vals float8[] COMPRESSION pglz NOT NULL,
    PRIMARY KEY(segment_id,representation))',s,c||'_ctx_values',c||'_ctx_segments');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    label_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    end_sample bigint NOT NULL CHECK(end_sample>start_sample),
    label text NOT NULL CHECK(label<>''''), note text NOT NULL DEFAULT '''',
    author text NOT NULL DEFAULT current_user, created_at timestamptz NOT NULL DEFAULT now(),
    retracted boolean NOT NULL DEFAULT false)',s,c||'_labels',c);
  PERFORM public.morlet_label_glossary_table(collection);
  PERFORM public.morlet_set_value_rules(collection,'simple-v2');
  PERFORM public.morlet_bind_label_interpretation(collection);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
END $$;

CREATE FUNCTION public.morlet_context_relations(collection regclass)
RETURNS TABLE(ctx regclass,segments regclass,vals regclass,labels regclass)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  ctx:=to_regclass(format('%I.%I',s,c||'_ctx')); segments:=to_regclass(format('%I.%I',s,c||'_ctx_segments'));
  vals:=to_regclass(format('%I.%I',s,c||'_ctx_values')); labels:=to_regclass(format('%I.%I',s,c||'_labels'));
  IF ctx IS NULL OR segments IS NULL OR vals IS NULL OR labels IS NULL THEN
    RAISE EXCEPTION 'context is not enabled for this collection (morlet_enable_context)';
  END IF;
  RETURN NEXT;
END $$;

-- Adds the indexes that collections whose context was enabled before SQL 0.3.9 lack: an index on the context
-- table's batch_id, which morlet_add_context uses on every call (without it, each call scans the whole context
-- table; #414). Idempotent; returns the number of indexes created. Needs the right to create indexes on the table.
CREATE FUNCTION public.morlet_index_context(collection regclass)
RETURNS integer LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; n integer:=0;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF NOT EXISTS(SELECT 1 FROM pg_index i JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=i.indkey[0]
      WHERE i.indrelid=rel.ctx AND i.indnatts=1 AND a.attname='batch_id') THEN
    EXECUTE format('CREATE INDEX ON %s(batch_id)',rel.ctx);
    n:=n+1;
  END IF;
  RETURN n;
END $$;

-- Value-comparison rules of a collection (study V2, #387): 'simple-v2' when the marker constraint
-- morlet_value_rules_simple_v2 exists on its values table, else 'simple-v1'. Read from the catalog, so any role
-- that may use the collection can read it. simple-v2 also treats a history median within two steps of a
-- quantised history as zero; the stored values are the same under both.
CREATE FUNCTION public.morlet_value_rules(collection regclass)
RETURNS text LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT CASE WHEN EXISTS(SELECT 1 FROM pg_constraint k JOIN pg_class cl ON cl.oid=k.conrelid
    WHERE k.conname='morlet_value_rules_simple_v2'
      AND cl.relnamespace=(SELECT relnamespace FROM pg_class WHERE oid=collection)
      AND cl.relname=(SELECT relname FROM pg_class WHERE oid=collection)||'_ctx_values')
  THEN 'simple-v2' ELSE 'simple-v1' END
$$;

-- Sets a collection's value-comparison rules ('simple-v1' or 'simple-v2'); returns them. Needs the right to
-- alter the values table (its owner). Collections whose context is enabled from SQL 0.3.9 on start with
-- simple-v2; earlier ones keep simple-v1 until switched.
CREATE FUNCTION public.morlet_set_value_rules(collection regclass,rules text)
RETURNS text LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record;
BEGIN
  IF rules NOT IN ('simple-v1','simple-v2') THEN
    RAISE EXCEPTION 'unknown value rules % (simple-v1 or simple-v2)',rules;
  END IF;
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF rules='simple-v2' AND public.morlet_value_rules(collection)='simple-v1' THEN
    EXECUTE format('ALTER TABLE %s ADD CONSTRAINT morlet_value_rules_simple_v2 CHECK (true)',rel.vals);
  ELSIF rules='simple-v1' THEN
    EXECUTE format('ALTER TABLE %s DROP CONSTRAINT IF EXISTS morlet_value_rules_simple_v2',rel.vals);
  END IF;
  RETURN public.morlet_value_rules(collection);
END $$;

-- Serializes context writes (additions, revisions, segment builds) per recording, and additions per batch
-- ID, with transaction-scoped advisory locks: batch first, then recordings in sorted order. Under READ
-- COMMITTED each later statement sees what a writer that held the lock committed, so overlap and retry
-- checks cannot both pass for concurrent transactions. No table privileges are needed. (Under REPEATABLE
-- READ the transaction snapshot predates the lock; use READ COMMITTED for concurrent context writers.)
CREATE FUNCTION public.morlet_lock_context(collection regclass,batch_id text,recording_ids text[])
RETURNS void LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE r text;
BEGIN
  IF batch_id IS NOT NULL THEN
    PERFORM pg_advisory_xact_lock(hashtextextended('morlet-ctx-batch/'||collection::oid||'/'||batch_id,0));
  END IF;
  FOR r IN SELECT DISTINCT x FROM unnest(recording_ids) x WHERE x IS NOT NULL ORDER BY x LOOP
    PERFORM pg_advisory_xact_lock(hashtextextended('morlet-ctx-rec/'||collection::oid||'/'||r,0));
  END LOOP;
END $$;

-- Marks stale the segments of a recording that context on `key` in [start_sample, end_sample) can change:
-- segments whose spec uses the key (as a segment or occurrence key) and whose piece, before trimming,
-- overlaps the interval. A new or revised interval can split a segment, change its context, or change its
-- occurrence; morlet_build_context_segments then replaces it (its values are deleted with it).
CREATE FUNCTION public.morlet_invalidate_context_segments(collection regclass,recording_id text,key text,
  start_sample bigint,end_sample bigint)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; n bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('UPDATE %s s SET stale=true WHERE s.recording_id=$1 AND NOT s.stale
      AND (s.spec->''keys'' ? $2 OR s.spec->''occurrence_keys'' ? $2)
      AND s.start_sample-coalesce((s.spec->>''trim_samples'')::bigint,0)<$4
      AND $3<s.end_sample+coalesce((s.spec->>''trim_samples'')::bigint,0)',rel.segments)
    USING recording_id,key,start_sample,end_sample;
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n;
END $$;

-- Rejects overlapping active intervals of one key in one recording. Active rows
-- are neither retracted nor superseded by a later revision.
CREATE FUNCTION public.morlet_check_context_overlaps(collection regclass,recording_ids text[])
RETURNS void LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; clash record;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('WITH act AS (SELECT * FROM %1$s x WHERE x.kind=''interval'' AND NOT x.retracted
      AND x.recording_id=ANY($1) AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.ctx_id))
    SELECT a.recording_id,a.key,a.ctx_id AS a_id,b.ctx_id AS b_id FROM act a JOIN act b
      ON a.recording_id=b.recording_id AND a.key=b.key AND a.ctx_id<b.ctx_id
      AND a.start_sample<b.end_sample AND b.start_sample<a.end_sample LIMIT 1',rel.ctx)
    INTO clash USING recording_ids;
  IF clash.a_id IS NOT NULL THEN
    RAISE EXCEPTION 'overlapping context intervals for key % in recording % (ctx_id % and %)',
      clash.key,clash.recording_id,clash.a_id,clash.b_id;
  END IF;
END $$;

-- rows: JSON array of {"recording_id","key","value","start_sample"[,"end_sample"]};
-- rows without end_sample are events. An identical retry of batch_id returns 0;
-- a different batch under the same id is an error.
CREATE FUNCTION public.morlet_add_context(collection regclass,batch_id text,rows jsonb)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; existing jsonb; incoming jsonb; n bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF jsonb_typeof(rows)<>'array' OR jsonb_array_length(rows)=0 OR batch_id='' THEN
    RAISE EXCEPTION 'context rows must be a non-empty JSON array and batch_id non-empty';
  END IF;
  SELECT jsonb_agg(o ORDER BY o::text) INTO incoming FROM (SELECT jsonb_build_object('recording_id',r->>'recording_id',
      'key',r->>'key','value',r->'value','start_sample',(r->>'start_sample')::bigint,
      'end_sample',(r->>'end_sample')::bigint) AS o FROM jsonb_array_elements(rows) r) x;
  -- Concurrent additions of the same batch, or to the same recordings, run one after another.
  PERFORM public.morlet_lock_context(collection,batch_id,
    ARRAY(SELECT r->>'recording_id' FROM jsonb_array_elements(incoming) r));
  EXECUTE format('SELECT jsonb_agg(o ORDER BY o::text) FROM (SELECT jsonb_build_object(''recording_id'',recording_id,
      ''key'',key,''value'',value,''start_sample'',start_sample,''end_sample'',end_sample) AS o
    FROM %s WHERE batch_id=$1) x',rel.ctx) INTO existing USING batch_id;
  IF existing IS NOT NULL THEN
    IF existing=incoming THEN RETURN 0; END IF;
    RAISE EXCEPTION 'context batch % already exists with different rows',batch_id;
  END IF;
  IF EXISTS(SELECT 1 FROM jsonb_array_elements(incoming) r WHERE r->>'recording_id' IS NULL OR r->>'key' IS NULL
      OR r->'value' IS NULL OR r->>'start_sample' IS NULL) THEN
    RAISE EXCEPTION 'every context row needs recording_id, key, value and start_sample';
  END IF;
  EXECUTE format('INSERT INTO %s(recording_id,kind,key,value,start_sample,end_sample,batch_id)
    SELECT r->>''recording_id'',CASE WHEN r->>''end_sample'' IS NULL THEN ''event'' ELSE ''interval'' END,
      r->>''key'',r->''value'',(r->>''start_sample'')::bigint,(r->>''end_sample'')::bigint,$2
    FROM jsonb_array_elements($1) r',rel.ctx) USING incoming,batch_id;
  GET DIAGNOSTICS n = ROW_COUNT;
  PERFORM public.morlet_check_context_overlaps(collection,
    ARRAY(SELECT DISTINCT r->>'recording_id' FROM jsonb_array_elements(incoming) r));
  -- Late context changes segments built before it (a new occurrence, a split): mark them stale.
  PERFORM public.morlet_invalidate_context_segments(collection,r->>'recording_id',r->>'key',
      (r->>'start_sample')::bigint,(r->>'end_sample')::bigint)
    FROM jsonb_array_elements(incoming) r WHERE r->>'end_sample' IS NOT NULL;
  RETURN n;
END $$;

-- Appends a revision of an active row (changes may set value, start_sample,
-- end_sample) or a retraction. Segments built from the old row become stale, and so do segments the
-- revised interval overlaps (morlet_invalidate_context_segments).
CREATE FUNCTION public.morlet_revise_context(collection regclass,ctx_id bigint,changes jsonb DEFAULT '{}'::jsonb,
  retract boolean DEFAULT false)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; old record; new_id bigint; rid text; changed record;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('SELECT recording_id FROM %s WHERE ctx_id=$1',rel.ctx) INTO rid USING ctx_id;
  PERFORM public.morlet_lock_context(collection,NULL,ARRAY[rid]);
  EXECUTE format('SELECT * FROM %1$s x WHERE x.ctx_id=$1 AND NOT x.retracted
    AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.ctx_id) FOR UPDATE',rel.ctx) INTO old USING ctx_id;
  IF old.ctx_id IS NULL THEN RAISE EXCEPTION 'context row % is not active or not visible',ctx_id; END IF;
  IF jsonb_typeof(changes)<>'object' OR EXISTS(SELECT 1 FROM jsonb_object_keys(changes) k
      WHERE k NOT IN ('value','start_sample','end_sample')) THEN
    RAISE EXCEPTION 'changes may only set value, start_sample and end_sample';
  END IF;
  EXECUTE format('INSERT INTO %s(recording_id,kind,key,value,start_sample,end_sample,batch_id,supersedes,retracted)
    VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING ctx_id',rel.ctx) INTO new_id
    USING old.recording_id,old.kind,old.key,coalesce(changes->'value',old.value),
      coalesce((changes->>'start_sample')::bigint,old.start_sample),
      CASE WHEN changes ? 'end_sample' THEN (changes->>'end_sample')::bigint ELSE old.end_sample END,
      'revision:'||old.ctx_id,old.ctx_id,retract;
  PERFORM public.morlet_check_context_overlaps(collection,ARRAY[old.recording_id]);
  EXECUTE format('UPDATE %s SET stale=true WHERE $1=ANY(ctx_ids)',rel.segments) USING old.ctx_id;
  -- The revised interval can also reach segments the old row did not cover.
  IF old.kind='interval' THEN
    EXECUTE format('SELECT start_sample,end_sample FROM %s WHERE ctx_id=$1',rel.ctx) INTO changed USING new_id;
    PERFORM public.morlet_invalidate_context_segments(collection,old.recording_id,old.key,old.start_sample,old.end_sample);
    PERFORM public.morlet_invalidate_context_segments(collection,old.recording_id,old.key,changed.start_sample,changed.end_sample);
  END IF;
  RETURN new_id;
END $$;

-- One segment per maximal intersection of the active intervals of all `keys`,
-- within committed samples. occurrence holds the values of `occurrence_keys`
-- intervals that cover the whole segment (for example the part). Stale segments
-- of this recording and spec are replaced (context added or revised later marks the segments it can
-- change as stale). Returns the number of new segments.
CREATE FUNCTION public.morlet_build_context_segments(collection regclass,recording_id text,keys text[],
  occurrence_keys text[] DEFAULT '{}'::text[],min_samples integer DEFAULT 1,trim_samples integer DEFAULT 0)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; recording_end bigint; spec jsonb; n bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF cardinality(keys)=0 OR min_samples<1 OR trim_samples<0 OR keys && occurrence_keys THEN
    RAISE EXCEPTION 'keys must be non-empty, disjoint from occurrence_keys, min_samples >= 1 and trim_samples >= 0';
  END IF;
  keys:=ARRAY(SELECT DISTINCT k FROM unnest(keys) k ORDER BY k);
  occurrence_keys:=ARRAY(SELECT DISTINCT k FROM unnest(occurrence_keys) k ORDER BY k);
  -- Builds wait for context writes to this recording (and the reverse), so a build sees either all or
  -- none of a concurrent addition and its invalidations.
  PERFORM public.morlet_lock_context(collection,NULL,ARRAY[recording_id]);
  EXECUTE format('SELECT (checkpoint->>''end'')::bigint FROM %s WHERE recording_id=$1',collection)
    INTO recording_end USING recording_id;
  IF recording_end IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  spec:=jsonb_build_object('version','ctx-seg-v1','keys',to_jsonb(keys),'occurrence_keys',to_jsonb(occurrence_keys),
    'min_samples',min_samples);
  -- Trimmed segments drop trim_samples at each end (uncertain edges); the spec records it.
  IF trim_samples>0 THEN spec:=spec||jsonb_build_object('trim_samples',trim_samples); END IF;
  EXECUTE format('DELETE FROM %s WHERE recording_id=$1 AND spec=$2 AND stale',rel.segments) USING recording_id,spec;
  EXECUTE format('WITH act AS (SELECT * FROM %1$s x WHERE x.recording_id=$1 AND x.kind=''interval'' AND NOT x.retracted
        AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.ctx_id)),
      pts AS (SELECT DISTINCT p FROM act, LATERAL (VALUES (act.start_sample),(act.end_sample)) v(p) WHERE act.key=ANY($2)),
      pieces AS (SELECT p AS a,lead(p) OVER (ORDER BY p) AS b FROM pts),
      cov AS (SELECT pc.a,pc.b,array_agg(act.ctx_id ORDER BY act.key) AS ids,jsonb_object_agg(act.key,act.value) AS ctx,
          count(*) AS n FROM pieces pc JOIN act ON act.key=ANY($2) AND act.start_sample<=pc.a AND act.end_sample>=pc.b
        WHERE pc.b IS NOT NULL GROUP BY pc.a,pc.b)
    INSERT INTO %2$s(recording_id,start_sample,end_sample,context,occurrence,ctx_ids,spec)
    SELECT $1,cov.a+$7,cov.b-$7,cov.ctx,coalesce(o.occ,''{}''::jsonb),cov.ids||coalesce(o.ids,''{}''::bigint[]),$3
    FROM cov LEFT JOIN LATERAL (SELECT jsonb_object_agg(act.key,act.value) AS occ,array_agg(act.ctx_id ORDER BY act.key) AS ids
        FROM act WHERE act.key=ANY($4) AND act.start_sample<=cov.a AND act.end_sample>=cov.b) o ON true
    WHERE cov.n=cardinality($2) AND cov.b<=$5 AND cov.b-cov.a-2*$7>=$6
    ON CONFLICT DO NOTHING',rel.ctx,rel.segments)
    USING recording_id,keys,spec,occurrence_keys,recording_end,min_samples,trim_samples;
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n;
END $$;

-- A validated CHECK selects the representation and enforces it for every
-- writer, including direct SQL. Comparison floor rules remain independent.
CREATE FUNCTION public.morlet_value_representation(collection regclass)
RETURNS text LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT CASE WHEN EXISTS(SELECT 1 FROM pg_constraint k
      WHERE k.conrelid=(SELECT vals FROM public.morlet_context_relations(collection))
        AND k.contype='c' AND k.convalidated AND k.conname='morlet_values_centered_v1')
    THEN 'simple-centered-v1' ELSE 'simple-v1' END
$$;

-- Opt in before building values. ALTER TABLE checks all rows, including those
-- hidden by RLS. Never relabel existing values or discard compacted evidence.
CREATE FUNCTION public.morlet_enable_centered_values(collection regclass)
RETURNS text LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF public.morlet_value_representation(collection)='simple-v1' THEN
    EXECUTE format('ALTER TABLE %s ADD CONSTRAINT morlet_values_centered_v1
        CHECK (representation=''simple-centered-v1'')',rel.vals);
  END IF;
  RETURN public.morlet_value_representation(collection);
END $$;

-- Computes the selected segment values for this recording's non-stale segments that lack
-- them, at most max_segments per call. Segments are read in 32768-sample pieces.
CREATE FUNCTION public.morlet_build_context_values(collection regclass,recording_id text,max_segments integer DEFAULT 1000)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; seg record; samples float8[]; piece float8[]; s bigint; rate float8; n bigint:=0; encoded boolean;
  rep text:=public.morlet_value_representation(collection);
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF max_segments NOT BETWEEN 1 AND 100000 THEN RAISE EXCEPTION 'max_segments must be 1..100000'; END IF;
  SELECT r.encoded INTO encoded FROM public.morlet_stream_relations(collection) r;
  EXECUTE format('SELECT sample_rate_hz FROM %s WHERE recording_id=$1',collection) INTO rate USING recording_id;
  IF rate IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  FOR seg IN EXECUTE format('SELECT s.segment_id,s.start_sample,s.end_sample FROM %s s WHERE s.recording_id=$1 AND NOT s.stale
      AND NOT EXISTS(SELECT 1 FROM %s v WHERE v.segment_id=s.segment_id AND v.representation=$3)
      ORDER BY s.start_sample LIMIT $2',rel.segments,rel.vals) USING recording_id,max_segments,rep
  LOOP
    IF seg.end_sample-seg.start_sample>1048576 THEN
      RAISE EXCEPTION 'segment % has % samples; % supports at most 1048576',seg.segment_id,seg.end_sample-seg.start_sample,rep;
    END IF;
    IF encoded THEN
      -- One raw read of the segment, values computed from its bytes (#414): joining 32,768-sample float8[] pieces
      -- here copied the growing array for every piece, about half of the time for a 220k-sample segment. The
      -- samples, and so the values, are the same.
      EXECUTE format('INSERT INTO %s(segment_id,representation,vals) VALUES ($1,$7,
          public.%I(public.morlet_read_interval_raw($2,$3,$4,$5),$6))',rel.vals,
          CASE WHEN rep='simple-v1' THEN 'morlet_simple_values_raw' ELSE 'morlet_centered_values_raw' END)
        USING seg.segment_id,collection,recording_id,seg.start_sample,seg.end_sample,rate,rep;
    ELSE
      samples:=ARRAY[]::float8[];
      s:=seg.start_sample;
      WHILE s<seg.end_sample LOOP
        SELECT i.samples INTO piece FROM public.morlet_read_interval(collection,recording_id,s,least(s+32768,seg.end_sample)) i;
        samples:=samples||piece;
        s:=least(s+32768,seg.end_sample);
      END LOOP;
      EXECUTE format('INSERT INTO %s(segment_id,representation,vals) VALUES ($1,$4,public.%I($2,$3))',
        rel.vals,CASE WHEN rep='simple-v1' THEN 'morlet_simple_values' ELSE 'morlet_centered_values' END)
        USING seg.segment_id,samples,rate,rep;
    END IF;
    n:=n+1;
  END LOOP;
  RETURN n;
END $$;

CREATE FUNCTION public.morlet_add_label(collection regclass,recording_id text,start_sample bigint,end_sample bigint,
  label text,note text DEFAULT '')
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; id bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('INSERT INTO %s(recording_id,start_sample,end_sample,label,note) VALUES ($1,$2,$3,$4,$5) RETURNING label_id',
    rel.labels) INTO id USING recording_id,start_sample,end_sample,label,note;
  RETURN id;
END $$;

-- The label glossary of a collection (#333): what a label means, in which unit and from which source, so that an
-- agent reading "not_sharp" knows it means flank wear above 0.2 mm, not the replacement limit. One row per label;
-- a new definition replaces the old one and records who defined it and when. Collections whose context was enabled
-- before SQL 0.3.9 get the table with their first definition.
CREATE FUNCTION public.morlet_label_glossary_table(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; t regclass;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  t:=to_regclass(format('%I.%I',s,c||'_label_definitions'));
  IF t IS NULL THEN
    EXECUTE format('CREATE TABLE %I.%I (
      label text PRIMARY KEY CHECK(label<>''''),
      definition text NOT NULL CHECK(definition<>''''),
      unit text NOT NULL DEFAULT '''', source text NOT NULL DEFAULT '''',
      defined_by text NOT NULL DEFAULT current_user, defined_at timestamptz NOT NULL DEFAULT now())',s,c||'_label_definitions');
    t:=to_regclass(format('%I.%I',s,c||'_label_definitions'));
  END IF;
  RETURN t;
END $$;

CREATE FUNCTION public.morlet_define_label(collection regclass,label text,definition text,unit text DEFAULT '',
  source text DEFAULT '')
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE t regclass;
BEGIN
  PERFORM public.morlet_context_relations(collection);
  t:=public.morlet_label_glossary_table(collection);
  EXECUTE format('INSERT INTO %s(label,definition,unit,source) VALUES ($1,$2,$3,$4)
    ON CONFLICT (label) DO UPDATE SET definition=EXCLUDED.definition,unit=EXCLUDED.unit,source=EXCLUDED.source,
      defined_by=current_user,defined_at=now()',t) USING label,definition,unit,source;
END $$;

-- The collection's label definitions; no rows when none was ever defined.
CREATE FUNCTION public.morlet_label_definitions(collection regclass)
RETURNS TABLE(label text,definition text,unit text,source text,defined_by text,defined_at timestamptz)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; t regclass;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  t:=to_regclass(format('%I.%I',s,c||'_label_definitions'));
  IF t IS NULL THEN RETURN; END IF;
  RETURN QUERY EXECUTE format('SELECT label,definition,unit,source,defined_by,defined_at FROM %s ORDER BY label',t);
END $$;

CREATE FUNCTION public.morlet_retract_label(collection regclass,label_id bigint)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; n bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('UPDATE %s SET retracted=true WHERE label_id=$1 AND NOT retracted',rel.labels) USING label_id;
  GET DIAGNOSTICS n = ROW_COUNT;
  IF n<>1 THEN RAISE EXCEPTION 'label % is not active or not visible',label_id; END IF;
END $$;

-- History selection shared by compare-to-history and its summary. Parameters: $1 query
-- segment, $2 context match, $3 rate, $4 channel, $5 unit, $6 metadata filter, $7 query
-- occurrence, $8 excluded labels. With population=true the context match and occurrence
-- exclusion are dropped (all comparable segments, for pooled spreads) and the context is
-- returned with the values. cutoff_ns (absolute ns since 1970) keeps only segments that
-- started earlier, for history "before this point"; it needs acquisitions.
-- History counts independent observations (#224): only segments built with the query segment's segmentation spec
-- (keys, occurrence keys, min_samples, trim_samples; segments of another spec describe other boundaries or repeat
-- the same samples), and never a segment that overlaps the query segment's own samples on its recording (another
-- representation of the same occurrence). $1 is always the query segment.
CREATE FUNCTION public.morlet_history_sql(collection regclass,population boolean,cutoff_ns numeric DEFAULT NULL)
RETURNS text LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; acq record; before text:='';
BEGIN
  IF collection IS NULL OR population IS NULL THEN RAISE EXCEPTION 'collection and population are required'; END IF;
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  IF cutoff_ns IS NOT NULL THEN
    -- Only segments that started before the cutoff on the absolute time axis
    -- (acquisition origin + channel offset + sample time); others are excluded. Every history row has the rate $3,
    -- so its exact fraction is computed once per query.
    SELECT * INTO acq FROM public.morlet_acquisition_relations(collection);
    before:=format(' AND EXISTS(SELECT 1 FROM %s ch JOIN %s a ON a.acquisition_id=ch.acquisition_id
        WHERE ch.recording_id=s.recording_id AND a.origin_utc IS NOT NULL
          AND extract(epoch FROM a.origin_utc)*1000000000+ch.offset_ns
            +s.start_sample::numeric*1000000000*(SELECT q.den FROM public.morlet_rate_ratio($3) q)
              /(SELECT q.num FROM public.morlet_rate_ratio($3) q)<%s)',acq.channels,acq.acq,cutoff_ns);
  END IF;
  RETURN format('SELECT v.vals,s.segment_id,s.recording_id,s.start_sample,s.end_sample,s.occurrence%5$s FROM %1$s s JOIN %2$s v ON v.segment_id=s.segment_id AND v.representation=%8$L
        JOIN %3$s r ON r.recording_id=s.recording_id JOIN %1$s qs ON qs.segment_id=$1
      WHERE s.segment_id<>$1 AND NOT s.stale AND s.spec=qs.spec
        AND NOT (s.recording_id=qs.recording_id AND s.start_sample<qs.end_sample AND qs.start_sample<s.end_sample)%6$s
        AND r.sample_rate_hz=$3 AND r.channel=$4 AND r.unit=$5
        AND r.metadata @> $6
        AND NOT EXISTS(SELECT 1 FROM %4$s l WHERE l.recording_id=s.recording_id AND NOT l.retracted AND l.label=ANY($8)
          AND l.start_sample<s.end_sample AND s.start_sample<l.end_sample)%7$s',
    rel.segments,rel.vals,collection,rel.labels,
    CASE WHEN population THEN ',s.context' ELSE '' END,
    CASE WHEN population THEN ' AND $2 IS NOT NULL AND $7 IS NOT NULL'
      ELSE ' AND s.context @> $2 AND ($7=''{}''::jsonb OR s.occurrence<>$7)' END,
    before,public.morlet_value_representation(collection));
END $$;

-- Pooled relative spread per segment value: for every context with at least 3
-- comparable segments, median(|x - median|)/|median|; then the median over contexts,
-- floored at spread_floor (default 1%) so near-constant values cannot turn negligible
-- shifts into large calibrated deviations. NULL where no context qualifies (greatest() ignores
-- NULL, so the floor applies only to an existing estimate). Population
-- size is limited by max_candidates.
CREATE FUNCTION public.morlet_value_spreads(collection regclass,segment_id bigint,
  metadata_filter jsonb DEFAULT '{}'::jsonb,exclude_labels text[] DEFAULT '{}'::text[],max_candidates integer DEFAULT 100000,
  spread_floor float8 DEFAULT 0.01,cutoff_ns numeric DEFAULT NULL)
RETURNS float8[] LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE q record; qr record; pop text; n bigint; spreads float8[];
BEGIN
  IF collection IS NULL OR segment_id IS NULL OR metadata_filter IS NULL OR exclude_labels IS NULL
    OR max_candidates IS NULL OR spread_floor IS NULL THEN
    RAISE EXCEPTION 'only cutoff_ns may be NULL';
  END IF;
  SELECT * INTO q FROM public.morlet_comparable_segment(collection,segment_id);
  EXECUTE format('SELECT sample_rate_hz,channel,unit FROM %s WHERE recording_id=$1',collection) INTO qr USING q.recording_id;
  pop:=public.morlet_history_sql(collection,true,cutoff_ns);
  EXECUTE 'SELECT count(*) FROM ('||pop||' LIMIT $9) h' INTO n
    USING q.segment_id,q.context,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      max_candidates::bigint+1;
  IF n>max_candidates THEN
    RAISE EXCEPTION 'spread population exceeds % segments; narrow the metadata filter',max_candidates;
  END IF;
  IF NOT (spread_floor>0) THEN RAISE EXCEPTION 'spread_floor must be positive'; END IF;
  EXECUTE 'WITH pop AS MATERIALIZED ('||pop||'),
      k AS (SELECT generate_series(1,cardinality(public.morlet_simple_value_names())) AS ord),
      g AS (SELECT p.context,k.ord,percentile_cont(0.5) WITHIN GROUP (ORDER BY p.vals[k.ord]) AS med,count(*) AS n
        FROM pop p CROSS JOIN k GROUP BY p.context,k.ord HAVING count(*)>=3),
      lv AS (SELECT p.context,CASE WHEN $10=''simple-v1'' THEN public.morlet_simple_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY p.vals[array_position(public.morlet_simple_value_names(),''rms'')]))
        ELSE public.morlet_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY p.vals[array_position(public.morlet_simple_value_names(),''rms'')]),(SELECT array_agg(public.morlet_quantised_step(ARRAY(SELECT p2.vals[o] FROM pop p2 WHERE p2.context=p.context)) ORDER BY o) FROM generate_series(1,cardinality(public.morlet_simple_value_names())) o),$10) END AS fl FROM pop p GROUP BY p.context),
      r AS (SELECT g.ord,percentile_cont(0.5) WITHIN GROUP (ORDER BY abs(p.vals[g.ord]-g.med))/abs(g.med) AS rel
        FROM g JOIN lv ON lv.context=g.context JOIN pop p ON p.context=g.context WHERE abs(g.med)>lv.fl[g.ord]
        GROUP BY g.context,g.ord,g.med)
    SELECT array_agg(CASE WHEN m.rel IS NOT NULL THEN greatest(m.rel,$9) END ORDER BY k.ord)
      FROM k CROSS JOIN LATERAL (SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY r.rel) AS rel FROM r WHERE r.ord=k.ord) m'
    INTO spreads USING q.segment_id,q.context,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      spread_floor,public.morlet_value_rules(collection);
  RETURN spreads;
END $$;

-- The query segment with its stored values; errors if it cannot be compared.
CREATE FUNCTION public.morlet_comparable_segment(collection regclass,query_segment bigint,
  OUT segment_id bigint,OUT recording_id text,OUT context jsonb,OUT occurrence jsonb,OUT vals float8[])
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; q record; id bigint:=query_segment;
BEGIN
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  EXECUTE format('SELECT s.segment_id,s.recording_id,s.context,s.occurrence,s.stale,v.vals FROM %s s
    LEFT JOIN %s v ON v.segment_id=s.segment_id AND v.representation=%L WHERE s.segment_id=$1',rel.segments,rel.vals,
      public.morlet_value_representation(collection))
    INTO q USING id;
  IF q.segment_id IS NULL THEN RAISE EXCEPTION 'segment % does not exist or is not visible',id; END IF;
  IF q.stale THEN RAISE EXCEPTION 'segment % is stale; rebuild context segments',id; END IF;
  IF q.vals IS NULL THEN RAISE EXCEPTION 'segment % has no % values (morlet_build_context_values)',id,public.morlet_value_representation(collection); END IF;
  segment_id:=q.segment_id; recording_id:=q.recording_id; context:=q.context; occurrence:=q.occurrence; vals:=q.vals;
END $$;

-- Context match for match_keys (all of the segment's context keys when empty).
CREATE FUNCTION public.morlet_context_match(context jsonb,match_keys text[])
RETURNS jsonb LANGUAGE plpgsql IMMUTABLE STRICT SET search_path=pg_catalog AS $$
DECLARE m jsonb;
BEGIN
  IF cardinality(match_keys)=0 THEN RETURN context; END IF;
  IF EXISTS(SELECT 1 FROM unnest(match_keys) k WHERE NOT context ? k) THEN
    RAISE EXCEPTION 'match_keys must be keys of the segment context %',context;
  END IF;
  SELECT jsonb_object_agg(k,context->k) INTO m FROM unnest(match_keys) k;
  RETURN m;
END $$;

-- Compares one segment's stored values with history: other non-stale
-- segments whose context contains the query's values for match_keys (all of the
-- query's context keys when empty), on recordings with the same rate, channel
-- and unit and matching metadata, excluding the query's own occurrence and any
-- segment overlapping an active label in exclude_labels. status says whether the
-- calibrated deviation could be computed; robust_z is NULL when the history's MAD is 0.
-- zero_median: the history median is 0 or, for values in channel units, at or below
-- morlet_simple_value_floors of the history's median rms (rounding residue).
-- calibrated_deviation divides relative_deviation by the
-- value's pooled spread (morlet_value_spreads), so noisy values weigh less (C2's M03
-- note); relative_deviation is the uncalibrated score of evaluations C1 and C2.
CREATE FUNCTION public.morlet_compare_to_history(collection regclass,segment_id bigint,
  match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],min_history integer DEFAULT 5,max_candidates integer DEFAULT 10000,
  before_only boolean DEFAULT false)
RETURNS TABLE(value_name text,value float8,hist_n integer,hist_median float8,relative_deviation float8,
  robust_z float8,quantile float8,spread float8,calibrated_deviation float8,status text,query_occurrence jsonb)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  RETURN QUERY SELECT * FROM public.morlet_history_comparison(collection,segment_id,match_keys,metadata_filter,
    exclude_labels,min_history,max_candidates,before_only,true);
END $$;

-- Body of morlet_compare_to_history (internal). Without pooled_spreads the pooled spreads, about two thirds of the
-- time on a history of a few hundred segments (#335), are not computed: spread and calibrated_deviation are then
-- NULL and status says no_pooled_spread where it would say ok; every other column is the same.
CREATE FUNCTION public.morlet_history_comparison(collection regclass,segment_id bigint,match_keys text[],
  metadata_filter jsonb,exclude_labels text[],min_history integer,max_candidates integer,before_only boolean,
  pooled_spreads boolean)
RETURNS TABLE(value_name text,value float8,hist_n integer,hist_median float8,relative_deviation float8,
  robust_z float8,quantile float8,spread float8,calibrated_deviation float8,status text,query_occurrence jsonb)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE q record; qr record; match jsonb; candidates bigint; history text; spreads float8[]; cutoff numeric;
BEGIN
  IF min_history<1 OR max_candidates<1 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid min_history, max_candidates or metadata filter';
  END IF;
  SELECT * INTO q FROM public.morlet_comparable_segment(collection,segment_id);
  match:=public.morlet_context_match(q.context,match_keys);
  EXECUTE format('SELECT sample_rate_hz,channel,unit FROM %s WHERE recording_id=$1',collection) INTO qr USING q.recording_id;
  cutoff:=CASE WHEN before_only THEN public.morlet_segment_start_ns(collection,q.segment_id) END;
  IF before_only AND cutoff IS NULL THEN
    RAISE EXCEPTION 'before_only needs the segment''s recording in an acquisition with origin_utc';
  END IF;
  history:=public.morlet_history_sql(collection,false,cutoff);
  EXECUTE 'SELECT count(*) FROM ('||history||' LIMIT $9) h' INTO candidates
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      max_candidates::bigint+1;
  IF candidates>max_candidates THEN
    RAISE EXCEPTION 'history exceeds % segments; narrow match_keys or the metadata filter',max_candidates;
  END IF;
  IF pooled_spreads THEN
    spreads:=public.morlet_value_spreads(collection,q.segment_id,metadata_filter,exclude_labels,100000,0.01,cutoff);
  END IF;
  RETURN QUERY EXECUTE 'WITH hist AS MATERIALIZED ('||history||'),
    budget AS (SELECT count(*)::integer AS n FROM hist),
    q AS (SELECT name,ord,$9[ord] AS x FROM unnest(public.morlet_simple_value_names()) WITH ORDINALITY AS t(name,ord)),
    st AS (SELECT q.name,q.ord,q.x,b.n,
        percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[q.ord]) AS med,
        count(*) FILTER (WHERE h.vals[q.ord]<q.x) AS below,count(*) FILTER (WHERE h.vals[q.ord]=q.x) AS equal
      FROM q CROSS JOIN budget b LEFT JOIN hist h ON true GROUP BY q.name,q.ord,q.x,b.n),
    lv AS (SELECT CASE WHEN $12=''simple-v1'' THEN public.morlet_simple_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[array_position(public.morlet_simple_value_names(),''rms'')]))
      ELSE public.morlet_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[array_position(public.morlet_simple_value_names(),''rms'')]),(SELECT array_agg(public.morlet_quantised_step(ARRAY(SELECT h2.vals[o] FROM hist h2)) ORDER BY o) FROM generate_series(1,cardinality(public.morlet_simple_value_names())) o),$12) END AS fl FROM hist h),
    sp AS (SELECT st.*,(SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY abs(h.vals[st.ord]-st.med)) FROM hist h) AS mad,
        $11[st.ord] AS spread,(SELECT lv.fl[st.ord] FROM lv) AS fl FROM st)
    SELECT name,x,n,CASE WHEN n>=$10 THEN med END,
      CASE WHEN n>=$10 AND abs(med)>fl THEN (x-med)/abs(med) END,
      CASE WHEN n>=$10 AND mad>0 THEN (x-med)/(1.4826*mad) END,
      CASE WHEN n>=$10 THEN (below+0.5*equal)::float8/n END,
      spread,
      CASE WHEN n>=$10 AND abs(med)>fl AND spread>0 THEN abs(x-med)/abs(med)/spread END,
      CASE WHEN n<$10 THEN ''insufficient_history'' WHEN abs(med)<=fl THEN ''zero_median''
        WHEN spread IS NULL THEN ''no_pooled_spread'' ELSE ''ok'' END,$7
    FROM sp ORDER BY ord'
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      q.vals,min_history,spreads,public.morlet_value_rules(collection);
END $$;

-- One row per segment comparison. score is the maximum relative deviation over
-- score_values. The default, duration_s, std, crest and kurtosis, is the evaluated summary of
-- C2 and C3 on vibration (C2: AUROC 0.81 on Bosch CNC; C3: 0.88 on MillingVibes). For
-- level signals such as motor current add the level (p75 or mean): their level is the
-- signal (C1 found the p75 of DC spindle current informative), while for vibration the mean
-- is near zero and noisy. score_quantile ranks it among leave-one-out
-- scores of the same history (a per-context calibration; NULL above 2000 history
-- segments), top_value names the value behind it, and the duration deviation is
-- reported separately. calibrated_score (calibrated-v1: deviations divided by pooled
-- spreads over all values) is experimental: it ranked worse than score in C3.
CREATE FUNCTION public.morlet_compare_summary_detail(collection regclass,segment_id bigint,
  match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],min_history integer DEFAULT 5,max_candidates integer DEFAULT 10000,
  before_only boolean DEFAULT false,
  score_values text[] DEFAULT ARRAY['duration_s','std','crest','kurtosis'])
RETURNS TABLE(score float8,score_quantile float8,top_value text,top_relative_deviation float8,
  duration_relative_deviation float8,calibrated_score float8,hist_n integer,status text,query_occurrence jsonb,quantile_n integer)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE q record; qr record; match jsonb; history text; flat float8[]; n integer; spreads float8[]; res float8[]; cutoff numeric;
  names text[]:=public.morlet_simple_value_names(); width integer; unit_spreads float8[];
BEGIN
  IF min_history<1 OR max_candidates<1 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid min_history, max_candidates or metadata filter';
  END IF;
  IF cardinality(score_values)=0 OR NOT score_values <@ names THEN
    RAISE EXCEPTION 'score_values must be a non-empty subset of %',names;
  END IF;
  width:=cardinality(names);
  SELECT * INTO q FROM public.morlet_comparable_segment(collection,segment_id);
  match:=public.morlet_context_match(q.context,match_keys);
  EXECUTE format('SELECT sample_rate_hz,channel,unit FROM %s WHERE recording_id=$1',collection) INTO qr USING q.recording_id;
  cutoff:=CASE WHEN before_only THEN public.morlet_segment_start_ns(collection,q.segment_id) END;
  IF before_only AND cutoff IS NULL THEN
    RAISE EXCEPTION 'before_only needs the segment''s recording in an acquisition with origin_utc';
  END IF;
  history:=public.morlet_history_sql(collection,false,cutoff);
  -- Refuse an oversized history before flattening it: count at most max_candidates+1 rows (the function is
  -- STABLE, so this count and the read below see the same snapshot).
  EXECUTE 'SELECT count(*) FROM ('||history||' LIMIT $9) h' INTO n
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      max_candidates::bigint+1;
  IF n>max_candidates THEN
    RAISE EXCEPTION 'history exceeds % segments; narrow match_keys or the metadata filter',max_candidates;
  END IF;
  EXECUTE 'SELECT coalesce(array_agg(x ORDER BY i,j),''{}''::float8[]) FROM (SELECT row_number() OVER () AS i,h.vals FROM ('
    ||history||') h) t, LATERAL unnest(t.vals) WITH ORDINALITY u(x,j)' INTO flat
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels;
  n:=cardinality(flat)/width;
  query_occurrence:=q.occurrence; hist_n:=n;
  SELECT c.relative_deviation INTO duration_relative_deviation
    FROM public.morlet_history_comparison(collection,q.segment_id,match_keys,metadata_filter,exclude_labels,min_history,
      max_candidates,before_only,false) c WHERE c.value_name='duration_s';   -- relative_deviation needs no spreads (#335)
  IF n<min_history THEN status:='insufficient_history'; RETURN NEXT; RETURN; END IF;
  -- Spread 1 on the evaluated value set and NULL elsewhere turns the calibrated score
  -- into the plain maximum relative deviation over that set.
  unit_spreads:=ARRAY(SELECT CASE WHEN nm=ANY(score_values) THEN 1.0::float8 END
    FROM unnest(names) WITH ORDINALITY AS t(nm,o) ORDER BY o);
  res:=public.morlet_score_details(q.vals,flat,width,unit_spreads,public.morlet_value_rules(collection),true);
  score:=res[1]; score_quantile:=res[2]; quantile_n:=res[5]::integer;
  IF res[3]>0 THEN top_value:=names[res[3]::integer]; top_relative_deviation:=score; END IF;
  spreads:=public.morlet_value_spreads(collection,q.segment_id,metadata_filter,exclude_labels,100000,0.01,cutoff);
  calibrated_score:=(public.morlet_score_details(q.vals,flat,width,spreads,public.morlet_value_rules(collection),false))[1];
  status:=CASE WHEN score IS NULL THEN 'no_defined_value' ELSE 'ok' END;
  RETURN NEXT;
END $$;

CREATE FUNCTION public.morlet_compare_summary(collection regclass,segment_id bigint,
  match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],min_history integer DEFAULT 5,max_candidates integer DEFAULT 10000,
  before_only boolean DEFAULT false,
  score_values text[] DEFAULT ARRAY['duration_s','std','crest','kurtosis'])
RETURNS TABLE(score float8,score_quantile float8,top_value text,top_relative_deviation float8,
  duration_relative_deviation float8,calibrated_score float8,hist_n integer,status text,query_occurrence jsonb)
LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT d.score,d.score_quantile,d.top_value,d.top_relative_deviation,d.duration_relative_deviation,
    d.calibrated_score,d.hist_n,d.status,d.query_occurrence
  FROM public.morlet_compare_summary_detail($1,$2,$3,$4,$5,$6,$7,$8,$9) d
$$;

-- Acquisitions (context model phase 2): several channel recordings on one time axis,
-- acquisition time in integer nanoseconds from the acquisition origin. Each channel
-- declares where its sample 0 lies (offset_ns), its clock source and the offset's
-- uncertainty (NULL = exact, a shared DAQ clock). Channels keep their native rates;
-- nothing is resampled. Recordings without an acquisition work as before.
CREATE FUNCTION public.morlet_enable_acquisitions(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    acquisition_id text PRIMARY KEY CHECK(acquisition_id<>''''),
    machine text NOT NULL,
    origin_utc timestamptz,
    metadata jsonb NOT NULL DEFAULT ''{}'' CHECK(jsonb_typeof(metadata)=''object''))',s,c||'_acq');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    acquisition_id text NOT NULL REFERENCES %1$I.%3$I(acquisition_id) ON DELETE CASCADE,
    recording_id text NOT NULL UNIQUE REFERENCES %1$I.%4$I(recording_id) ON DELETE CASCADE,
    role text NOT NULL CHECK(role<>''''),
    offset_ns bigint NOT NULL,
    clock_source text NOT NULL CHECK(clock_source IN (''daq'',''wallclock'',''controller'')),
    offset_uncertainty_ns bigint CHECK(offset_uncertainty_ns>=0),
    PRIMARY KEY(acquisition_id,role))',s,c||'_acq_channels',c||'_acq',c);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
END $$;

CREATE FUNCTION public.morlet_acquisition_relations(collection regclass)
RETURNS TABLE(acq regclass,channels regclass)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  acq:=to_regclass(format('%I.%I',s,c||'_acq')); channels:=to_regclass(format('%I.%I',s,c||'_acq_channels'));
  IF acq IS NULL OR channels IS NULL THEN
    RAISE EXCEPTION 'acquisitions are not enabled for this collection (morlet_enable_acquisitions)';
  END IF;
  RETURN NEXT;
END $$;

-- Half-open sample interval of acquisition-time interval [t_start_ns, t_end_ns) on a
-- channel: sample n (at offset_ns + n*1e9/rate) belongs to it when its time does, i.e.
-- [ceil((t_start - offset)*rate/1e9), ceil((t_end - offset)*rate/1e9)), clamped at 0 and
-- computed in numeric so boundaries do not depend on float rounding (25.6 kHz has a
-- 39062.5 ns period).
CREATE FUNCTION public.morlet_time_to_samples(sample_rate_hz float8,offset_ns bigint,t_start_ns bigint,t_end_ns bigint,
  OUT start_sample bigint,OUT end_sample bigint)
LANGUAGE plpgsql IMMUTABLE STRICT SET search_path=pg_catalog AS $$
DECLARE r record; b numeric; a numeric; k numeric;
BEGIN
  IF NOT (sample_rate_hz>0 AND sample_rate_hz<'Infinity') OR t_end_ns<t_start_ns THEN
    RAISE EXCEPTION 'sample rate must be positive and t_end_ns >= t_start_ns';
  END IF;
  SELECT * INTO r FROM public.morlet_rate_ratio(sample_rate_hz);
  b:=r.den*1000000000;
  -- Widen before subtracting (#677): the difference of two valid timestamps can exceed bigint.
  a:=(t_start_ns::numeric-offset_ns::numeric)*r.num;
  k:=ceil(a/b);
  k:=greatest(0,CASE WHEN (k-1)*b>=a THEN k-1 WHEN k*b<a THEN k+1 ELSE k END);
  IF k>9223372036854775807 THEN
    RAISE EXCEPTION 'the start sample of this time interval does not fit bigint';
  END IF;
  start_sample:=k::bigint;
  a:=(t_end_ns::numeric-offset_ns::numeric)*r.num;
  k:=ceil(a/b);
  k:=greatest(0,CASE WHEN (k-1)*b>=a THEN k-1 WHEN k*b<a THEN k+1 ELSE k END);
  IF k>9223372036854775807 THEN
    RAISE EXCEPTION 'the end sample of this time interval does not fit bigint';
  END IF;
  end_sample:=k::bigint;
END $$;

-- Acquisition time (ns, exact numeric) of a channel sample.
CREATE FUNCTION public.morlet_sample_time_ns(sample_rate_hz float8,offset_ns bigint,sample bigint)
RETURNS numeric LANGUAGE sql IMMUTABLE STRICT SET search_path=pg_catalog AS $$
  SELECT offset_ns+public.morlet_samples_to_ns(sample,sample_rate_hz)
$$;

-- Time anchors (#393, #383; docs/clock-drift.md): "sample n of this recording was at UTC time T, give or take u,
-- according to source". An optional, append-only companion table per collection. Anchors change only the mapping
-- between sample offsets and wall-clock time; samples, chunks and stable time functions are untouched, and
-- recordings without anchors map by start + declared rate exactly as before.
CREATE FUNCTION public.morlet_enable_time_anchors(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; rel regclass;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  rel:=to_regclass(format('%I.%I',s,c||'_time_anchors'));
  IF rel IS NULL THEN
    EXECUTE format('CREATE TABLE %1$I.%2$I (
      anchor_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
      recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
      sample_offset bigint NOT NULL CHECK(sample_offset>=0),
      utc_ns bigint NOT NULL,
      uncertainty_ns bigint NOT NULL CHECK(uncertainty_ns>=0),
      source text NOT NULL CHECK(source<>''''),
      break_before boolean NOT NULL DEFAULT false,
      batch_id text NOT NULL CHECK(batch_id<>''''),
      revision integer NOT NULL DEFAULT 1 CHECK(revision>=1),
      supersedes bigint REFERENCES %1$I.%2$I(anchor_id),
      retracted boolean NOT NULL DEFAULT false,
      recorded_at timestamptz NOT NULL DEFAULT now(),
      recorded_by text NOT NULL DEFAULT current_user)',s,c||'_time_anchors',c);
    EXECUTE format('CREATE INDEX ON %I.%I(recording_id,sample_offset)',s,c||'_time_anchors');
    EXECUTE format('CREATE INDEX ON %I.%I(batch_id)',s,c||'_time_anchors');
    EXECUTE format('CREATE UNIQUE INDEX ON %I.%I(supersedes) WHERE supersedes IS NOT NULL',s,c||'_time_anchors');
    rel:=format('%I.%I',s,c||'_time_anchors')::regclass;
    -- The rules hold for direct SQL too: every insert is checked per statement, and rows are never changed or
    -- removed (revisions and retractions are new rows), except when their recording is deleted. The triggers take no
    -- arguments: pg_dump keeps arguments verbatim, and an OID changes on restore (#607).
    EXECUTE format('CREATE TRIGGER morlet_time_anchors_lock BEFORE INSERT ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_time_anchors_lock()',rel);
    EXECUTE format('CREATE TRIGGER morlet_time_anchors_check AFTER INSERT ON %s REFERENCING NEW TABLE AS morlet_new_anchors
      FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_time_anchors_inserted()',rel);
    EXECUTE format('CREATE TRIGGER morlet_time_anchors_append_only BEFORE UPDATE OR DELETE ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_time_anchors_append_only()',rel);
    EXECUTE format('CREATE TRIGGER morlet_time_anchors_no_truncate BEFORE TRUNCATE ON %s
      FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_time_anchors_append_only()',rel);
  END IF;
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
  RETURN rel;
END $$;

-- The anchor table of a collection; an error when anchors are not enabled.
CREATE FUNCTION public.morlet_time_anchor_relation(collection regclass)
RETURNS regclass LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_time_anchors')) INTO rel
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  IF rel IS NULL THEN RAISE EXCEPTION 'time anchors are not enabled for this collection (morlet_enable_time_anchors)'; END IF;
  RETURN rel;
END $$;

-- Serializes anchor writes per batch and per recording (transaction-scoped advisory locks). The checks after the
-- lock read rows committed by the transaction that held it, which needs READ COMMITTED: under REPEATABLE READ or
-- SERIALIZABLE the snapshot predates the lock, so the write is refused instead of risking two active anchors.
CREATE FUNCTION public.morlet_lock_time_anchors(collection regclass,batch_id text,recording_ids text[])
RETURNS void LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE r text;
BEGIN
  IF current_setting('transaction_isolation')<>'read committed' THEN
    RAISE EXCEPTION 'time anchors are written under READ COMMITTED (this transaction is %)',current_setting('transaction_isolation');
  END IF;
  IF batch_id IS NOT NULL THEN
    PERFORM pg_advisory_xact_lock(hashtextextended('morlet-anchor-batch/'||collection::oid||'/'||batch_id,0));
  END IF;
  FOR r IN SELECT DISTINCT x FROM unnest(recording_ids) x WHERE x IS NOT NULL ORDER BY x LOOP
    PERFORM pg_advisory_xact_lock(hashtextextended('morlet-anchor-rec/'||collection::oid||'/'||r,0));
  END LOOP;
END $$;

-- An integer from a JSON number or string (anchor times exceed 2^53, so clients may send them as strings);
-- NULL when absent, an error when not an integer within bigint.
CREATE FUNCTION public.morlet_json_bigint(v jsonb,what text)
RETURNS bigint LANGUAGE plpgsql IMMUTABLE SET search_path=pg_catalog AS $$
DECLARE x numeric;
BEGIN
  IF v IS NULL OR jsonb_typeof(v)='null' THEN RETURN NULL; END IF;
  IF jsonb_typeof(v) NOT IN ('number','string') OR NOT pg_input_is_valid(v#>>'{}','numeric') THEN
    RAISE EXCEPTION '% must be an integer',what;
  END IF;
  x:=(v#>>'{}')::numeric;
  IF x<>trunc(x) OR x<-9223372036854775808 OR x>9223372036854775807 THEN RAISE EXCEPTION '% must be an integer',what; END IF;
  RETURN x::bigint;
END $$;

-- Checks the active anchors of the given recordings: strictly increasing sample offsets, and strictly increasing
-- times within a segment (a segment starts at an anchor with break_before). A backward or zero time step without a
-- break is an error, never accepted implicitly (#383).
CREATE FUNCTION public.morlet_check_time_anchors(anchors regclass,recording_ids text[])
RETURNS void LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE bad record;
BEGIN
  EXECUTE format('SELECT recording_id,sample_offset,prev_sample,utc_ns,prev_utc FROM (
      SELECT x.recording_id,x.sample_offset,x.utc_ns,x.break_before,
        lag(x.sample_offset) OVER w AS prev_sample,lag(x.utc_ns) OVER w AS prev_utc
      FROM %1$s x WHERE x.recording_id=ANY($1) AND NOT x.retracted
        AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id)
      WINDOW w AS (PARTITION BY x.recording_id ORDER BY x.sample_offset,x.anchor_id)) a
    WHERE prev_sample=sample_offset OR (NOT break_before AND prev_utc>=utc_ns) LIMIT 1',anchors)
    INTO bad USING recording_ids;
  IF bad.recording_id IS NULL THEN RETURN; END IF;
  IF bad.prev_sample=bad.sample_offset THEN
    RAISE EXCEPTION 'recording %: two active time anchors at sample %',bad.recording_id,bad.sample_offset;
  END IF;
  RAISE EXCEPTION 'recording %: time anchor at sample % (% ns) does not follow the one at sample % (% ns) in time; mark a clock step with break_before',
    bad.recording_id,bad.sample_offset,bad.utc_ns,bad.prev_sample,bad.prev_utc;
END $$;

-- Statement trigger of every <c>_time_anchors table: checks the recordings the statement inserted anchors for.
CREATE FUNCTION public.morlet_time_anchors_inserted()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  PERFORM public.morlet_check_time_anchors(TG_RELID::regclass,ARRAY(SELECT DISTINCT recording_id FROM morlet_new_anchors));
  RETURN NULL;
END $$;

-- Row trigger (before insert) of every <c>_time_anchors table: every insert, direct or through the functions, runs
-- under READ COMMITTED and holds the collection's anchor-write lock until it commits, so the statement check below
-- sees every anchor committed before it. One lock per collection (not per recording in row order) cannot deadlock
-- between multi-recording inserts; anchor writes are rare. The key is the anchor table's oid, read when the trigger
-- runs (never stored in the trigger, #607), so every writer of one database agrees on it.
CREATE FUNCTION public.morlet_time_anchors_lock()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF current_setting('transaction_isolation')<>'read committed' THEN
    RAISE EXCEPTION 'time anchors are written under READ COMMITTED (this transaction is %)',current_setting('transaction_isolation');
  END IF;
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-anchor-coll/'||TG_RELID,0));
  RETURN NEW;
END $$;

-- Row and truncate trigger of every <c>_time_anchors table: anchors are append-only. A delete is allowed only as the
-- cascade of deleting their recording: from another trigger (the foreign key's), with the recording gone. The check
-- reads the collection as the deleting role, which a DELETE with a WHERE clause needs anyway (SELECT on its columns).
-- The collection is found through the foreign key, not a trigger argument (#607); without one, nothing is removed.
CREATE FUNCTION public.morlet_time_anchors_append_only()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE parent boolean; collection regclass;
BEGIN
  IF TG_OP='DELETE' AND pg_trigger_depth()>1 THEN
    collection:=public.morlet_companion_parent(TG_RELID);
    IF collection IS NULL THEN RAISE EXCEPTION 'time anchor table % has no foreign key to its collection',TG_RELID::regclass; END IF;
    EXECUTE format('SELECT EXISTS(SELECT 1 FROM %s WHERE recording_id=$1)',collection)
      INTO parent USING OLD.recording_id;
    IF NOT parent THEN RETURN OLD; END IF;
  END IF;
  RAISE EXCEPTION 'time anchors are append-only: revise or retract with morlet_revise_time_anchor';
END $$;

-- rows: JSON array of {"recording_id","sample_offset","utc_ns","uncertainty_ns","source"[,"break_before"]};
-- utc_ns is nanoseconds since 1970 (a number or a string of digits). An identical retry of batch_id returns 0; a
-- different batch under the same id is an error (batch identity covers the rows the caller can see: under row
-- security another tenant may use the same id). Returns the number of anchors written. The ordering rules are
-- checked by the table's statement trigger.
CREATE FUNCTION public.morlet_add_time_anchors(collection regclass,batch_id text,rows jsonb)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; existing jsonb; incoming jsonb; n bigint; missing text;
BEGIN
  rel:=public.morlet_time_anchor_relation(collection);
  IF jsonb_typeof(rows)<>'array' OR jsonb_array_length(rows)=0 OR batch_id='' OR batch_id LIKE 'revision:%' THEN
    RAISE EXCEPTION 'time anchor rows must be a non-empty JSON array, and batch_id non-empty and not starting with revision: (reserved for revisions)';
  END IF;
  IF EXISTS(SELECT 1 FROM jsonb_array_elements(rows) r WHERE jsonb_typeof(r)<>'object'
      OR jsonb_typeof(r->'recording_id') IS DISTINCT FROM 'string' OR jsonb_typeof(r->'source') IS DISTINCT FROM 'string'
      OR r->>'recording_id' IS NULL
      OR r->'sample_offset' IS NULL OR r->'utc_ns' IS NULL OR r->'uncertainty_ns' IS NULL OR coalesce(r->>'source','')=''
      OR (r ? 'break_before' AND jsonb_typeof(r->'break_before')<>'boolean')
      OR EXISTS(SELECT 1 FROM jsonb_object_keys(r) k
        WHERE k NOT IN ('recording_id','sample_offset','utc_ns','uncertainty_ns','source','break_before'))) THEN
    RAISE EXCEPTION 'every time anchor needs recording_id, sample_offset, utc_ns, uncertainty_ns and source, and may set break_before (boolean)';
  END IF;
  SELECT jsonb_agg(o ORDER BY o::text) INTO incoming FROM (SELECT jsonb_build_object('recording_id',r->>'recording_id',
      'sample_offset',public.morlet_json_bigint(r->'sample_offset','sample_offset'),
      'utc_ns',public.morlet_json_bigint(r->'utc_ns','utc_ns'),
      'uncertainty_ns',public.morlet_json_bigint(r->'uncertainty_ns','uncertainty_ns'),
      'source',r->>'source','break_before',coalesce((r->>'break_before')::boolean,false)) AS o
    FROM jsonb_array_elements(rows) r) x;
  IF EXISTS(SELECT 1 FROM jsonb_array_elements(incoming) r
      WHERE (r->>'sample_offset')::bigint<0 OR (r->>'uncertainty_ns')::bigint<0) THEN
    RAISE EXCEPTION 'sample_offset and uncertainty_ns must not be negative';
  END IF;
  PERFORM public.morlet_lock_time_anchors(collection,batch_id,
    ARRAY(SELECT r->>'recording_id' FROM jsonb_array_elements(incoming) r));
  EXECUTE format('SELECT jsonb_agg(o ORDER BY o::text) FROM (SELECT jsonb_build_object(''recording_id'',recording_id,
      ''sample_offset'',sample_offset,''utc_ns'',utc_ns,''uncertainty_ns'',uncertainty_ns,''source'',source,
      ''break_before'',break_before) AS o FROM %s WHERE batch_id=$1) x',rel) INTO existing USING batch_id;
  IF existing IS NOT NULL THEN
    IF existing=incoming THEN RETURN 0; END IF;
    RAISE EXCEPTION 'time anchor batch % already exists with different rows',batch_id;
  END IF;
  -- Every recording must exist and be visible to the caller (row security on the collection applies).
  EXECUTE format('SELECT r->>''recording_id'' FROM jsonb_array_elements($1) r
    WHERE NOT EXISTS(SELECT 1 FROM %s c WHERE c.recording_id=r->>''recording_id'') LIMIT 1',collection)
    INTO missing USING incoming;
  IF missing IS NOT NULL THEN RAISE EXCEPTION 'recording % does not exist or is not visible',missing; END IF;
  EXECUTE format('INSERT INTO %s(recording_id,sample_offset,utc_ns,uncertainty_ns,source,break_before,batch_id)
    SELECT r->>''recording_id'',(r->>''sample_offset'')::bigint,(r->>''utc_ns'')::bigint,(r->>''uncertainty_ns'')::bigint,
      r->>''source'',(r->>''break_before'')::boolean,$2 FROM jsonb_array_elements($1) r',rel) USING incoming,batch_id;
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n;
END $$;

-- Appends a revision of an active anchor (changes may set sample_offset, utc_ns, uncertainty_ns, source,
-- break_before) or a retraction. The old row is kept. Returns the new row's id. Not idempotent: a retry after a
-- commit finds the anchor superseded and fails; a retraction is undone by adding the anchor again.
CREATE FUNCTION public.morlet_revise_time_anchor(collection regclass,anchor_id bigint,changes jsonb DEFAULT '{}'::jsonb,
  retract boolean DEFAULT false)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; old record; rid text; new_id bigint;
BEGIN
  rel:=public.morlet_time_anchor_relation(collection);
  IF jsonb_typeof(changes)<>'object' OR EXISTS(SELECT 1 FROM jsonb_object_keys(changes) k
      WHERE k NOT IN ('sample_offset','utc_ns','uncertainty_ns','source','break_before'))
      OR (changes ? 'break_before' AND jsonb_typeof(changes->'break_before')<>'boolean')
      OR (changes ? 'source' AND coalesce(changes->>'source','')='') THEN
    RAISE EXCEPTION 'changes may only set sample_offset, utc_ns, uncertainty_ns, source (non-empty) and break_before (boolean)';
  END IF;
  EXECUTE format('SELECT recording_id FROM %s WHERE anchor_id=$1',rel) INTO rid USING anchor_id;
  PERFORM public.morlet_lock_time_anchors(collection,NULL,ARRAY[rid]);
  EXECUTE format('SELECT * FROM %1$s x WHERE x.anchor_id=$1 AND NOT x.retracted
    AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id) FOR UPDATE',rel) INTO old USING anchor_id;
  IF old.anchor_id IS NULL THEN RAISE EXCEPTION 'time anchor % is not active or not visible',anchor_id; END IF;
  EXECUTE format('INSERT INTO %s(recording_id,sample_offset,utc_ns,uncertainty_ns,source,break_before,batch_id,revision,
      supersedes,retracted) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING anchor_id',rel) INTO new_id
    USING old.recording_id,
      coalesce(public.morlet_json_bigint(changes->'sample_offset','sample_offset'),old.sample_offset),
      coalesce(public.morlet_json_bigint(changes->'utc_ns','utc_ns'),old.utc_ns),
      coalesce(public.morlet_json_bigint(changes->'uncertainty_ns','uncertainty_ns'),old.uncertainty_ns),
      coalesce(changes->>'source',old.source),coalesce((changes->>'break_before')::boolean,old.break_before),
      'revision:'||old.anchor_id,old.revision+1,old.anchor_id,retract;
  RETURN new_id;
END $$;

-- ρ for an anchor source when the caller and the recording declare none (docs/clock-drift.md, section 8, decision 2):
-- 1e-4 for measured sources, NULL (no bound) for estimates.
CREATE FUNCTION public.morlet_default_clock_rho(source text)
RETURNS float8 LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT CASE WHEN source LIKE 'estimate:%' THEN NULL ELSE 1e-4::float8 END
$$;

-- The time axis of one recording as pieces. Each piece covers samples [lo, hi) (hi NULL: to the end) and maps
-- them linearly through a reference point (n_ref, t_ref) with slope dt/dn ns per sample (integers, so time to sample
-- is exact). kind: 'between' two anchors of a segment, 'after' or 'before' an anchor (extrapolated with the slope of
-- the nearest anchor interval of the segment, or with the declared rate in a one-anchor segment), or 'start+rate'
-- when the recording has no active anchors. ua/ub, na/nb: the anchors whose interval gives the slope (for the
-- uncertainty); rho: the bound used, NULL when none is known. No rows when the recording has neither anchors nor a
-- start time. The cost is linear in the recording's active anchors.
CREATE FUNCTION public.morlet_time_pieces(collection regclass,recording_id text,rho float8 DEFAULT NULL)
RETURNS TABLE(piece integer,segment integer,lo bigint,hi bigint,n_ref bigint,t_ref numeric,dn numeric,dt numeric,
  kind text,u_ref numeric,na bigint,nb bigint,ua numeric,ub numeric,rho_used float8,period_ns numeric)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; rel regclass; active bigint:=0; num numeric; den numeric; rho_rec float8; start_ns numeric;
BEGIN
  IF collection IS NULL OR recording_id IS NULL OR (rho IS NOT NULL AND NOT (rho>=0 AND rho<1)) THEN
    RAISE EXCEPTION 'collection and recording_id are required, and rho must be in [0, 1)';
  END IF;
  EXECUTE format('SELECT sample_rate_hz,metadata FROM %s WHERE recording_id=$1',collection) INTO rec USING recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'recording % does not exist or is not visible',recording_id; END IF;
  SELECT x.num,x.den INTO num,den FROM public.morlet_rate_ratio(rec.sample_rate_hz) x;
  period_ns:=den*1000000000/num;
  IF rec.metadata#>'{time_axis,rho}' IS NOT NULL THEN
    IF jsonb_typeof(rec.metadata#>'{time_axis,rho}')<>'number' OR NOT ((rec.metadata#>>'{time_axis,rho}')::float8>=0
        AND (rec.metadata#>>'{time_axis,rho}')::float8<1) THEN
      RAISE EXCEPTION 'recording %: metadata time_axis.rho must be a number in [0, 1)',recording_id;
    END IF;
    rho_rec:=(rec.metadata#>>'{time_axis,rho}')::float8;
  END IF;
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_time_anchors')) INTO rel
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  IF rel IS NOT NULL THEN
    EXECUTE format('SELECT count(*) FROM %1$s x WHERE x.recording_id=$1 AND NOT x.retracted
      AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id)',rel) INTO active USING recording_id;
  END IF;
  -- a scalar, not a record: without the anchor table a record is never assigned, and reading a field of it fails
  -- even behind OR (#562)
  IF active=0 THEN
    start_ns:=public.morlet_recording_start_ns(rec.metadata);
    IF start_ns IS NULL THEN RETURN; END IF;
    RETURN QUERY SELECT 0,0,0::bigint,NULL::bigint,0::bigint,start_ns,num,den*1000000000,'start+rate'::text,
      NULL::numeric,NULL::bigint,NULL::bigint,NULL::numeric,NULL::numeric,NULL::float8,den*1000000000/num;
    RETURN;
  END IF;
  RETURN QUERY EXECUTE format($q$
    WITH a AS (
      SELECT x.sample_offset AS n,x.utc_ns::numeric AS t,x.uncertainty_ns::numeric AS u,x.source,
        row_number() OVER w AS i,
        (count(*) FILTER (WHERE x.break_before) OVER w - CASE WHEN first_value(x.break_before) OVER w THEN 1 ELSE 0 END)::integer AS seg
      FROM %1$s x WHERE x.recording_id=$1 AND NOT x.retracted AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id)
      WINDOW w AS (ORDER BY x.sample_offset ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)),
    b AS (
      SELECT a.*,lead(a.n) OVER o AS n_next,lead(a.t) OVER o AS t_next,lead(a.u) OVER o AS u_next,
        lead(a.seg) OVER o AS seg_next,lead(a.source) OVER o AS src_next,
        lag(a.n) OVER o AS n_prev,lag(a.t) OVER o AS t_prev,lag(a.u) OVER o AS u_prev,lag(a.seg) OVER o AS seg_prev,
        lag(a.source) OVER o AS src_prev
      FROM a WINDOW o AS (ORDER BY a.n)),
    p AS (
      -- one piece per anchor: up to the next anchor; its slope from the next anchor of the segment, else from the
      -- previous one, else the declared rate
      SELECT b.i::integer AS piece,b.seg AS segment,b.n AS lo,b.n_next AS hi,b.n AS n_ref,b.t AS t_ref,
        CASE WHEN b.seg_next=b.seg THEN (b.n_next-b.n)::numeric WHEN b.seg_prev=b.seg THEN (b.n-b.n_prev)::numeric ELSE $2 END AS dn,
        CASE WHEN b.seg_next=b.seg THEN b.t_next-b.t WHEN b.seg_prev=b.seg THEN b.t-b.t_prev ELSE $3 END AS dt,
        CASE WHEN b.seg_next=b.seg THEN 'between' ELSE 'after' END AS kind,b.u AS u_ref,
        CASE WHEN b.seg_next=b.seg THEN b.n WHEN b.seg_prev=b.seg THEN b.n_prev END AS na,
        CASE WHEN b.seg_next=b.seg THEN b.n_next WHEN b.seg_prev=b.seg THEN b.n END AS nb,
        CASE WHEN b.seg_next=b.seg THEN b.u WHEN b.seg_prev=b.seg THEN b.u_prev END AS ua,
        CASE WHEN b.seg_next=b.seg THEN b.u_next WHEN b.seg_prev=b.seg THEN b.u END AS ub,
        -- the caller's ρ, else the recording's, else the default of the anchors involved (none if one is an estimate)
        coalesce($4,$5,CASE WHEN public.morlet_default_clock_rho(b.source) IS NULL
            OR (b.seg_next=b.seg AND public.morlet_default_clock_rho(b.src_next) IS NULL)
            OR (b.seg_next IS DISTINCT FROM b.seg AND b.seg_prev=b.seg AND public.morlet_default_clock_rho(b.src_prev) IS NULL)
          THEN NULL ELSE public.morlet_default_clock_rho(b.source) END) AS rho_used
      FROM b)
    SELECT p.piece,p.segment,p.lo,p.hi,p.n_ref,p.t_ref,p.dn,p.dt,p.kind,p.u_ref,p.na,p.nb,p.ua,p.ub,p.rho_used,$6::numeric
    FROM p
    UNION ALL
    -- the samples before the first anchor, extrapolated backwards with the first piece's slope
    SELECT 0,p.segment,0::bigint,p.lo,p.n_ref,p.t_ref,p.dn,p.dt,'before',p.u_ref,p.na,p.nb,p.ua,p.ub,p.rho_used,$6::numeric
    FROM p WHERE p.piece=1 AND p.lo>0
    ORDER BY 3$q$,rel) USING recording_id,num,den*1000000000,rho,rho_rec,period_ns;
END $$;

-- The bound on the time error (ns) of sample n in a piece (docs/clock-drift.md, section 3): between two anchors,
-- (1-λ)·u_a + λ·u_b + 2ρ·min(n-n_a, n_b-n)·period; outside them, u_ref + ((u_a+u_b)/(n_b-n_a) + 2ρ·period)·d, or
-- u_ref + ρ·period·d with the declared rate. ρ NULL counts as 0: the result then assumes a linear clock.
CREATE FUNCTION public.morlet_piece_uncertainty(kind text,n bigint,n_ref bigint,u_ref numeric,na bigint,nb bigint,
  ua numeric,ub numeric,rho float8,period_ns numeric)
RETURNS numeric LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE r numeric:=coalesce(rho,0)::numeric; lam numeric; d numeric;
BEGIN
  IF kind='start+rate' THEN RETURN NULL; END IF;
  IF kind='between' THEN
    lam:=(n-na)::numeric/(nb-na);
    RETURN (1-lam)*ua+lam*ub+2*r*least(n-na,nb-n)*period_ns;
  END IF;
  d:=abs(n-n_ref);
  IF na IS NULL THEN RETURN u_ref+r*period_ns*d; END IF;
  RETURN u_ref+((ua+ub)/(nb-na)+2*r*period_ns)*d;
END $$;

-- UTC time (ns since 1970, exact numeric) of a sample, with its basis ('anchors', 'start+rate'), the bound on its
-- error in ns (NULL for start+rate: unknown), whether that bound assumes a linear clock (no ρ known), whether the
-- sample lies outside its segment's anchors (extrapolated), and the segment. No row when the recording has neither
-- anchors nor a start time.
-- The result is the row of morlet_time_pieces' piece that contains the sample, computed locally (#546): the last active
-- anchor at or before the sample (or the first one, for a sample before it) and its two neighbours, each one probe of the
-- (recording_id, sample_offset) index, so the cost no longer grows with the recording's anchors. Only the segment
-- ordinal counts the breaks before the sample.
CREATE FUNCTION public.morlet_sample_utc(collection regclass,recording_id text,sample bigint,rho float8 DEFAULT NULL)
RETURNS TABLE(utc_ns numeric,uncertainty_ns numeric,basis text,assumes_linear_clock boolean,extrapolated boolean,segment integer)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rec record; rel regclass; num numeric; den numeric; period numeric; rho_rec float8; start_ns numeric;
  cur record; nxt record; prv record; fst record; found_cur boolean; found_nxt boolean; found_prv boolean; before_first boolean:=false;
  first_n bigint; seg integer; dn numeric; dt numeric; kind text; na bigint; nb bigint; ua numeric; ub numeric;
  same_next boolean; same_prev boolean; rho_used float8; active text; rc bigint;
BEGIN
  IF sample IS NULL OR sample<0 THEN RAISE EXCEPTION 'sample must be >= 0'; END IF;
  -- the checks, messages and order of morlet_time_pieces
  IF collection IS NULL OR recording_id IS NULL OR (rho IS NOT NULL AND NOT (rho>=0 AND rho<1)) THEN
    RAISE EXCEPTION 'collection and recording_id are required, and rho must be in [0, 1)';
  END IF;
  EXECUTE format('SELECT sample_rate_hz,metadata FROM %s WHERE recording_id=$1',collection) INTO rec USING recording_id;
  IF rec.sample_rate_hz IS NULL THEN RAISE EXCEPTION 'recording % does not exist or is not visible',recording_id; END IF;
  SELECT x.num,x.den INTO num,den FROM public.morlet_rate_ratio(rec.sample_rate_hz) x;
  period:=den*1000000000/num;
  IF rec.metadata#>'{time_axis,rho}' IS NOT NULL THEN
    IF jsonb_typeof(rec.metadata#>'{time_axis,rho}')<>'number' OR NOT ((rec.metadata#>>'{time_axis,rho}')::float8>=0
        AND (rec.metadata#>>'{time_axis,rho}')::float8<1) THEN
      RAISE EXCEPTION 'recording %: metadata time_axis.rho must be a number in [0, 1)',recording_id;
    END IF;
    rho_rec:=(rec.metadata#>>'{time_axis,rho}')::float8;
  END IF;
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_time_anchors')) INTO rel
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  IF rel IS NOT NULL THEN
    active:=format('SELECT x.sample_offset AS n,x.utc_ns::numeric AS t,x.uncertainty_ns::numeric AS u,x.source,
      x.break_before FROM %1$s x WHERE x.recording_id=$1 AND NOT x.retracted
      AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id) AND ',rel);
    EXECUTE active||'x.sample_offset<=$2 ORDER BY x.sample_offset DESC LIMIT 1' INTO cur USING recording_id,sample;
    GET DIAGNOSTICS rc = ROW_COUNT;
    found_cur:=rc>0;
    IF NOT found_cur THEN                     -- before the first anchor: piece 0, extrapolated from the first one
      EXECUTE active||'true ORDER BY x.sample_offset LIMIT 1' INTO cur USING recording_id;
      GET DIAGNOSTICS rc = ROW_COUNT;
      found_cur:=rc>0;
      before_first:=found_cur;
    END IF;
  END IF;
  IF rel IS NULL OR NOT found_cur THEN
    start_ns:=public.morlet_recording_start_ns(rec.metadata);
    IF start_ns IS NULL THEN RETURN; END IF;
    RETURN QUERY SELECT start_ns+(sample-0::bigint)*(den*1000000000)/num,NULL::numeric,'start+rate'::text,false,false,0;
    RETURN;
  END IF;
  EXECUTE active||'x.sample_offset>$2 ORDER BY x.sample_offset LIMIT 1' INTO nxt USING recording_id,cur.n;
  GET DIAGNOSTICS rc = ROW_COUNT;
  found_nxt:=rc>0;
  EXECUTE active||'x.sample_offset<$2 ORDER BY x.sample_offset DESC LIMIT 1' INTO prv USING recording_id,cur.n;
  GET DIAGNOSTICS rc = ROW_COUNT;
  found_prv:=rc>0;
  IF found_prv THEN
    EXECUTE active||'true ORDER BY x.sample_offset LIMIT 1' INTO fst USING recording_id;
    first_n:=fst.n;
    -- the active breaks after the first anchor, up to this one (a break on the first anchor starts no segment): the
    -- rows not retracted, less those a revision superseded (found from the revisions, which are few)
    EXECUTE format('SELECT (SELECT count(*) FROM %1$s x WHERE x.recording_id=$1 AND x.break_before AND NOT x.retracted
        AND x.sample_offset>$2 AND x.sample_offset<=$3)
      -(SELECT count(*) FROM %1$s y JOIN %1$s x ON x.anchor_id=y.supersedes WHERE y.supersedes IS NOT NULL
        AND x.recording_id=$1 AND x.break_before AND NOT x.retracted AND x.sample_offset>$2 AND x.sample_offset<=$3)',rel)
      INTO seg USING recording_id,first_n,cur.n;
  ELSE
    seg:=0;
  END IF;
  -- the piece of anchor cur, as morlet_time_pieces builds it: its slope from the next anchor of the segment, else from
  -- the previous one, else the declared rate
  same_next:=found_nxt AND NOT nxt.break_before;
  same_prev:=found_prv AND NOT cur.break_before;
  IF same_next THEN
    kind:='between'; dn:=(nxt.n-cur.n)::numeric; dt:=nxt.t-cur.t; na:=cur.n; nb:=nxt.n; ua:=cur.u; ub:=nxt.u;
  ELSIF same_prev THEN
    kind:='after'; dn:=(cur.n-prv.n)::numeric; dt:=cur.t-prv.t; na:=prv.n; nb:=cur.n; ua:=prv.u; ub:=cur.u;
  ELSE
    kind:='after'; dn:=num; dt:=den*1000000000;
  END IF;
  -- the caller's ρ, else the recording's, else the default of the anchors involved (none if one is an estimate)
  rho_used:=coalesce(rho,rho_rec,CASE WHEN public.morlet_default_clock_rho(cur.source) IS NULL
      OR (same_next AND public.morlet_default_clock_rho(nxt.source) IS NULL)
      OR (NOT same_next AND same_prev AND public.morlet_default_clock_rho(prv.source) IS NULL)
    THEN NULL ELSE public.morlet_default_clock_rho(cur.source) END);
  IF before_first THEN kind:='before'; END IF;
  RETURN QUERY SELECT cur.t+(sample-cur.n)*dt/dn,
    public.morlet_piece_uncertainty(kind,sample,cur.n,cur.u,na,nb,ua,ub,rho_used,period),
    'anchors'::text,rho_used IS NULL,kind IN ('before','after') AND sample<>cur.n,seg;
END $$;

-- The first sample n with t_ref + (n - n_ref)·dt/dn >= t_ns, exactly (integer arithmetic).
CREATE FUNCTION public.morlet_piece_ceil(t_ns numeric,n_ref bigint,t_ref numeric,dn numeric,dt numeric)
RETURNS numeric LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
DECLARE a numeric:=(t_ns-t_ref)*dn; k numeric;
BEGIN
  k:=ceil(a/dt);
  RETURN n_ref+CASE WHEN (k-1)*dt>=a THEN k-1 WHEN k*dt<a THEN k+1 ELSE k END;
END $$;

-- The samples whose UTC time lies in [t_start_ns, t_end_ns), as one row per maximal contiguous range. With anchors
-- that step backwards (break_before), some times in the interval occur twice, and the interval can map to several
-- disjoint ranges: every one is returned, and all are marked ambiguous, never one picked silently. Each range carries its basis and the error bounds at its first and
-- last sample. No rows when no sample's time lies in the interval, or when the recording has neither anchors nor a
-- start time.
CREATE FUNCTION public.morlet_utc_to_samples(collection regclass,recording_id text,t_start_ns numeric,t_end_ns numeric,
  rho float8 DEFAULT NULL)
RETURNS TABLE(start_sample bigint,end_sample bigint,basis text,ambiguous boolean,extrapolated boolean,
  start_uncertainty_ns numeric,end_uncertainty_ns numeric,assumes_linear_clock boolean)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF t_start_ns IS NULL OR t_end_ns IS NULL OR t_end_ns<t_start_ns THEN
    RAISE EXCEPTION 't_start_ns and t_end_ns are required and t_end_ns >= t_start_ns';
  END IF;
  RETURN QUERY
  WITH p AS (SELECT * FROM public.morlet_time_pieces(collection,recording_id,rho)),
    r AS (SELECT p.*,greatest(p.lo,public.morlet_piece_ceil(t_start_ns,p.n_ref,p.t_ref,p.dn,p.dt))::bigint AS a,
        CASE WHEN p.hi IS NULL THEN public.morlet_piece_ceil(t_end_ns,p.n_ref,p.t_ref,p.dn,p.dt)
          ELSE least(p.hi,public.morlet_piece_ceil(t_end_ns,p.n_ref,p.t_ref,p.dn,p.dt)) END::bigint AS b
      FROM p),
    nonempty AS (SELECT r.*,lag(r.b) OVER (ORDER BY r.a) AS prev_b,
        r.t_ref+(r.a-r.n_ref)*r.dt/r.dn AS tf,r.t_ref+(r.b-1-r.n_ref)*r.dt/r.dn AS tl FROM r WHERE r.a<r.b),
    -- ambiguous: two segments contribute samples whose times overlap, so some time in the range occurs twice (even
    -- when their sample ranges are adjacent and merge into one). Pieces of one segment never overlap in time, so a
    -- sweep in time order finds it: a piece that starts at or before the latest end of the pieces before it.
    sweep AS (SELECT nonempty.tf,max(nonempty.tl) OVER (ORDER BY nonempty.tf,nonempty.a
        ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS prev_tl FROM nonempty),
    amb AS (SELECT coalesce(bool_or(sweep.tf<=sweep.prev_tl),false) AS v FROM sweep),
    grp AS (SELECT nonempty.*,sum(CASE WHEN nonempty.prev_b=nonempty.a THEN 0 ELSE 1 END) OVER (ORDER BY nonempty.a) AS g
      FROM nonempty),
    ranges AS (SELECT min(grp.a) AS a,max(grp.b) AS b,
        bool_or(grp.kind IN ('before','after') AND NOT (grp.a=grp.n_ref AND grp.b=grp.n_ref+1)) AS ext,
        bool_or(grp.kind<>'start+rate' AND grp.rho_used IS NULL) AS lin,bool_and(grp.kind='start+rate') AS sr
      FROM grp GROUP BY grp.g)
  SELECT ranges.a,ranges.b,CASE WHEN ranges.sr THEN 'start+rate' ELSE 'anchors' END,
    (SELECT amb.v FROM amb) OR count(*) OVER ()>1,ranges.ext,
    (SELECT s.uncertainty_ns FROM public.morlet_sample_utc(collection,recording_id,ranges.a,rho) s),
    (SELECT s.uncertainty_ns FROM public.morlet_sample_utc(collection,recording_id,ranges.b-1,rho) s),ranges.lin
  FROM ranges ORDER BY ranges.a;
END $$;

-- The sample at or after a UTC time: in each piece of the time axis (morlet_time_pieces) whose span reaches t_ns,
-- the first sample with T(n) >= t_ns, so exactly one on a time axis that never steps back, and the anchor's own
-- sample at an anchor's time. After a backward or zero step (break_before) a time can lie in several segments;
-- every candidate is returned, marked ambiguous. gap: after a forward jump between two segments, t_ns lies after the
-- earlier segment's last sample and more than one sample period (on the later segment's own line) before the later
-- segment's first sample, which is returned. before_start: t_ns is before the time of sample 0.
-- No row when the recording has neither anchors nor a start time.
CREATE FUNCTION public.morlet_utc_to_sample(collection regclass,recording_id text,t_ns numeric,rho float8 DEFAULT NULL)
RETURNS TABLE(sample bigint,utc_ns numeric,basis text,ambiguous boolean,gap boolean,before_start boolean,
  extrapolated boolean,uncertainty_ns numeric,assumes_linear_clock boolean)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  IF t_ns IS NULL THEN RAISE EXCEPTION 't_ns is required'; END IF;
  RETURN QUERY
  WITH p AS (SELECT x.*,
        -- whether the previous piece's last sample is before t_ns, exactly: its first sample at or after t_ns lies
        -- beyond it
        public.morlet_piece_ceil(t_ns,lag(x.n_ref) OVER o,lag(x.t_ref) OVER o,lag(x.dn) OVER o,lag(x.dt) OVER o)>=x.lo AS prev_before,
        x.segment<>lag(x.segment) OVER o AS starts_segment
      FROM public.morlet_time_pieces(collection,recording_id,rho) x WINDOW o AS (ORDER BY x.lo)),
    c AS (SELECT p.*,public.morlet_piece_ceil(t_ns,p.n_ref,p.t_ref,p.dn,p.dt) AS k FROM p),
    hit AS (SELECT c.*,greatest(c.lo,c.k)::bigint AS n FROM c
      -- within a piece's own span, or before it but after the previous piece's last sample (a forward jump, or a
      -- slope change inside a segment), or before sample 0
      WHERE (c.k>=c.lo AND (c.hi IS NULL OR c.k<c.hi)) OR (c.k<c.lo AND (c.lo=0 OR c.prev_before)))
  SELECT hit.n,hit.t_ref+(hit.n-hit.n_ref)*hit.dt/hit.dn,CASE WHEN hit.kind='start+rate' THEN 'start+rate' ELSE 'anchors' END,
    count(*) OVER ()>1,hit.k<hit.lo AND hit.lo>0 AND coalesce(hit.starts_segment,false),hit.k<hit.lo AND hit.lo=0,
    hit.kind IN ('before','after') AND hit.n<>hit.n_ref,
    public.morlet_piece_uncertainty(hit.kind,hit.n,hit.n_ref,hit.u_ref,hit.na,hit.nb,hit.ua,hit.ub,hit.rho_used,hit.period_ns),
    hit.kind<>'start+rate' AND hit.rho_used IS NULL
  FROM hit ORDER BY hit.n;
END $$;

-- A digest of a recording's active time anchors, to record with derived data (for example context placed by time),
-- so that placements made under other anchors can be found. 'start+rate' when it has none.
CREATE FUNCTION public.morlet_time_axis_version(collection regclass,recording_id text)
RETURNS text LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; d text;
BEGIN
  EXECUTE format('SELECT 1 FROM %s WHERE recording_id=$1',collection) INTO d USING recording_id;
  IF d IS NULL THEN RAISE EXCEPTION 'recording % does not exist or is not visible',recording_id; END IF;
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_time_anchors')) INTO rel
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  IF rel IS NULL THEN RETURN 'start+rate'; END IF;
  EXECUTE format('SELECT ''anchors:''||md5(jsonb_agg(jsonb_build_array(x.sample_offset,x.utc_ns,x.uncertainty_ns,
      x.break_before,x.source) ORDER BY x.sample_offset)::text) FROM %1$s x WHERE x.recording_id=$1 AND NOT x.retracted
      AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.anchor_id)',rel) INTO d USING recording_id;
  RETURN coalesce(d,'start+rate');
END $$;

-- Creates an acquisition, or verifies that an identical one exists (returns false).
CREATE FUNCTION public.morlet_create_acquisition(collection regclass,acquisition_id text,machine text,
  origin_utc timestamptz DEFAULT NULL,metadata jsonb DEFAULT '{}'::jsonb)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; existing record;
BEGIN
  IF collection IS NULL OR acquisition_id IS NULL OR machine IS NULL OR metadata IS NULL THEN
    RAISE EXCEPTION 'only origin_utc may be NULL';
  END IF;
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  -- One creator per acquisition at a time (#227): a concurrent identical call waits here, then (READ COMMITTED)
  -- the check below sees the committed row and returns false instead of failing with a unique violation.
  -- (ON CONFLICT is not used: under row security it applies the read policy to the new row, which an
  -- acquisition without a channel does not pass yet.)
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-acq/'||collection::oid||'/'||acquisition_id,0));
  EXECUTE format('SELECT machine,origin_utc,metadata FROM %s WHERE acquisition_id=$1',rel.acq) INTO existing USING acquisition_id;
  IF existing.machine IS NOT NULL THEN
    IF existing.machine=machine AND existing.origin_utc IS NOT DISTINCT FROM origin_utc AND existing.metadata=metadata THEN
      RETURN false;
    END IF;
    RAISE EXCEPTION 'acquisition % already exists with different attributes',acquisition_id;
  END IF;
  EXECUTE format('INSERT INTO %s(acquisition_id,machine,origin_utc,metadata) VALUES ($1,$2,$3,$4)',rel.acq)
    USING acquisition_id,machine,origin_utc,metadata;
  RETURN true;
END $$;

-- Adds a channel recording to an acquisition, or verifies an identical membership.
CREATE FUNCTION public.morlet_add_acquisition_channel(collection regclass,acquisition_id text,recording_id text,
  role text,offset_ns bigint DEFAULT 0,clock_source text DEFAULT 'daq',offset_uncertainty_ns bigint DEFAULT NULL)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; existing record; n bigint;
BEGIN
  IF collection IS NULL OR acquisition_id IS NULL OR recording_id IS NULL OR role IS NULL OR offset_ns IS NULL
    OR clock_source IS NULL THEN
    RAISE EXCEPTION 'only offset_uncertainty_ns may be NULL';
  END IF;
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  -- One writer per acquisition and per recording at a time (#227), in a fixed order: a concurrent identical
  -- membership waits, then sees the committed row and returns false; a taken role is refused with a message.
  PERFORM pg_advisory_xact_lock(k) FROM unnest(ARRAY[
      hashtextextended('morlet-acq/'||collection::oid||'/'||acquisition_id,0),
      hashtextextended('morlet-acq-rec/'||collection::oid||'/'||recording_id,0)]) k ORDER BY k;
  EXECUTE format('SELECT * FROM %s WHERE recording_id=$1',rel.channels) INTO existing USING recording_id;
  IF existing.recording_id IS NOT NULL THEN
    IF existing.acquisition_id=acquisition_id AND existing.role=role AND existing.offset_ns=offset_ns
      AND existing.clock_source=clock_source AND existing.offset_uncertainty_ns IS NOT DISTINCT FROM offset_uncertainty_ns THEN
      RETURN false;
    END IF;
    RAISE EXCEPTION 'recording % already belongs to an acquisition with different attributes',recording_id;
  END IF;
  IF row_security_active(rel.acq) THEN
    EXECUTE format('SELECT count(*) FROM %s WHERE acquisition_id=$1',rel.acq) INTO n USING acquisition_id;
    IF n=0 THEN
      RAISE EXCEPTION 'acquisition % does not exist or is not visible to this role',acquisition_id
        USING HINT='Under row security, a channel joins an acquisition the caller can see: one with a visible channel, or one created in the same transaction.';
    END IF;
  END IF;
  EXECUTE format('SELECT count(*) FROM %s WHERE acquisition_id=$1 AND role=$2',rel.channels) INTO n USING acquisition_id,role;
  IF n>0 THEN
    RAISE EXCEPTION 'role % of acquisition % is already taken by another recording',role,acquisition_id;
  END IF;
  -- A synchronous group (#292) is fixed when it is declared.
  IF EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel.acq AND attname='sync_roles' AND NOT attisdropped) THEN
    EXECUTE format('SELECT count(*) FROM %s WHERE acquisition_id=$1 AND sync_roles IS NOT NULL',rel.acq) INTO n USING acquisition_id;
    IF n>0 THEN RAISE EXCEPTION 'acquisition % is synchronous: its members are fixed',acquisition_id; END IF;
  END IF;
  EXECUTE format('INSERT INTO %s(acquisition_id,recording_id,role,offset_ns,clock_source,offset_uncertainty_ns)
    VALUES ($1,$2,$3,$4,$5,$6)',rel.channels)
    USING acquisition_id,recording_id,role,offset_ns,clock_source,offset_uncertainty_ns;
  RETURN true;
END $$;

-- Absolute start (ns since 1970) of a context segment, or NULL when its recording is not
-- in an acquisition with origin_utc.
CREATE FUNCTION public.morlet_segment_start_ns(collection regclass,segment_id bigint)
RETURNS numeric LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE ctx record; acq record; t numeric;
BEGIN
  SELECT * INTO ctx FROM public.morlet_context_relations(collection);
  SELECT * INTO acq FROM public.morlet_acquisition_relations(collection);
  EXECUTE format('SELECT extract(epoch FROM a.origin_utc)*1000000000+public.morlet_sample_time_ns(r.sample_rate_hz,ch.offset_ns,s.start_sample)
    FROM %s s JOIN %s r ON r.recording_id=s.recording_id JOIN %s ch ON ch.recording_id=s.recording_id
      JOIN %s a ON a.acquisition_id=ch.acquisition_id WHERE s.segment_id=$1',ctx.segments,collection,acq.channels,acq.acq)
    INTO t USING segment_id;
  RETURN t;
END $$;

-- Context in acquisition time: rows {"key","value","t_start_ns"[,"t_end_ns"]} are mapped to
-- every channel of the acquisition in its own sample coordinates (morlet_time_to_samples)
-- and added with morlet_add_context under batch '<batch_id>@<acquisition_id>/<role>'. Intervals that map to
-- no sample on a channel are skipped there. Returns the rows added over all channels; an
-- identical retry returns 0.
CREATE FUNCTION public.morlet_add_acquisition_context(collection regclass,acquisition_id text,batch_id text,rows jsonb)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; ch record; mapped jsonb; n bigint:=0;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  IF jsonb_typeof(rows)<>'array' OR jsonb_array_length(rows)=0 THEN RAISE EXCEPTION 'rows must be a non-empty JSON array'; END IF;
  IF EXISTS(SELECT 1 FROM jsonb_array_elements(rows) r WHERE r->>'key' IS NULL OR r->'value' IS NULL OR r->>'t_start_ns' IS NULL) THEN
    RAISE EXCEPTION 'every row needs key, value and t_start_ns';
  END IF;
  FOR ch IN EXECUTE format('SELECT c.recording_id,c.role,c.offset_ns,r.sample_rate_hz FROM %s c JOIN %s r ON r.recording_id=c.recording_id
      WHERE c.acquisition_id=$1 ORDER BY c.role',rel.channels,collection) USING acquisition_id
  LOOP
    SELECT jsonb_agg(CASE WHEN r->>'t_end_ns' IS NULL
        THEN jsonb_build_object('recording_id',ch.recording_id,'key',r->>'key','value',r->'value',
          'start_sample',(public.morlet_time_to_samples(ch.sample_rate_hz,ch.offset_ns,(r->>'t_start_ns')::bigint,(r->>'t_start_ns')::bigint)).start_sample)
        ELSE jsonb_build_object('recording_id',ch.recording_id,'key',r->>'key','value',r->'value',
          'start_sample',m.start_sample,'end_sample',m.end_sample) END)
      INTO mapped
    FROM jsonb_array_elements(rows) r
      LEFT JOIN LATERAL public.morlet_time_to_samples(ch.sample_rate_hz,ch.offset_ns,(r->>'t_start_ns')::bigint,
        coalesce((r->>'t_end_ns')::bigint,(r->>'t_start_ns')::bigint)) m ON true
    WHERE r->>'t_end_ns' IS NULL OR m.end_sample>m.start_sample;
    IF mapped IS NOT NULL THEN
      n:=n+public.morlet_add_context(collection,batch_id||'@'||acquisition_id||'/'||ch.role,mapped);
    END IF;
  END LOOP;
  IF NOT FOUND THEN RAISE EXCEPTION 'acquisition % has no visible channels',acquisition_id; END IF;
  RETURN n;
END $$;

-- One acquisition-time interval read from every channel, each in its own samples
-- (at most 32768 per channel, clamped to the recording's length).
CREATE FUNCTION public.morlet_read_acquisition(collection regclass,acquisition_id text,t_start_ns bigint,t_end_ns bigint)
RETURNS TABLE(role text,recording_id text,sample_rate_hz float8,start_sample bigint,end_sample bigint,
  start_time_ns numeric,samples float8[])
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; ch record; m record; recording_end bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  FOR ch IN EXECUTE format('SELECT c.recording_id,c.role,c.offset_ns,r.sample_rate_hz,(r.checkpoint->>''end'')::bigint AS n
      FROM %s c JOIN %s r ON r.recording_id=c.recording_id WHERE c.acquisition_id=$1 ORDER BY c.role',rel.channels,collection)
    USING acquisition_id
  LOOP
    SELECT * INTO m FROM public.morlet_time_to_samples(ch.sample_rate_hz,ch.offset_ns,t_start_ns,t_end_ns);
    recording_end:=least(m.end_sample,ch.n);
    CONTINUE WHEN recording_end<=m.start_sample;
    IF recording_end-m.start_sample>32768 THEN
      RAISE EXCEPTION 'channel % would return % samples; read at most 32768 per channel',ch.role,recording_end-m.start_sample;
    END IF;
    RETURN QUERY SELECT ch.role,ch.recording_id,ch.sample_rate_hz,m.start_sample,recording_end,
      public.morlet_sample_time_ns(ch.sample_rate_hz,ch.offset_ns,m.start_sample),i.samples
      FROM public.morlet_read_interval(collection,ch.recording_id,m.start_sample,recording_end) i;
  END LOOP;
END $$;

-- As morlet_read_acquisition, with each channel's samples as raw IEEE 754 float64 values, little-endian,
-- 8 bytes each (as morlet_read_interval_raw), read in one statement; up to 16,777,216 samples per
-- channel; encoded collections only.
CREATE FUNCTION public.morlet_read_acquisition_raw(collection regclass,acquisition_id text,t_start_ns bigint,t_end_ns bigint)
RETURNS TABLE(role text,recording_id text,sample_rate_hz float8,start_sample bigint,end_sample bigint,
  start_time_ns numeric,samples bytea)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  RETURN QUERY EXECUTE format('SELECT w.role,w.recording_id,w.sample_rate_hz,w.s,w.e,
      public.morlet_sample_time_ns(w.sample_rate_hz,w.offset_ns,w.s),public.morlet_read_interval_raw($1,w.recording_id,w.s,w.e)
    FROM (SELECT c.role,c.recording_id,c.offset_ns,r.sample_rate_hz,m.start_sample AS s,
        least(m.end_sample,(r.checkpoint->>''end'')::bigint) AS e
      FROM %s c JOIN %s r ON r.recording_id=c.recording_id
        CROSS JOIN LATERAL public.morlet_time_to_samples(r.sample_rate_hz,c.offset_ns,$3,$4) m
      WHERE c.acquisition_id=$2) w
    WHERE w.e>w.s ORDER BY w.role',rel.channels,collection)
    USING collection,acquisition_id,t_start_ns,t_end_ns;
END $$;

-- Compares one occurrence of a context on every channel of an acquisition, side by side:
-- for each channel, the non-stale segment with exactly this context and occurrence is
-- compared with morlet_compare_summary (status 'no_segment' when a channel has none).
CREATE FUNCTION public.morlet_compare_acquisition(collection regclass,acquisition_id text,context jsonb,occurrence jsonb,
  match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],min_history integer DEFAULT 5,max_candidates integer DEFAULT 10000,
  before_only boolean DEFAULT false,score_values text[] DEFAULT ARRAY['duration_s','std','crest','kurtosis'])
RETURNS TABLE(role text,recording_id text,segment_id bigint,score float8,score_quantile float8,top_value text,
  top_relative_deviation float8,duration_relative_deviation float8,calibrated_score float8,hist_n integer,status text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; ctx record; ch record; seg bigint;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  SELECT * INTO ctx FROM public.morlet_context_relations(collection);
  FOR ch IN EXECUTE format('SELECT c.recording_id,c.role FROM %s c WHERE c.acquisition_id=$1 ORDER BY c.role',rel.channels)
    USING acquisition_id
  LOOP
    EXECUTE format('SELECT min(s.segment_id) FROM %s s WHERE s.recording_id=$1 AND NOT s.stale AND s.context=$2 AND s.occurrence=$3',
      ctx.segments) INTO seg USING ch.recording_id,context,occurrence;
    IF seg IS NULL THEN
      RETURN QUERY SELECT ch.role,ch.recording_id,NULL::bigint,NULL::float8,NULL::float8,NULL::text,NULL::float8,NULL::float8,
        NULL::float8,NULL::integer,'no_segment'::text;
      CONTINUE;
    END IF;
    RETURN QUERY SELECT ch.role,ch.recording_id,seg,s.score,s.score_quantile,s.top_value,s.top_relative_deviation,
      s.duration_relative_deviation,s.calibrated_score,s.hist_n,s.status
      FROM public.morlet_compare_summary(collection,seg,match_keys,metadata_filter,exclude_labels,min_history,max_candidates,
        before_only,score_values) s;
  END LOOP;
END $$;

-- Builds context segments and their values on every channel of an acquisition. Each
-- channel's segments are trimmed by its clock uncertainty, ceil(offset_uncertainty_ns *
-- rate / 1e9) samples at each end, so samples that may belong to a neighbouring context
-- interval are left out. Returns the number of new segments over all channels.
CREATE FUNCTION public.morlet_build_acquisition_segments(collection regclass,acquisition_id text,keys text[],
  occurrence_keys text[] DEFAULT '{}'::text[],min_samples integer DEFAULT 1)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; ch record; n bigint:=0;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  FOR ch IN EXECUTE format('SELECT c.recording_id,public.morlet_ns_to_samples(coalesce(c.offset_uncertainty_ns,0)::numeric,r.sample_rate_hz,true)::integer AS trim FROM %s c JOIN %s r ON r.recording_id=c.recording_id WHERE c.acquisition_id=$1
      ORDER BY c.role',rel.channels,collection) USING acquisition_id
  LOOP
    n:=n+public.morlet_build_context_segments(collection,ch.recording_id,keys,occurrence_keys,min_samples,ch.trim);
    PERFORM public.morlet_build_context_values(collection,ch.recording_id,100000);
  END LOOP;
  IF NOT FOUND THEN RAISE EXCEPTION 'acquisition % has no visible channels',acquisition_id; END IF;
  RETURN n;
END $$;

-- Nearest past segments of the same context: the history of morlet_compare_summary
-- (same filters, budget and before_only), ranked by the root mean square over
-- score_values of (x_query - x_history) / |history median|, ties by recording and
-- start, skipping values whose median is zero or negligible (morlet_compare_to_history's
-- zero_median). vals are the history segment's stored values, labels its overlapping active
-- labels. top_k up to 1000, so a caller can also draw the whole history distribution.
CREATE FUNCTION public.morlet_history_neighbors(collection regclass,segment_id bigint,
  match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],top_k integer DEFAULT 10,max_candidates integer DEFAULT 10000,
  before_only boolean DEFAULT false,score_values text[] DEFAULT ARRAY['duration_s','std','crest','kurtosis'])
RETURNS TABLE(neighbor_segment_id bigint,recording_id text,start_sample bigint,end_sample bigint,occurrence jsonb,
  distance float8,vals float8[],labels jsonb)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; q record; qr record; match jsonb; history text; n bigint; cutoff numeric;
  names text[]:=public.morlet_simple_value_names(); ords integer[];
BEGIN
  IF top_k NOT BETWEEN 1 AND 1000 OR max_candidates<1 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid top_k (1..1000), max_candidates or metadata filter';
  END IF;
  IF cardinality(score_values)=0 OR NOT score_values <@ names THEN
    RAISE EXCEPTION 'score_values must be a non-empty subset of %',names;
  END IF;
  ords:=ARRAY(SELECT o::integer FROM unnest(names) WITH ORDINALITY AS t(nm,o) WHERE nm=ANY(score_values) ORDER BY o);
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  SELECT * INTO q FROM public.morlet_comparable_segment(collection,segment_id);
  match:=public.morlet_context_match(q.context,match_keys);
  EXECUTE format('SELECT sample_rate_hz,channel,unit FROM %s WHERE recording_id=$1',collection) INTO qr USING q.recording_id;
  cutoff:=CASE WHEN before_only THEN public.morlet_segment_start_ns(collection,q.segment_id) END;
  IF before_only AND cutoff IS NULL THEN
    RAISE EXCEPTION 'before_only needs the segment''s recording in an acquisition with origin_utc';
  END IF;
  history:=public.morlet_history_sql(collection,false,cutoff);
  EXECUTE 'SELECT count(*) FROM ('||history||' LIMIT $9) h' INTO n
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      max_candidates::bigint+1;
  IF n>max_candidates THEN
    RAISE EXCEPTION 'history exceeds % segments; narrow match_keys or the metadata filter',max_candidates;
  END IF;
  RETURN QUERY EXECUTE format('WITH hist AS MATERIALIZED ('||history||'),
      med AS (SELECT o,percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[o]) AS m FROM hist h, unnest($10) o GROUP BY o),
      lv AS (SELECT CASE WHEN $12=''simple-v1'' THEN public.morlet_simple_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[array_position(public.morlet_simple_value_names(),''rms'')]))
        ELSE public.morlet_value_floors(percentile_cont(0.5) WITHIN GROUP (ORDER BY h.vals[array_position(public.morlet_simple_value_names(),''rms'')]),(SELECT array_agg(public.morlet_quantised_step(ARRAY(SELECT h2.vals[o] FROM hist h2)) ORDER BY o) FROM generate_series(1,cardinality(public.morlet_simple_value_names())) o),$12) END AS fl FROM hist h),
      d AS (SELECT h.segment_id,sqrt(avg(((($9)[med.o]-h.vals[med.o])/abs(med.m))^2)) AS dist
        FROM hist h CROSS JOIN med CROSS JOIN lv WHERE abs(med.m)>lv.fl[med.o] GROUP BY h.segment_id)
    SELECT h.segment_id,h.recording_id,h.start_sample,h.end_sample,h.occurrence,d.dist,h.vals,
      coalesce((SELECT jsonb_agg(jsonb_build_object(''label_id'',l.label_id,''label'',l.label,''note'',l.note) ORDER BY l.label_id)
        FROM %s l WHERE l.recording_id=h.recording_id AND NOT l.retracted
          AND l.start_sample<h.end_sample AND h.start_sample<l.end_sample),''[]''::jsonb)
    FROM hist h JOIN d ON d.segment_id=h.segment_id
    ORDER BY d.dist,h.recording_id,h.start_sample LIMIT $11',rel.labels)
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,
      q.vals,ords,top_k,public.morlet_value_rules(collection);
END $$;

-- Level track (local-level Kalman filter, model local-level-v1) of one segment value
-- over the episodes of a segment's history: the segments morlet_compare_summary would
-- compare with (same context for match_keys, rate, channel, unit, metadata_filter and
-- exclude_labels; other occurrences), restricted to the query's machine and to segments
-- starting before the query and at or after since_utc, followed by the query segment.
-- Computed at query time from the stored values; nothing is persisted.
--   y = ln(value) with transform 'log' (a value <= 0 is reported as invalid_value and
--   skipped; there is no epsilon), or the value itself with transform 'none'.
--   Level x: x_k = x_{k-1} + w, Var(w) = process_variance_per_hour * hours since the
--   last valid episode; y_k = x_k + v, Var(v) = observation_variance (units of y squared).
--   The first valid episode sets x = y, Var(x) = observation_variance (the diffuse-prior limit).
-- Episodes are ordered by start time, then segment id; equal start times add no process
-- variance. level_var is the uncertainty of the level; innovation_var
-- (= predicted_level_var + observation_variance) is the model-based variance of the
-- observation predicted before it was seen. Gaussian, independent errors are assumed:
-- correlated or overlapping episodes make both variances too small.
CREATE FUNCTION public.morlet_level_track(collection regclass,segment_id bigint,
  process_variance_per_hour float8,observation_variance float8,value_name text DEFAULT 'std',
  transform text DEFAULT 'log',match_keys text[] DEFAULT '{}'::text[],metadata_filter jsonb DEFAULT '{}'::jsonb,
  exclude_labels text[] DEFAULT '{}'::text[],since_utc timestamptz DEFAULT '-infinity',max_candidates integer DEFAULT 10000)
RETURNS TABLE(episode integer,episode_segment_id bigint,occurrence jsonb,start_ns numeric,hours_since_previous float8,
  observed float8,y float8,predicted_level float8,predicted_level_var float8,innovation float8,innovation_var float8,
  standardized_innovation float8,level float8,level_var float8,status text,model text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE acq record; q record; qr record; match jsonb; history text; n bigint; cutoff numeric; machine text;
  ord integer:=array_position(public.morlet_simple_value_names(),value_name); since numeric; r record;
  m float8; p float8; last_t numeric; k float8;
BEGIN
  IF ord IS NULL THEN
    RAISE EXCEPTION 'value_name must be one of %',public.morlet_simple_value_names();
  END IF;
  IF transform NOT IN ('log','none') THEN RAISE EXCEPTION 'transform must be log or none'; END IF;
  IF NOT (process_variance_per_hour>=0 AND process_variance_per_hour<'Infinity')
    OR NOT (observation_variance>0 AND observation_variance<'Infinity') THEN
    RAISE EXCEPTION 'process_variance_per_hour must be finite and >= 0, observation_variance finite and > 0';
  END IF;
  IF max_candidates<1 OR jsonb_typeof(metadata_filter)<>'object' THEN
    RAISE EXCEPTION 'invalid max_candidates or metadata filter';
  END IF;
  SELECT * INTO acq FROM public.morlet_acquisition_relations(collection);
  SELECT * INTO q FROM public.morlet_comparable_segment(collection,segment_id);
  match:=public.morlet_context_match(q.context,match_keys);
  EXECUTE format('SELECT sample_rate_hz,channel,unit FROM %s WHERE recording_id=$1',collection) INTO qr USING q.recording_id;
  cutoff:=public.morlet_segment_start_ns(collection,q.segment_id);
  IF cutoff IS NULL THEN
    RAISE EXCEPTION 'a level track needs the segment''s recording in an acquisition with origin_utc';
  END IF;
  EXECUTE format('SELECT a.machine FROM %s ch JOIN %s a ON a.acquisition_id=ch.acquisition_id WHERE ch.recording_id=$1',
    acq.channels,acq.acq) INTO machine USING q.recording_id;
  since:=CASE WHEN isfinite(since_utc) THEN extract(epoch FROM since_utc)*1000000000 END;
  IF since IS NOT NULL AND cutoff<since THEN RAISE EXCEPTION 'the segment starts before since_utc'; END IF;
  history:=format('SELECT h.segment_id,h.occurrence,h.vals[$9] AS x,
      extract(epoch FROM a.origin_utc)*1000000000+public.morlet_sample_time_ns(r.sample_rate_hz,ch.offset_ns,h.start_sample) AS t
    FROM (%s) h JOIN %s r ON r.recording_id=h.recording_id JOIN %s ch ON ch.recording_id=h.recording_id
      JOIN %s a ON a.acquisition_id=ch.acquisition_id WHERE a.machine=$10',
    public.morlet_history_sql(collection,false,cutoff),collection,acq.channels,acq.acq);
  history:='SELECT * FROM ('||history||') e WHERE $11::numeric IS NULL OR e.t>=$11';
  EXECUTE 'SELECT count(*) FROM ('||history||' LIMIT $12) c' INTO n
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,ord,machine,since,
      max_candidates::bigint;
  IF n+1>max_candidates THEN
    RAISE EXCEPTION 'track exceeds % episodes; narrow match_keys, the metadata filter or since_utc',max_candidates;
  END IF;
  episode:=0; model:='local-level-v1';
  FOR r IN EXECUTE history||' UNION ALL SELECT $1,$7,$12,$13 ORDER BY t,segment_id'
    USING q.segment_id,match,qr.sample_rate_hz,qr.channel,qr.unit,metadata_filter,q.occurrence,exclude_labels,ord,machine,since,
      q.vals[ord],cutoff
  LOOP
    episode:=episode+1; episode_segment_id:=r.segment_id; occurrence:=r.occurrence; start_ns:=r.t; observed:=r.x;
    y:=CASE WHEN transform='none' THEN r.x WHEN r.x>0 THEN ln(r.x) END;
    hours_since_previous:=CASE WHEN last_t IS NOT NULL THEN ((r.t-last_t)/3600000000000)::float8 END;
    predicted_level:=m;
    predicted_level_var:=p+process_variance_per_hour*hours_since_previous;
    innovation_var:=predicted_level_var+observation_variance;
    innovation:=y-predicted_level;
    standardized_innovation:=innovation/sqrt(innovation_var);
    IF y IS NULL THEN
      status:='invalid_value';
    ELSIF m IS NULL THEN
      m:=y; p:=observation_variance; last_t:=r.t; status:='initialized';
    ELSE
      k:=predicted_level_var/innovation_var;
      m:=m+k*innovation; p:=predicted_level_var*observation_variance/innovation_var; last_t:=r.t; status:='ok';
    END IF;
    level:=CASE WHEN status='invalid_value' THEN NULL ELSE m END;
    level_var:=CASE WHEN status='invalid_value' THEN NULL ELSE p END;
    RETURN NEXT;
  END LOOP;
END $$;

-- Integrity scrub (SQL 0.3.5, #193). Re-reads every chunk of up to max_recordings recordings after
-- after_recording (in recording_id order; call again with the last returned id to continue) and reports, per
-- recording, the chunks and samples it read and every problem found, without changing anything: a chunk that
-- does not decode (structure, CRC-32C) to its sample_count, a missing or wrong chunk summary (collections with
-- summaries), a gap or overlap between chunks, and chunks that do not end where the checkpoint says. At most 100
-- problems are listed per recording, then their number. Reads follow privileges and row security: run it as a
-- role that sees every row, or hidden chunks are reported as gaps.
CREATE FUNCTION public.morlet_verify(collection regclass,after_recording text DEFAULT NULL,
  max_recordings integer DEFAULT 100)
RETURNS TABLE(recording_id text,chunks bigint,samples bigint,problems text[])
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; r record; c record; expected bigint; found bigint; checks text; mem record; src text;
  gone boolean; sync record; grp record; grp_end boolean; grp_bounds boolean;
BEGIN
  IF max_recordings IS NULL OR max_recordings NOT BETWEEN 1 AND 100000 THEN
    RAISE EXCEPTION 'max_recordings must be 1..100000';
  END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  SELECT to_regclass(format('%s_acq',collection::text)) AS acq,to_regclass(format('%s_acq_channels',collection::text)) AS channels
    INTO sync;
  IF sync.acq IS NULL OR NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=sync.acq AND attname='sync_roles'
      AND NOT attisdropped) THEN
    sync:=NULL;
  END IF;
  checks:=CASE WHEN relations.encoded THEN format('public.morlet_check_chunk(c.encoded,c.sample_count,%s,%L)',
    CASE WHEN relations.summarized THEN 'c.summary' ELSE 'NULL::bytea' END,relations.summarized)
    ELSE 'NULL::text' END;
  FOR r IN EXECUTE format('SELECT r.recording_id,(r.checkpoint->>''end'')::bigint AS stored_end FROM %s r
      WHERE $1 IS NULL OR r.recording_id>$1 ORDER BY r.recording_id LIMIT $2',collection)
      USING after_recording,max_recordings LOOP
    recording_id:=r.recording_id; chunks:=0; samples:=0; problems:='{}'; expected:=0; found:=0;
    -- With episodic memory, chunks compacted to levels 2 and 3 are their kept summaries.
    src:=format('SELECT c.start_sample AS s,%s AS n,%s AS bad FROM %s c WHERE c.recording_id=$1',
      relations.count_expr,checks,relations.chunks);
    IF mem.kept IS NOT NULL THEN
      src:=src||format(' UNION ALL SELECT k.start_sample,k.sample_count,NULL::text FROM %s k WHERE k.recording_id=$1',mem.kept);
    END IF;
    FOR c IN EXECUTE src||' ORDER BY 1' USING r.recording_id LOOP
      chunks:=chunks+1; samples:=samples+c.n;
      gone:=false;
      IF c.s>expected AND mem.episodes IS NOT NULL THEN   -- removed at level 4, as the ledger records
        EXECUTE format('SELECT EXISTS (SELECT 1 FROM %s e WHERE e.recording_id=$1 AND e.level=4
          AND e.start_sample<=$2 AND e.end_sample>=$3)',mem.episodes) INTO gone USING r.recording_id,expected,c.s;
      END IF;
      IF c.s>expected AND NOT gone THEN
        found:=found+1;
        IF found<=100 THEN problems:=problems||format('gap: samples %s..%s have no chunk',expected,c.s); END IF;
      ELSIF c.s<expected THEN
        found:=found+1;
        IF found<=100 THEN problems:=problems||format('overlap: chunk at %s starts before %s',c.s,expected); END IF;
      END IF;
      IF c.bad IS NOT NULL THEN
        found:=found+1;
        IF found<=100 THEN problems:=problems||format('chunk at %s: %s',c.s,c.bad); END IF;
      END IF;
      expected:=greatest(expected,c.s+c.n);
    END LOOP;
    gone:=false;
    IF expected<r.stored_end AND mem.episodes IS NOT NULL THEN   -- the tail removed at level 4
      EXECUTE format('SELECT EXISTS (SELECT 1 FROM %s e WHERE e.recording_id=$1 AND e.level=4
        AND e.start_sample<=$2 AND e.end_sample>=$3)',mem.episodes) INTO gone USING r.recording_id,expected,r.stored_end;
    END IF;
    IF expected IS DISTINCT FROM r.stored_end AND NOT gone THEN
      found:=found+1;
      IF found<=100 THEN
        problems:=problems||format('chunks end at %s, the checkpoint at %s',expected,coalesce(r.stored_end::text,'NULL'));
      END IF;
    END IF;
    -- Synchronous groups (#292): the same end and chunk boundaries as the group's first member.
    IF sync IS NOT NULL THEN
      EXECUTE format('SELECT ch.acquisition_id,first.recording_id AS first_id FROM %1$s ch JOIN %2$s a
          ON a.acquisition_id=ch.acquisition_id AND a.sync_roles IS NOT NULL
        JOIN LATERAL (SELECT f.recording_id FROM %1$s f WHERE f.acquisition_id=ch.acquisition_id ORDER BY f.role LIMIT 1) first ON true
        WHERE ch.recording_id=$1',sync.channels,sync.acq) INTO grp USING r.recording_id;
      IF grp.acquisition_id IS NOT NULL AND grp.first_id<>r.recording_id THEN
        EXECUTE format('SELECT (SELECT (checkpoint->>''end'')::bigint FROM %1$s WHERE recording_id=$1)
            IS DISTINCT FROM (SELECT (checkpoint->>''end'')::bigint FROM %1$s WHERE recording_id=$2),
          (SELECT array_agg(start_sample||'':''||sample_count ORDER BY start_sample) FROM %2$s WHERE recording_id=$1)
            IS DISTINCT FROM (SELECT array_agg(start_sample||'':''||sample_count ORDER BY start_sample) FROM %2$s WHERE recording_id=$2)',
          collection,relations.chunks) INTO grp_end,grp_bounds USING r.recording_id,grp.first_id;
        IF grp_end THEN
          found:=found+1;
          problems:=problems||format('synchronous acquisition %s: ends where %s does not',grp.acquisition_id,grp.first_id);
        END IF;
        IF grp_bounds THEN
          found:=found+1;
          problems:=problems||format('synchronous acquisition %s: chunk boundaries differ from %s',grp.acquisition_id,grp.first_id);
        END IF;
      END IF;
    END IF;
    IF found>100 THEN problems:=problems||format('%s more problems not listed',found-100); END IF;
    RETURN NEXT;
  END LOOP;
END $$;

-- ---- Episodic memory and graded compaction (SQL 0.3.5; docs/memory-design.md, #221) ----------------------
-- Episodes are sample intervals of recordings with context, importance and a level on the compaction ladder:
-- 0 full, 1 not searchable, 2 represented (cluster member), 3 summarized, 4 gone. morlet_set_level moves
-- episodes down and records every move in the ledger. Chunks, derived rows and kept summaries are removed only
-- when they lie entirely inside the episode and no overlapping episode at a lower level still needs them.

CREATE FUNCTION public.morlet_enable_memory(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE schema_name text; collection_name text; relations record;
BEGIN
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'episodic memory needs a collection with encoded chunks'; END IF;
  SELECT n.nspname,c.relname INTO schema_name,collection_name
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  IF to_regclass(format('%I.%I',schema_name,collection_name||'_episodes')) IS NOT NULL THEN RETURN; END IF;
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    episode_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL CHECK(start_sample>=0),
    end_sample bigint NOT NULL,
    level smallint NOT NULL DEFAULT 0 CHECK(level BETWEEN 0 AND 4),
    context jsonb NOT NULL DEFAULT ''{}'' CHECK(jsonb_typeof(context)=''object''),
    importance float8 NOT NULL DEFAULT 0 CHECK(importance BETWEEN 0 AND 1),
    exempt boolean NOT NULL DEFAULT false,
    cluster_id bigint, representative bigint, distance float8,
    created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK(end_sample>start_sample), CHECK(NOT exempt OR level<=1),
    CHECK((level=2)=(representative IS NOT NULL)))',schema_name,collection_name||'_episodes',collection_name);
  EXECUTE format('CREATE INDEX ON %I.%I(recording_id,start_sample)',schema_name,collection_name||'_episodes');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    run_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    policy text NOT NULL, policy_version text NOT NULL, params jsonb NOT NULL DEFAULT ''{}'',
    dry_run boolean NOT NULL, status text NOT NULL DEFAULT ''running'' CHECK(status IN (''running'',''finished'',''failed'')),
    summary jsonb, started_at timestamptz NOT NULL DEFAULT now(), finished_at timestamptz,
    started_by name NOT NULL DEFAULT current_user)',
    schema_name,collection_name||'_memory_runs');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    ledger_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    run_id bigint NOT NULL REFERENCES %1$I.%3$I(run_id),
    episode_id bigint NOT NULL, recording_id text NOT NULL, start_sample bigint NOT NULL, end_sample bigint NOT NULL,
    from_level smallint NOT NULL, to_level smallint NOT NULL, reason jsonb NOT NULL DEFAULT ''{}'',
    chunks_removed bigint NOT NULL, summaries_removed bigint NOT NULL, derived_removed bigint NOT NULL,
    bytes_freed bigint NOT NULL, removed_md5 text, cold_copy text, at timestamptz NOT NULL DEFAULT now())',
    schema_name,collection_name||'_ledger',collection_name||'_memory_runs');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    start_sample bigint NOT NULL, sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 32768),
    summary bytea COMPRESSION pglz NOT NULL CHECK(octet_length(summary)=66), ledger_id bigint NOT NULL,
    PRIMARY KEY(recording_id,start_sample))',schema_name,collection_name||'_kept_summaries',collection_name);
  -- Collections under morlet_enable_row_security: the new tables follow it at once (#438).
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
END $$;

-- The memory tables of a collection, or NULLs when episodic memory is not enabled.
CREATE FUNCTION public.morlet_memory_relations(collection regclass)
RETURNS TABLE(episodes regclass,ledger regclass,runs regclass,kept regclass)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
BEGIN
  RETURN QUERY SELECT to_regclass(format('%I.%I',n.nspname,c.relname||'_episodes')),
      to_regclass(format('%I.%I',n.nspname,c.relname||'_ledger')),
      to_regclass(format('%I.%I',n.nspname,c.relname||'_memory_runs')),
      to_regclass(format('%I.%I',n.nspname,c.relname||'_kept_summaries'))
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
END $$;

-- Registers episodes: a JSON array of {recording_id, start_sample, end_sample, context?, importance?, exempt?}.
-- Each interval must lie within its recording's stored samples. Returns the new episode ids in input order.
CREATE FUNCTION public.morlet_add_episodes(collection regclass,rows jsonb)
RETURNS SETOF bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record; r jsonb; rec_end bigint; id bigint;
BEGIN
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  IF mem.episodes IS NULL THEN RAISE EXCEPTION 'episodic memory is not enabled for this collection (morlet_enable_memory)'; END IF;
  IF jsonb_typeof(rows)<>'array' OR jsonb_array_length(rows) NOT BETWEEN 1 AND 100000 THEN
    RAISE EXCEPTION 'rows must be a JSON array of 1..100000 episodes';
  END IF;
  FOR r IN SELECT value FROM jsonb_array_elements(rows) LOOP
    EXECUTE format('SELECT (checkpoint->>''end'')::bigint FROM %s WHERE recording_id=$1',collection)
      INTO rec_end USING r->>'recording_id';
    IF rec_end IS NULL THEN RAISE EXCEPTION 'recording % does not exist or is not visible',r->>'recording_id'; END IF;
    IF (r->>'start_sample')::bigint<0 OR (r->>'end_sample')::bigint<=(r->>'start_sample')::bigint
      OR (r->>'end_sample')::bigint>rec_end THEN
      RAISE EXCEPTION 'episode interval %..% is outside recording % (0..%)',r->>'start_sample',r->>'end_sample',
        r->>'recording_id',rec_end;
    END IF;
    EXECUTE format('INSERT INTO %s(recording_id,start_sample,end_sample,context,importance,exempt)
      VALUES ($1,$2,$3,coalesce($4,''{}''),coalesce($5,0),coalesce($6,false)) RETURNING episode_id',mem.episodes)
      INTO id USING r->>'recording_id',(r->>'start_sample')::bigint,(r->>'end_sample')::bigint,r->'context',
        (r->>'importance')::float8,(r->>'exempt')::boolean;
    RETURN NEXT id;
  END LOOP;
END $$;

CREATE FUNCTION public.morlet_start_memory_run(collection regclass,policy text,policy_version text,
  params jsonb DEFAULT '{}'::jsonb,dry_run boolean DEFAULT false)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record; id bigint;
BEGIN
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  IF mem.runs IS NULL THEN RAISE EXCEPTION 'episodic memory is not enabled for this collection (morlet_enable_memory)'; END IF;
  EXECUTE format('INSERT INTO %s(policy,policy_version,params,dry_run) VALUES ($1,$2,$3,$4) RETURNING run_id',mem.runs)
    INTO id USING policy,policy_version,params,dry_run;
  RETURN id;
END $$;

CREATE FUNCTION public.morlet_finish_memory_run(collection regclass,run_id bigint,status text,summary jsonb DEFAULT NULL)
RETURNS void LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record; n bigint;
BEGIN
  IF status NOT IN ('finished','failed') THEN RAISE EXCEPTION 'status must be finished or failed'; END IF;
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  EXECUTE format('UPDATE %s SET status=$2,summary=$3,finished_at=now() WHERE run_id=$1 AND status=''running''',mem.runs)
    USING run_id,status,summary;
  GET DIAGNOSTICS n = ROW_COUNT;
  IF n<>1 THEN RAISE EXCEPTION 'run % is not running',run_id; END IF;
END $$;

-- Moves episodes down the ladder in one transaction. moves: a JSON array of {episode_id, level, representative?,
-- distance?, reason?}. Levels only go down; exempt episodes stay at 0 or 1; a level-2 move names a representative
-- episode at level 0 or 1. Removed per move, restricted to rows entirely inside the episode that no overlapping
-- episode at a lower level still needs: from level 1 the envelopes (and their probe rows) and feature segments;
-- from level 2 the encoded chunks, whose summaries are kept; at level 4 the kept summaries too. Every move writes
-- a ledger row with what it removed and the md5 of the removed chunks. With dry_run nothing changes and the result
-- says what would be removed (ledger_id NULL). The run must be running and match dry_run.
CREATE FUNCTION public.morlet_set_level(collection regclass,run_id bigint,moves jsonb,dry_run boolean DEFAULT false)
RETURNS TABLE(episode_id bigint,from_level smallint,to_level smallint,chunks_removed bigint,summaries_removed bigint,
  derived_removed bigint,bytes_freed bigint,ledger_id bigint)
LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record; rel record; env regclass; m jsonb; ep record; run record; target smallint;
  rep_id bigint; rep_level smallint; rep_cluster bigint; part bigint;
  win integer; n_env bigint; n_seg bigint; n_chunks bigint; n_sum bigint; bytes bigint; md5sum text; lid bigint;
  chunk_filter text; sum_filter text; env_filter text; seg_filter text; summary_expr text; roll regclass; n_roll bigint;
  rep_cluster_text text;
BEGIN
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  roll:=public.morlet_rollup_relation(collection);
  IF mem.episodes IS NULL THEN RAISE EXCEPTION 'episodic memory is not enabled for this collection (morlet_enable_memory)'; END IF;
  SELECT * INTO rel FROM public.morlet_stream_relations(collection);
  env:=to_regclass(format('%s_envelopes',collection::text));
  EXECUTE format('SELECT dry_run,status FROM %s WHERE run_id=$1',mem.runs) INTO run USING run_id;
  IF run.status IS DISTINCT FROM 'running' THEN RAISE EXCEPTION 'run % is not running',run_id; END IF;
  IF run.dry_run<>morlet_set_level.dry_run THEN
    RAISE EXCEPTION 'run % was started with dry_run=%',run_id,run.dry_run;
  END IF;
  IF jsonb_typeof(moves)<>'array' OR jsonb_array_length(moves) NOT BETWEEN 1 AND 100000 THEN
    RAISE EXCEPTION 'moves must be a JSON array of 1..100000 moves';
  END IF;
  -- Synchronous groups (#292): a move that removes samples (level 2 to 4) of one member must move the same interval
  -- of every member to the same level in this call, so members never differ in what they keep.
  IF to_regclass(format('%s_acq',collection::text)) IS NOT NULL AND EXISTS(SELECT 1 FROM pg_attribute
      WHERE attrelid=to_regclass(format('%s_acq',collection::text)) AND attname='sync_roles' AND NOT attisdropped) THEN
    EXECUTE format('WITH mv AS (SELECT e.recording_id,e.start_sample,e.end_sample,(x->>''level'')::smallint AS lvl
          FROM jsonb_array_elements($1) x JOIN %1$s e ON e.episode_id=(x->>''episode_id'')::bigint
          WHERE (x->>''level'')::smallint>=2),
        grp AS (SELECT mv.*,ch.acquisition_id FROM mv JOIN %2$s_acq_channels ch ON ch.recording_id=mv.recording_id
          JOIN %2$s_acq a ON a.acquisition_id=ch.acquisition_id WHERE a.sync_roles IS NOT NULL)
      SELECT g.acquisition_id FROM grp g JOIN %2$s_acq a ON a.acquisition_id=g.acquisition_id
      WHERE (SELECT count(DISTINCT o.recording_id) FROM grp o WHERE o.acquisition_id=g.acquisition_id
          AND o.start_sample=g.start_sample AND o.end_sample=g.end_sample AND o.lvl=g.lvl)<cardinality(a.sync_roles)
      LIMIT 1',mem.episodes,collection::text) INTO rep_cluster_text USING moves;
    IF rep_cluster_text IS NOT NULL THEN
      RAISE EXCEPTION 'these moves would change only some members of synchronous acquisition %',rep_cluster_text
        USING HINT='Move the same interval of every member to the same level in one call.';
    END IF;
  END IF;
  summary_expr:=CASE WHEN rel.summarized THEN 'coalesce(c.summary,public.morlet_encoded_chunk_summary(c.encoded))'
    ELSE 'public.morlet_encoded_chunk_summary(c.encoded)' END;
  FOR m IN SELECT value FROM jsonb_array_elements(moves) LOOP
    EXECUTE format('SELECT * FROM %s WHERE episode_id=$1 FOR UPDATE',mem.episodes) INTO ep USING (m->>'episode_id')::bigint;
    IF ep.episode_id IS NULL THEN RAISE EXCEPTION 'episode % does not exist or is not visible',m->>'episode_id'; END IF;
    target:=(m->>'level')::smallint;
    IF target IS NULL OR target NOT BETWEEN 1 AND 4 THEN RAISE EXCEPTION 'target level must be 1..4'; END IF;
    IF target<=ep.level THEN
      RAISE EXCEPTION 'episode % is at level %; levels only move down',ep.episode_id,ep.level
        USING HINT='Moving up means restoring from a cold copy or rebuilding derived data.';
    END IF;
    IF ep.exempt AND target>1 THEN RAISE EXCEPTION 'episode % is exempt (event library) and stays at level 0 or 1',ep.episode_id; END IF;
    rep_id:=NULL; rep_level:=NULL; rep_cluster:=NULL;
    IF target=2 THEN
      -- FOR SHARE: a concurrent move of the representative waits for this transaction and then sees its dependent
      -- (the check after the loop), and this one waits for a concurrent move of it and then sees its level (#440).
      EXECUTE format('SELECT episode_id,level,cluster_id FROM %s WHERE episode_id=$1 FOR SHARE',mem.episodes)
        INTO rep_id,rep_level,rep_cluster USING (m->>'representative')::bigint;
      IF rep_id IS NULL OR rep_id=ep.episode_id OR rep_level>1 THEN
        RAISE EXCEPTION 'a level-2 move needs another episode at level 0 or 1 as representative';
      END IF;
    END IF;
    -- Rows entirely inside the episode, not needed by an overlapping episode at a lower level.
    chunk_filter:=format('c.recording_id=$1 AND c.start_sample>=$2 AND c.start_sample+c.sample_count<=$3
      AND NOT EXISTS (SELECT 1 FROM %s o WHERE o.recording_id=$1 AND o.episode_id<>$4 AND o.level<=%s
        AND o.start_sample<c.start_sample+c.sample_count AND o.end_sample>c.start_sample)',mem.episodes,'%s');
    n_env:=0; n_seg:=0; n_chunks:=0; n_sum:=0; bytes:=0; md5sum:=NULL;
    IF target>=1 AND ep.level<1 THEN
      IF env IS NOT NULL THEN
        -- A window leaves search when episodes out of search (this one included) cover it completely, possibly
        -- several adjacent ones, and no episode at level 0 overlaps it (the builder applies the same rule).
        env_filter:=format('e.recording_id=$1 AND e.start_sample<$3 AND e.start_sample+e.window_size>$2
          AND int8range(e.start_sample,e.start_sample+e.window_size) <@ (SELECT range_agg(int8range(o2.start_sample,o2.end_sample))
            FROM %1$s o2 WHERE o2.recording_id=$1 AND (o2.level>=1 OR o2.episode_id=$4)
              AND o2.start_sample<e.start_sample+e.window_size AND o2.end_sample>e.start_sample)
          AND NOT EXISTS (SELECT 1 FROM %1$s o WHERE o.recording_id=$1 AND o.episode_id<>$4 AND o.level=0
            AND o.start_sample<e.start_sample+e.window_size AND o.end_sample>e.start_sample)',mem.episodes);
        EXECUTE format('SELECT count(*),coalesce(sum(pg_column_size(e.*)),0) FROM %s e WHERE %s',env,env_filter)
          INTO n_env,part USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
        IF NOT dry_run THEN
          EXECUTE format('DELETE FROM %s e WHERE %s',env,env_filter)
            USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
        END IF;
        bytes:=bytes+part;
      END IF;
      EXECUTE format('SELECT (checkpoint->>''window'')::integer FROM %s WHERE recording_id=$1',collection)
        INTO win USING ep.recording_id;
      seg_filter:=format('s.recording_id=$1 AND s.start_sample<$3 AND s.start_sample+$5>$2
        AND int8range(s.start_sample,s.start_sample+$5) <@ (SELECT range_agg(int8range(o2.start_sample,o2.end_sample))
          FROM %1$s o2 WHERE o2.recording_id=$1 AND (o2.level>=1 OR o2.episode_id=$4)
            AND o2.start_sample<s.start_sample+$5 AND o2.end_sample>s.start_sample)
        AND NOT EXISTS (SELECT 1 FROM %1$s o WHERE o.recording_id=$1 AND o.episode_id<>$4 AND o.level=0
          AND o.start_sample<s.start_sample+$5 AND o.end_sample>s.start_sample)',mem.episodes);
      EXECUTE format('SELECT count(*) FROM %s s WHERE %s',rel.segments,seg_filter)
        INTO n_seg USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id,coalesce(win,512);
      IF NOT dry_run THEN
        EXECUTE format('DELETE FROM %s s WHERE %s',rel.segments,seg_filter)
          USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id,coalesce(win,512);
      END IF;
      n_env:=n_env+n_seg;
    END IF;
    IF target>=2 AND ep.level<2 THEN
      EXECUTE format('SELECT count(*),coalesce(sum(octet_length(c.encoded)),0),
          md5(string_agg(md5(c.encoded),'''' ORDER BY c.start_sample)) FROM %s c WHERE %s',
          rel.chunks,format(chunk_filter,1)) INTO n_chunks,part,md5sum
        USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
      bytes:=bytes+part;
    END IF;
    IF target=4 THEN
      EXECUTE format('SELECT count(*),coalesce(sum(octet_length(c.summary)),0) FROM %s c WHERE %s',
          mem.kept,format(chunk_filter,3)) INTO n_sum,part
        USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
      bytes:=bytes+part;
      -- Roll-ups that hold any chunk or kept summary removed here go with them (#219): they are derived rows.
      -- The builder's lock keeps it from writing a roll-up of these rows while they are removed.
      IF roll IS NOT NULL THEN
        PERFORM pg_advisory_xact_lock(hashtextextended('morlet-rollup/'||collection::oid||'/'||ep.recording_id,0));
        EXECUTE format('SELECT count(*),coalesce(sum(octet_length(r.summary)),0) FROM %s r WHERE r.recording_id=$1
            AND EXISTS (SELECT 1 FROM (SELECT c.start_sample,c.sample_count FROM %s c WHERE %s
              UNION ALL SELECT c.start_sample,c.sample_count FROM %s c WHERE %s) x
              WHERE x.start_sample<r.end_sample AND x.start_sample+x.sample_count>r.start_sample)',
            roll,rel.chunks,format(chunk_filter,1),mem.kept,format(chunk_filter,3)) INTO n_roll,part
          USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
        n_env:=n_env+n_roll; bytes:=bytes+part;
        IF NOT dry_run AND n_roll>0 THEN
          EXECUTE format('DELETE FROM %s r WHERE r.recording_id=$1
              AND EXISTS (SELECT 1 FROM (SELECT c.start_sample,c.sample_count FROM %s c WHERE %s
                UNION ALL SELECT c.start_sample,c.sample_count FROM %s c WHERE %s) x
                WHERE x.start_sample<r.end_sample AND x.start_sample+x.sample_count>r.start_sample)',
              roll,rel.chunks,format(chunk_filter,1),mem.kept,format(chunk_filter,3))
            USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
        END IF;
      END IF;
    END IF;
    IF NOT dry_run THEN
      EXECUTE format('INSERT INTO %s(run_id,episode_id,recording_id,start_sample,end_sample,from_level,to_level,reason,
          chunks_removed,summaries_removed,derived_removed,bytes_freed,removed_md5)
        VALUES ($1,$2,$3,$4,$5,$6,$7,coalesce($8,''{}''),$9,$10,$11,$12,$13) RETURNING ledger_id',mem.ledger)
        INTO lid USING run_id,ep.episode_id,ep.recording_id,ep.start_sample,ep.end_sample,ep.level,target,m->'reason',
          n_chunks,n_sum,n_env,bytes,md5sum;
      IF target>=2 AND ep.level<2 AND n_chunks>0 THEN
        IF target<4 THEN
          EXECUTE format('INSERT INTO %s(recording_id,start_sample,sample_count,summary,ledger_id)
            SELECT c.recording_id,c.start_sample,c.sample_count,%s,$5 FROM %s c WHERE %s',
            mem.kept,summary_expr,rel.chunks,format(chunk_filter,1))
            USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id,lid;
        END IF;
        EXECUTE format('DELETE FROM %s c WHERE %s',rel.chunks,format(chunk_filter,1))
          USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
      END IF;
      IF target=4 THEN
        EXECUTE format('DELETE FROM %s c WHERE %s',mem.kept,format(chunk_filter,3))
          USING ep.recording_id,ep.start_sample,ep.end_sample,ep.episode_id;
      END IF;
      EXECUTE format('UPDATE %s SET level=$2,updated_at=now(),
          representative=CASE WHEN $2=2 THEN $3 END,
          cluster_id=CASE WHEN $2=2 THEN coalesce($4,$3) ELSE cluster_id END,
          distance=CASE WHEN $2=2 THEN $5 ELSE distance END WHERE episode_id=$1',mem.episodes)
        USING ep.episode_id,target,rep_id,rep_cluster,(m->>'distance')::float8;
    END IF;
    episode_id:=ep.episode_id; from_level:=ep.level; to_level:=target; chunks_removed:=n_chunks;
    summaries_removed:=n_sum; derived_removed:=n_env; bytes_freed:=bytes; ledger_id:=lid;
    RETURN NEXT;
  END LOOP;
  -- A level-2 episode keeps a real example (#440): after all moves of this call (overlaid on the stored levels, so a
  -- dry run is checked the same way), no level-2 episode may name a representative above level 1. A failure rolls
  -- the whole call back.
  EXECUTE format('WITH mv AS (SELECT DISTINCT ON ((x->>''episode_id'')::bigint) (x->>''episode_id'')::bigint AS id,
        (x->>''level'')::smallint AS lvl,(x->>''representative'')::bigint AS rep FROM jsonb_array_elements($1) x
        ORDER BY (x->>''episode_id'')::bigint,(x->>''level'')::smallint DESC),
      fin AS (SELECT e.episode_id,coalesce(mv.lvl,e.level) AS lvl,
        CASE WHEN mv.id IS NULL THEN e.representative WHEN mv.lvl=2 THEN mv.rep END AS rep
        FROM %s e LEFT JOIN mv ON mv.id=e.episode_id)
    SELECT format(''episode %%s is represented by episode %%s, which would be at level %%s'',d.episode_id,d.rep,r.lvl)
    FROM fin d JOIN fin r ON r.episode_id=d.rep WHERE d.lvl=2 AND r.lvl>1 ORDER BY d.episode_id LIMIT 1',mem.episodes)
    INTO rep_cluster_text USING moves;
  IF rep_cluster_text IS NOT NULL THEN
    RAISE EXCEPTION 'a level-2 episode would lose its representative: %',rep_cluster_text
      USING HINT='Move the episodes it represents to level 3 or 4 in the same call, or keep the representative at level 0 or 1.';
  END IF;
END $$;

-- Per level: episodes and the samples they span.
CREATE FUNCTION public.morlet_memory_status(collection regclass)
RETURNS TABLE(level smallint,episodes bigint,samples numeric)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record;
BEGIN
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  IF mem.episodes IS NULL THEN RAISE EXCEPTION 'episodic memory is not enabled for this collection (morlet_enable_memory)'; END IF;
  RETURN QUERY EXECUTE format('SELECT e.level,count(*),sum(e.end_sample-e.start_sample)::numeric FROM %s e
    GROUP BY e.level ORDER BY e.level',mem.episodes);
END $$;

-- What a search can find (SQL 0.3.6, #215). Splits each recording's samples 0..end into ranges, each in one state:
--   searchable      inside a stored envelope window (of window_size; of any size when it is NULL)
--   not_indexed     stored and at level 0, but no window covers it: the builder has not run there yet, or a tail
--                   shorter than a window
--   not_searchable  stored, but out of search at memory level 1 or above (episodes cover it, none at level 0)
--   represented     level 2: samples removed, the episode searchable only through its representative
--   summarized      level 3: chunk summaries only
--   gone            level 4: nothing kept in the database (the ledger names any cold copy)
--   missing         never stored (a gap between chunks)
-- Search returns only windows in "searchable" ranges, so a search without a match says nothing about the other
-- states: "not found" differs from "not searched". windows counts the stored windows inside a searchable range.
-- recording_ids NULL means every recording; recordings without samples have no rows. Row security and privileges
-- apply as for every reader.
CREATE FUNCTION public.morlet_coverage(collection regclass,recording_ids text[] DEFAULT NULL,
  window_size integer DEFAULT NULL)
RETURNS TABLE(recording_id text,start_sample bigint,end_sample bigint,state text,windows bigint)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; mem record; env regclass; w_sql text; e_sql text; n_sql text;
BEGIN
  IF collection IS NULL THEN RAISE EXCEPTION 'collection must not be NULL'; END IF;
  IF window_size IS NOT NULL AND window_size<=0 THEN RAISE EXCEPTION 'window_size must be positive'; END IF;
  SELECT * INTO rel FROM public.morlet_stream_relations(collection);
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  env:=to_regclass(format('%s_envelopes',collection::text));
  IF env IS NULL THEN
    w_sql:='SELECT NULL::text AS recording_id,NULL::int8multirange AS m WHERE false';
    n_sql:='0::bigint';
  ELSE
    w_sql:=format('SELECT v.recording_id,range_agg(int8range(v.start_sample,v.start_sample+v.window_size)) AS m
      FROM %s v WHERE v.recording_id IN (SELECT r.recording_id FROM r) AND ($2::integer IS NULL OR v.window_size=$2)
      GROUP BY 1',env);
    n_sql:=format('(SELECT count(*) FROM %s v WHERE v.recording_id=s.recording_id AND ($2::integer IS NULL OR v.window_size=$2)
      AND v.start_sample>=lower(x) AND v.start_sample+v.window_size<=upper(x))',env);
  END IF;
  IF mem.episodes IS NULL THEN
    e_sql:='SELECT NULL::text AS recording_id,NULL::int8multirange AS u0,NULL::int8multirange AS u1,
      NULL::int8multirange AS u2,NULL::int8multirange AS u3,NULL::int8multirange AS u4 WHERE false';
  ELSE
    e_sql:=format('SELECT o.recording_id,
        range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=0) AS u0,
        range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=1) AS u1,
        range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=2) AS u2,
        range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=3) AS u3,
        range_agg(int8range(o.start_sample,o.end_sample)) FILTER (WHERE o.level=4) AS u4
      FROM %s o WHERE o.recording_id IN (SELECT r.recording_id FROM r) GROUP BY 1',mem.episodes);
  END IF;
  -- A sample's level is the lowest level of the episodes that contain it (0 without an episode): rows are removed
  -- only where no overlapping episode at a lower level still needs them.
  RETURN QUERY EXECUTE format('WITH r AS (SELECT t.recording_id,int8multirange(int8range(0,%7$s)) AS f
      FROM %1$s t WHERE ($1::text[] IS NULL OR t.recording_id=ANY($1)) AND coalesce(%7$s,0)>0),
    st AS (SELECT c.recording_id,range_agg(int8range(c.start_sample,c.start_sample+%3$s)) AS m FROM %2$s c
      WHERE c.recording_id IN (SELECT r.recording_id FROM r) GROUP BY 1),
    w AS (%4$s), e AS (%5$s),
    q AS (SELECT r.recording_id,r.f,coalesce(st.m,''{}'')*r.f AS stored,coalesce(w.m,''{}'')*r.f AS win,
        coalesce(e.u0,''{}'') AS u0,coalesce(e.u1,''{}'') AS u1,coalesce(e.u2,''{}'') AS u2,
        coalesce(e.u3,''{}'') AS u3,coalesce(e.u4,''{}'') AS u4
      FROM r LEFT JOIN st ON st.recording_id=r.recording_id LEFT JOIN w ON w.recording_id=r.recording_id
        LEFT JOIN e ON e.recording_id=r.recording_id),
    p AS (SELECT q.recording_id,q.win,q.f-q.win AS rest,q.stored,
        q.f-((q.u1+q.u2+q.u3+q.u4)-q.u0) AS l0,q.u1-q.u0 AS l1,q.u2-(q.u0+q.u1) AS l2,
        q.u3-(q.u0+q.u1+q.u2) AS l3,q.u4-(q.u0+q.u1+q.u2+q.u3) AS l4 FROM q),
    s AS (SELECT p.recording_id,''searchable''::text AS state,p.win AS m FROM p
      UNION ALL SELECT p.recording_id,''not_indexed'',p.rest*p.stored*p.l0 FROM p
      UNION ALL SELECT p.recording_id,''not_searchable'',p.rest*p.stored*(p.l1+p.l2+p.l3+p.l4) FROM p
      UNION ALL SELECT p.recording_id,''represented'',p.rest*p.l2-p.stored FROM p
      UNION ALL SELECT p.recording_id,''summarized'',p.rest*p.l3-p.stored FROM p
      UNION ALL SELECT p.recording_id,''gone'',p.rest*p.l4-p.stored FROM p
      UNION ALL SELECT p.recording_id,''missing'',p.rest*(p.l0+p.l1)-p.stored FROM p)
    SELECT s.recording_id,lower(x),upper(x),s.state,CASE WHEN s.state=''searchable'' THEN %6$s END
    FROM s CROSS JOIN LATERAL unnest(s.m) x ORDER BY 1,2',collection,rel.chunks,rel.count_expr,w_sql,e_sql,n_sql,
    public.morlet_recording_end_sql(collection,'t.'))
    USING recording_ids,window_size;
END $$;

-- Raises the error for an interval whose samples are not all stored: names the level and ledger entry when the
-- missing samples were compacted, otherwise the general message.
CREATE FUNCTION public.morlet_raise_incomplete(collection regclass,recording_id text,interval_start bigint,interval_end bigint)
RETURNS void LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE mem record; e record;
BEGIN
  SELECT * INTO mem FROM public.morlet_memory_relations(collection);
  IF mem.ledger IS NOT NULL AND has_table_privilege(mem.ledger,'SELECT') THEN
    EXECUTE format('SELECT l.episode_id,l.to_level,l.ledger_id,l.start_sample,l.end_sample FROM %s l
      WHERE l.recording_id=$1 AND l.to_level>=2 AND l.chunks_removed+l.summaries_removed>0
        AND l.start_sample<$3 AND l.end_sample>$2 ORDER BY l.ledger_id DESC LIMIT 1',mem.ledger)
      INTO e USING recording_id,interval_start,interval_end;
    IF e.episode_id IS NOT NULL THEN
      RAISE EXCEPTION 'samples of recording % in %..% were compacted to level % (episode %, ledger %)',
        recording_id,e.start_sample,e.end_sample,e.to_level,e.episode_id,e.ledger_id
        USING HINT='Level 2 and 3 keep exact statistics on chunk boundaries; the ledger records what was removed.';
    END IF;
  END IF;
  RAISE EXCEPTION 'source interval is incomplete or not fully visible';
END $$;

-- Commit notifications (#205): subscribers LISTEN instead of polling. With notifications enabled, every committed
-- transaction that stored new chunks in the collection sends exactly one pg_notify on the collection's channel,
-- after the data is visible; rolled-back transactions and savepoints send nothing, and identical replays (no new
-- chunk) send nothing. Payload, version 1 (JSON, under PostgreSQL's 8000-byte limit):
--   {"v":1,"collection":"public.line","recordings":[{"recording_id":"p1","first_sample":0,"end_sample":32768,
--     "sample_rate_hz":1000,"start_s":0,"end_s":32.768}, ...]}
-- first_sample..end_sample is the half-open range of samples the transaction stored in that recording; times are
-- seconds from the recording's first sample. When the list would not fit, "recordings" is replaced by
-- "recording_count" and "truncated": true. With detail => false, and whenever row security is enabled on the
-- collection, the payload carries only {"v":1,"collection":...,"recording_count":n}: any role that can connect can
-- LISTEN on any channel, so recording ids must not travel in payloads that bypass row security.
CREATE FUNCTION public.morlet_notify_collect() RETURNS trigger
LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE pending jsonb; key text:=TG_RELID::text; mine jsonb; r record;
BEGIN
  pending:=coalesce(nullif(current_setting('morlet.notify_pending',true),'')::jsonb,'{}'::jsonb);
  mine:=coalesce(pending->key,'{}'::jsonb);
  FOR r IN SELECT n.recording_id,min(n.start_sample) AS a,max(n.start_sample+n.sample_count) AS b
    FROM morlet_new_chunks n GROUP BY n.recording_id
  LOOP
    mine:=jsonb_set(mine,ARRAY[r.recording_id],jsonb_build_array(
      least(r.a,coalesce((mine->r.recording_id->>0)::bigint,r.a)),
      greatest(r.b,coalesce((mine->r.recording_id->>1)::bigint,r.b))));
  END LOOP;
  PERFORM set_config('morlet.notify_pending',jsonb_set(pending,ARRAY[key],mine)::text,true);
  RETURN NULL;
END $$;

-- Deferred to commit; the first row event of the transaction sends the collection's notification and clears it.
CREATE FUNCTION public.morlet_notify_commit() RETURNS trigger
LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE pending jsonb; key text:=TG_RELID::text; mine jsonb; collection regclass; detail boolean; payload text;
  recs jsonb; n integer;
BEGIN
  pending:=nullif(current_setting('morlet.notify_pending',true),'')::jsonb;
  mine:=pending->key;
  IF mine IS NULL THEN RETURN NULL; END IF;
  PERFORM set_config('morlet.notify_pending',(pending-key)::text,true);
  collection:=format('%I.%I',TG_TABLE_SCHEMA,left(TG_TABLE_NAME,length(TG_TABLE_NAME)-7))::regclass;
  detail:=TG_ARGV[1]::boolean AND NOT public.morlet_row_security_enabled(collection);
  n:=(SELECT count(*) FROM jsonb_object_keys(mine));
  IF detail THEN
    EXECUTE format('SELECT jsonb_agg(jsonb_build_object(''recording_id'',k.key,''first_sample'',(k.value->>0)::bigint,
        ''end_sample'',(k.value->>1)::bigint,''sample_rate_hz'',c.sample_rate_hz,
        ''start_s'',(k.value->>0)::bigint/c.sample_rate_hz,''end_s'',(k.value->>1)::bigint/c.sample_rate_hz)
        ORDER BY k.key)
      FROM jsonb_each($1) k JOIN %s c ON c.recording_id=k.key',collection) INTO recs USING mine;
    payload:=jsonb_build_object('v',1,'collection',collection::text,'recordings',coalesce(recs,'[]'::jsonb))::text;
    IF octet_length(payload)>=8000 THEN
      payload:=jsonb_build_object('v',1,'collection',collection::text,'recording_count',n,'truncated',true)::text;
    END IF;
  ELSE
    payload:=jsonb_build_object('v',1,'collection',collection::text,'recording_count',n)::text;
  END IF;
  PERFORM pg_notify(TG_ARGV[0],payload);
  RETURN NULL;
END $$;

-- Turns commit notifications on (or changes their channel or detail). channel defaults to 'morlet_' || the
-- collection's table name. Returns the channel. Needs a collection with encoded chunks.
CREATE FUNCTION public.morlet_enable_notifications(collection regclass,channel text DEFAULT NULL,
  detail boolean DEFAULT true)
RETURNS text LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE relations record; ch text;
BEGIN
  IF collection IS NULL OR detail IS NULL THEN RAISE EXCEPTION 'collection and detail must not be null'; END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'notifications need a collection with encoded chunks'; END IF;
  ch:=coalesce(channel,'morlet_'||(SELECT relname FROM pg_class WHERE oid=collection));
  IF ch='' OR octet_length(ch)>63 THEN RAISE EXCEPTION 'channel must be 1..63 bytes'; END IF;
  IF detail AND public.morlet_row_security_enabled(collection) THEN
    RAISE EXCEPTION 'row security is enabled on this collection: use detail => false'
      USING HINT='Any role that can connect can LISTEN; detailed payloads would show recording ids it may not read.';
  END IF;
  PERFORM public.morlet_disable_notifications(collection);
  EXECUTE format('CREATE TRIGGER morlet_notify_collect AFTER INSERT ON %s REFERENCING NEW TABLE AS morlet_new_chunks
    FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_notify_collect()',relations.chunks);
  EXECUTE format('CREATE CONSTRAINT TRIGGER morlet_notify_commit AFTER INSERT ON %s DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION public.morlet_notify_commit(%L,%L)',relations.chunks,ch,detail::text);
  RETURN ch;
END $$;

-- Turns commit notifications off. Returns whether they were on.
CREATE FUNCTION public.morlet_disable_notifications(collection regclass)
RETURNS boolean LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE chunks regclass; was boolean;
BEGIN
  chunks:=(SELECT r.chunks FROM public.morlet_stream_relations(collection) r);
  was:=EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=chunks AND tgname='morlet_notify_commit');
  IF EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=chunks AND tgname='morlet_notify_collect') THEN
    EXECUTE format('DROP TRIGGER morlet_notify_collect ON %s',chunks);
  END IF;
  IF was THEN EXECUTE format('DROP TRIGGER morlet_notify_commit ON %s',chunks); END IF;
  RETURN was;
END $$;

-- The channel and detail setting of a collection's notifications; no row when they are off.
CREATE FUNCTION public.morlet_notification_channel(collection regclass)
RETURNS TABLE(channel text,detail boolean) LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT convert_from(substring(t.tgargs FROM 1 FOR p-1),current_setting('server_encoding')),
    convert_from(substring(t.tgargs FROM p+1 FOR octet_length(t.tgargs)-p-1),current_setting('server_encoding'))::boolean
  FROM public.morlet_stream_relations(collection) r
  JOIN pg_trigger t ON t.tgrelid=r.chunks AND t.tgname='morlet_notify_commit',
  LATERAL (SELECT position('\x00'::bytea IN t.tgargs) AS p) x
$$;

-- ---- Synchronous channel groups (#292) --------------------------------------------------------------------------
-- An acquisition whose channels were sampled at the same instants (one DAQ clock, one rate, offset 0) can be
-- declared synchronous. Each channel stays its own recording (storage, search, roll-ups and memory levels are
-- unchanged), but the group is appended in one transaction with identical chunk boundaries, read by sample index,
-- and summarised across channels exactly (morlet_acquisition_cross_stats: mean(a*b) is the real power of a voltage
-- and a current). Single-channel appends to a member are refused, as are memory moves of only some members.

CREATE AGGREGATE public.morlet_cross_agg(bytea,bytea,bigint,bigint,bigint) (
  SFUNC = public.morlet_cross_step, STYPE = bytea, COMBINEFUNC = public.morlet_cross_combine, PARALLEL = SAFE);

-- Statement trigger on <c>_chunks (created by morlet_enable_sync): new chunks of a synchronous member must come from
-- morlet_append_acquisition_raw for that acquisition. A guard against mistakes, not a security boundary.
CREATE FUNCTION public.morlet_sync_guard() RETURNS trigger
LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE bad record;
BEGIN
  EXECUTE format('SELECT n.recording_id,ch.acquisition_id FROM morlet_sync_new n
      JOIN %s ch ON ch.recording_id=n.recording_id JOIN %s a ON a.acquisition_id=ch.acquisition_id
    WHERE a.sync_roles IS NOT NULL
      AND a.acquisition_id IS DISTINCT FROM nullif(current_setting(''morlet.sync_append'',true),'''') LIMIT 1',
    TG_ARGV[1],TG_ARGV[0]) INTO bad;
  IF bad.recording_id IS NOT NULL THEN
    RAISE EXCEPTION 'recording % belongs to synchronous acquisition %',bad.recording_id,bad.acquisition_id
      USING HINT='Append every member together with morlet_append_acquisition_raw.';
  END IF;
  RETURN NULL;
END $$;

-- Allows synchronous groups in a collection with acquisitions: the opt-in columns sync_rate_hz and sync_roles on
-- <c>_acq and the append guard on <c>_chunks. Idempotent.
CREATE FUNCTION public.morlet_enable_sync(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; relations record;
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT relations.encoded THEN RAISE EXCEPTION 'synchronous groups need a collection with encoded chunks'; END IF;
  EXECUTE format('ALTER TABLE %s ADD COLUMN IF NOT EXISTS sync_rate_hz float8
      CHECK(sync_rate_hz>0 AND sync_rate_hz<''Infinity''),
    ADD COLUMN IF NOT EXISTS sync_roles text[] CHECK(cardinality(sync_roles)>=2)',rel.acq);
  IF NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=relations.chunks AND tgname='morlet_sync_guard') THEN
    EXECUTE format('CREATE TRIGGER morlet_sync_guard AFTER INSERT ON %s REFERENCING NEW TABLE AS morlet_sync_new
      FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_sync_guard(%L,%L)',relations.chunks,rel.acq::text,rel.channels::text);
  END IF;
END $$;

-- The synchronous group of an acquisition: rate, roles (sorted) and their recordings (in role order). Fails closed
-- when the acquisition is not synchronous or any member is not visible to the caller.
CREATE FUNCTION public.morlet_sync_group(collection regclass,acquisition_id text,
  OUT sample_rate_hz float8,OUT roles text[],OUT recording_ids text[])
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; declared text[];
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel.acq AND attname='sync_roles' AND NOT attisdropped) THEN
    RAISE EXCEPTION 'synchronous groups are not enabled for this collection (morlet_enable_sync)';
  END IF;
  EXECUTE format('SELECT a.sync_rate_hz,a.sync_roles FROM %s a WHERE a.acquisition_id=$1',rel.acq)
    INTO sample_rate_hz,declared USING acquisition_id;
  IF declared IS NULL THEN
    RAISE EXCEPTION 'acquisition % is not synchronous (morlet_declare_sync) or not visible',acquisition_id;
  END IF;
  EXECUTE format('SELECT array_agg(ch.role ORDER BY ch.role),array_agg(ch.recording_id ORDER BY ch.role)
    FROM %s ch JOIN %s r ON r.recording_id=ch.recording_id WHERE ch.acquisition_id=$1',rel.channels,collection)
    INTO roles,recording_ids USING acquisition_id;
  IF roles IS DISTINCT FROM declared THEN
    RAISE EXCEPTION 'not every member of synchronous acquisition % is visible to this role',acquisition_id
      USING HINT='Synchronous reads and appends fail closed rather than work on part of a group.';
  END IF;
END $$;

-- Declares an acquisition synchronous at sample_rate_hz. Every member must have that rate, offset 0, clock source
-- 'daq' with an exact offset, the same stored end and the same chunk boundaries; at least two members. Returns
-- true, or false when it is already synchronous at that rate. Run it as a role not subject to row security, so no
-- member is hidden. Afterwards members are appended only together and no channel can be added.
CREATE FUNCTION public.morlet_declare_sync(collection regclass,acquisition_id text,sample_rate_hz float8)
RETURNS boolean LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; relations record; cur record; m record; n integer; ends bigint; bounds bigint; roles text[];
BEGIN
  SELECT * INTO rel FROM public.morlet_acquisition_relations(collection);
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel.acq AND attname='sync_roles' AND NOT attisdropped) THEN
    RAISE EXCEPTION 'synchronous groups are not enabled for this collection (morlet_enable_sync)';
  END IF;
  IF NOT (sample_rate_hz>0 AND sample_rate_hz<'Infinity') THEN RAISE EXCEPTION 'sample rate must be positive'; END IF;
  IF row_security_active(rel.channels) OR row_security_active(collection) THEN
    RAISE EXCEPTION 'declare synchronous groups as a role not subject to row security'
      USING HINT='Under row security a hidden member would be left out of the group.';
  END IF;
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-acq/'||collection::oid||'/'||acquisition_id,0));
  EXECUTE format('SELECT acquisition_id,sync_rate_hz FROM %s WHERE acquisition_id=$1 FOR UPDATE',rel.acq) INTO cur USING acquisition_id;
  IF cur.acquisition_id IS NULL THEN RAISE EXCEPTION 'acquisition % does not exist',acquisition_id; END IF;
  IF cur.sync_rate_hz IS NOT NULL THEN
    IF cur.sync_rate_hz=sample_rate_hz THEN RETURN false; END IF;
    RAISE EXCEPTION 'acquisition % is already synchronous at % Hz',acquisition_id,cur.sync_rate_hz;
  END IF;
  -- Members locked in role order, as the group append locks them.
  n:=0;
  FOR m IN EXECUTE format('SELECT ch.role,ch.recording_id,ch.offset_ns,ch.clock_source,ch.offset_uncertainty_ns,
      r.sample_rate_hz FROM %s ch JOIN %s r ON r.recording_id=ch.recording_id WHERE ch.acquisition_id=$1
      ORDER BY ch.role FOR UPDATE OF r',rel.channels,collection) USING acquisition_id LOOP
    n:=n+1;
    IF m.sample_rate_hz<>sample_rate_hz THEN
      RAISE EXCEPTION 'member % (%) is sampled at % Hz, not % Hz',m.role,m.recording_id,m.sample_rate_hz,sample_rate_hz;
    END IF;
    IF m.offset_ns<>0 OR m.clock_source<>'daq' OR coalesce(m.offset_uncertainty_ns,0)<>0 THEN
      RAISE EXCEPTION 'member % (%) needs offset 0, clock source daq and an exact offset',m.role,m.recording_id;
    END IF;
  END LOOP;
  IF n<2 THEN RAISE EXCEPTION 'a synchronous group needs at least two members'; END IF;
  EXECUTE format('SELECT count(DISTINCT (r.checkpoint->>''end'')::bigint) FROM %s ch JOIN %s r ON r.recording_id=ch.recording_id
    WHERE ch.acquisition_id=$1',rel.channels,collection) INTO ends USING acquisition_id;
  IF ends<>1 THEN RAISE EXCEPTION 'members of acquisition % end at different samples',acquisition_id; END IF;
  EXECUTE format('SELECT count(DISTINCT b) FROM (SELECT ch.recording_id,coalesce(
      array_agg(c.start_sample||'':''||c.sample_count ORDER BY c.start_sample) FILTER (WHERE c.start_sample IS NOT NULL),''{}'') b
      FROM %s ch LEFT JOIN %s c ON c.recording_id=ch.recording_id WHERE ch.acquisition_id=$1 GROUP BY ch.recording_id) x',
    rel.channels,relations.chunks) INTO bounds USING acquisition_id;
  IF bounds>1 THEN RAISE EXCEPTION 'members of acquisition % have different chunk boundaries',acquisition_id; END IF;
  EXECUTE format('SELECT array_agg(role ORDER BY role) FROM %s WHERE acquisition_id=$1',rel.channels) INTO roles USING acquisition_id;
  EXECUTE format('UPDATE %s SET sync_rate_hz=$2,sync_roles=$3 WHERE acquisition_id=$1',rel.acq)
    USING acquisition_id,sample_rate_hz,roles;
  RETURN true;
END $$;

-- Appends the same samples interval to every member of a synchronous acquisition in one transaction: samples[k]
-- (raw little-endian float64) for roles[k], every role exactly once, all of the same length, cut into chunks of
-- chunk_size like morlet_append_chunks_raw. Members are locked in role order. An identical retry is a no-op; any
-- error (a conflict on one member, a missing role) aborts the whole append, so all members stay equal. Returns the
-- group's stored end.
CREATE FUNCTION public.morlet_append_acquisition_raw(collection regclass,acquisition_id text,start_sample bigint,
  roles text[],samples bytea[],chunk_size integer DEFAULT 32768)
RETURNS bigint LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE g record; k integer; i integer; len integer; e bigint; ends bigint; prior text;
BEGIN
  SELECT * INTO g FROM public.morlet_sync_group(collection,acquisition_id);
  -- roles[k] pairs with samples[k] by subscript, so both must start at 1 (#682): with other lower bounds the
  -- lookups below returned NULL and the STRICT member append silently did nothing.
  IF array_ndims(roles) IS DISTINCT FROM 1 OR array_ndims(samples) IS DISTINCT FROM 1
    OR array_lower(roles,1) IS DISTINCT FROM 1 OR array_lower(samples,1) IS DISTINCT FROM 1
    OR cardinality(roles)<>cardinality(samples) THEN
    RAISE EXCEPTION 'roles and samples must be one-dimensional arrays of the same length, with subscripts from 1';
  END IF;
  IF (SELECT array_agg(r ORDER BY r) FROM unnest(roles) r) IS DISTINCT FROM g.roles THEN
    RAISE EXCEPTION 'a synchronous append needs every role of acquisition % exactly once: %',acquisition_id,g.roles;
  END IF;
  len:=octet_length(samples[array_lower(samples,1)]);
  IF EXISTS(SELECT 1 FROM unnest(samples) s WHERE s IS NULL OR octet_length(s)<>len) THEN
    RAISE EXCEPTION 'every role needs the same number of samples';
  END IF;
  prior:=current_setting('morlet.sync_append',true);
  PERFORM set_config('morlet.sync_append',acquisition_id,true);
  FOR k IN 1..cardinality(g.roles) LOOP
    i:=array_position(roles,g.roles[k]);
    e:=public.morlet_append_chunks_raw(collection,g.recording_ids[k],start_sample,samples[i],chunk_size);
    IF e IS NULL THEN
      RAISE EXCEPTION 'the append of role % of acquisition % returned no end',g.roles[k],acquisition_id;
    END IF;
  END LOOP;
  PERFORM set_config('morlet.sync_append',coalesce(prior,''),true);
  EXECUTE format('SELECT count(DISTINCT (checkpoint->>''end'')::bigint) FROM %s WHERE recording_id=ANY($1)',collection)
    INTO ends USING g.recording_ids;
  IF ends<>1 THEN RAISE EXCEPTION 'members of acquisition % would end at different samples',acquisition_id; END IF;
  RETURN e;
END $$;

-- The samples of [interval_start, interval_end) of every member of a synchronous acquisition, by sample index, one
-- row per role in role order, as raw little-endian float64 (morlet_read_interval_raw). Fails closed: any member
-- that is not visible, not stored there (memory levels, gaps) or shorter makes the whole read fail.
CREATE FUNCTION public.morlet_read_sync_raw(collection regclass,acquisition_id text,interval_start bigint,
  interval_end bigint)
RETURNS TABLE(role text,recording_id text,samples bytea)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE g record; k integer; out_roles text[]:='{}'; out_ids text[]:='{}'; out_samples bytea[]:='{}';
BEGIN
  SELECT * INTO g FROM public.morlet_sync_group(collection,acquisition_id);
  FOR k IN 1..cardinality(g.roles) LOOP
    out_roles:=out_roles||g.roles[k]; out_ids:=out_ids||g.recording_ids[k];
    out_samples:=out_samples||public.morlet_read_interval_raw(collection,g.recording_ids[k],interval_start,interval_end);
  END LOOP;
  RETURN QUERY SELECT u.r,u.i,u.s FROM unnest(out_roles,out_ids,out_samples) u(r,i,s);
END $$;

-- Exact statistics across two members of a synchronous acquisition over [interval_start, interval_end): the number
-- of sample pairs, mean(a*b) (with a voltage and a current: the real power), and each member's mean and RMS.
-- Bitwise the same however the interval is split (morlet_core::exactstats::CrossStats). Fails closed like
-- morlet_read_sync_raw. No length limit: chunks are aggregated one pair at a time.
CREATE FUNCTION public.morlet_acquisition_cross_stats(collection regclass,acquisition_id text,role_a text,
  role_b text,interval_start bigint,interval_end bigint)
RETURNS TABLE(sample_count bigint,mean_ab float8,mean_a float8,mean_b float8,rms_a float8,rms_b float8)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE g record; relations record; a text; b text; stored bigint; st bytea; covered bigint; x float8[];
BEGIN
  SELECT * INTO g FROM public.morlet_sync_group(collection,acquisition_id);
  a:=g.recording_ids[array_position(g.roles,role_a)]; b:=g.recording_ids[array_position(g.roles,role_b)];
  IF a IS NULL OR b IS NULL THEN RAISE EXCEPTION 'roles % and % must be members of acquisition %',role_a,role_b,acquisition_id; END IF;
  IF interval_start<0 OR interval_end<=interval_start THEN
    RAISE EXCEPTION 'interval must contain at least one sample at nonnegative coordinates';
  END IF;
  EXECUTE format('SELECT min((checkpoint->>''end'')::bigint) FROM %s WHERE recording_id IN ($1,$2)',collection)
    INTO stored USING a,b;
  IF interval_end>stored THEN RAISE EXCEPTION 'source interval exceeds recording length'; END IF;
  SELECT * INTO relations FROM public.morlet_stream_relations(collection);
  EXECUTE format('SELECT public.morlet_cross_agg(ca.encoded,cb.encoded,ca.start_sample,$3,$4),
      coalesce(sum(least(ca.start_sample+ca.sample_count,$4)-greatest(ca.start_sample,$3)),0)
    FROM %1$s ca JOIN %1$s cb ON cb.recording_id=$2 AND cb.start_sample=ca.start_sample
    WHERE ca.recording_id=$1 AND ca.start_sample<$4 AND ca.start_sample>$3-32768 AND ca.start_sample+ca.sample_count>$3',
    relations.chunks) INTO st,covered USING a,b,interval_start,interval_end;
  IF covered<>interval_end-interval_start THEN
    RAISE EXCEPTION 'samples %..% are not stored in both % and %',interval_start,interval_end,role_a,role_b
      USING HINT='Compacted (memory levels 2 to 4) or missing chunks; synchronous statistics fail closed.';
  END IF;
  x:=public.morlet_cross_values(st);
  sample_count:=x[1]::bigint; mean_ab:=x[2]; mean_a:=x[3]; mean_b:=x[4]; rms_a:=x[5]; rms_b:=x[6];
  RETURN NEXT;
END $$;

-- Interpretation revisions (#600). A correction can change what stored samples mean without changing one sample: the
-- unit, or the object under metadata->'calibration'. Samples, envelopes and values are never rewritten. Revision 0 is
-- the state as ingested; each correction appends one row with the previous and new values. Opt-in per collection.
CREATE FUNCTION public.morlet_interpretation_relation(collection regclass)
RETURNS regclass LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_interpretation'))
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection
$$;

-- The collection a companion table (interpretation history, labels, time anchors) belongs to, from its foreign key on recording_id: it
-- survives dump and restore, where OIDs change, and renames.
CREATE FUNCTION public.morlet_companion_parent(companion regclass)
RETURNS regclass LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT k.confrelid::regclass FROM pg_constraint k JOIN pg_attribute a ON a.attrelid=k.conrelid AND a.attnum=k.conkey[1]
    WHERE k.conrelid=companion AND k.contype='f' AND cardinality(k.conkey)=1 AND a.attname='recording_id'
$$;

CREATE FUNCTION public.morlet_enable_interpretation(collection regclass)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; rel regclass;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  rel:=public.morlet_interpretation_relation(collection);
  IF rel IS NULL THEN
    EXECUTE format('CREATE TABLE %1$I.%2$I (
      revision_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
      recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
      revision integer NOT NULL CHECK(revision>=1),
      previous_unit text NOT NULL, previous_calibration jsonb,
      unit text NOT NULL, calibration jsonb NOT NULL CHECK(jsonb_typeof(calibration)=''object''),
      reason text NOT NULL CHECK(btrim(reason)<>''''),
      recorded_at timestamptz NOT NULL DEFAULT now(),
      recorded_by text NOT NULL DEFAULT current_user,
      UNIQUE(recording_id,revision))',s,c||'_interpretation',c);
    rel:=format('%I.%I',s,c||'_interpretation')::regclass;
    -- Trigger functions find related tables from the catalog, never from an OID argument: pg_dump keeps trigger
    -- arguments verbatim, and OIDs differ after a restore.
    -- The rules hold for direct SQL too: history is append-only, and the recording's unit or calibration can only
    -- change together with a revision that records it.
    EXECUTE format('CREATE TRIGGER morlet_interpretation_insert BEFORE INSERT ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_interpretation_insert()',rel);
    EXECUTE format('CREATE CONSTRAINT TRIGGER morlet_interpretation_applied AFTER INSERT ON %s
      DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.morlet_interpretation_applied()',rel);
    EXECUTE format('CREATE TRIGGER morlet_interpretation_append_only BEFORE UPDATE OR DELETE ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_interpretation_append_only()',rel);
    EXECUTE format('CREATE TRIGGER morlet_interpretation_no_truncate BEFORE TRUNCATE ON %s
      FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_interpretation_append_only()',rel);
    EXECUTE format('CREATE TRIGGER morlet_interpretation_guard BEFORE UPDATE OF unit,metadata ON %s FOR EACH ROW
      WHEN (OLD.unit IS DISTINCT FROM NEW.unit OR OLD.metadata->''calibration'' IS DISTINCT FROM NEW.metadata->''calibration'')
      EXECUTE FUNCTION public.morlet_interpretation_guard()',collection);
  END IF;
  PERFORM public.morlet_bind_label_interpretation(collection);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
  RETURN rel;
END $$;

-- Labels record the revision they were written under, whichever of context and interpretation was enabled first.
-- Labels older than that keep NULL: which interpretation they relied on is unknown.
CREATE FUNCTION public.morlet_bind_label_interpretation(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; labels regclass;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  labels:=to_regclass(format('%I.%I',s,c||'_labels'));
  IF labels IS NULL OR public.morlet_interpretation_relation(collection) IS NULL
    OR EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=labels AND tgname='morlet_label_interpretation') THEN RETURN; END IF;
  EXECUTE format('ALTER TABLE %s ADD COLUMN interpretation_revision integer CHECK(interpretation_revision>=0)',labels);
  EXECUTE format('CREATE TRIGGER morlet_label_interpretation BEFORE INSERT OR UPDATE OF interpretation_revision ON %s
    FOR EACH ROW EXECUTE FUNCTION public.morlet_label_interpretation()',labels);
END $$;

-- Whether this role sees every history row of each recording it can see (#608), so that a revision read from the
-- history is not undercounted: it may read the table, and row security either does not apply to it or applies only
-- MorletDB's own policy (permissive, for every role and command). A policy of another name, a restrictive one, or row
-- security without MorletDB's policy could hide revisions of a visible recording.
CREATE FUNCTION public.morlet_interpretation_history_complete(history regclass)
RETURNS boolean LANGUAGE sql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
  SELECT has_table_privilege(history,'SELECT') AND (NOT row_security_active(history) OR (
    EXISTS(SELECT 1 FROM pg_policy p WHERE p.polrelid=history AND p.polname='morlet_follows_recording'
      AND p.polpermissive AND p.polcmd='*' AND p.polroles='{0}'::oid[])
    AND NOT EXISTS(SELECT 1 FROM pg_policy p WHERE p.polrelid=history AND (p.polname<>'morlet_follows_recording'
      OR NOT p.polpermissive OR p.polcmd<>'*' OR p.polroles<>'{0}'::oid[]))))
$$;

-- A role that may label but not read the history completely leaves NULL, which review reports as unversioned:
-- labelling keeps working and no revision is claimed. The stored revision cannot be set or rewritten by the caller.
CREATE FUNCTION public.morlet_label_interpretation()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; current_revision integer;
BEGIN
  IF TG_OP='UPDATE' THEN NEW.interpretation_revision:=OLD.interpretation_revision; RETURN NEW; END IF;
  rel:=public.morlet_interpretation_relation(public.morlet_companion_parent(TG_RELID));
  IF rel IS NOT NULL AND public.morlet_interpretation_history_complete(rel) THEN
    EXECUTE format('SELECT coalesce(max(revision),0) FROM %s WHERE recording_id=$1',rel)
      INTO current_revision USING NEW.recording_id;
  END IF;
  NEW.interpretation_revision:=current_revision;
  RETURN NEW;
END $$;

CREATE FUNCTION public.morlet_interpretation_append_only()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE parent boolean;
BEGIN
  IF TG_OP='DELETE' AND pg_trigger_depth()>1 THEN
    EXECUTE format('SELECT EXISTS(SELECT 1 FROM %s WHERE recording_id=$1)',public.morlet_companion_parent(TG_RELID))
      INTO parent USING OLD.recording_id;
    IF NOT parent THEN RETURN OLD; END IF;
  END IF;
  RAISE EXCEPTION 'interpretation history is append-only: correct it with morlet_correct_interpretation';
END $$;

-- Locks the recording, so concurrent corrections take consecutive revisions, and records what was actually replaced.
CREATE FUNCTION public.morlet_interpretation_insert()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE cur_unit text; cur_cal jsonb; cur integer; last_unit text; last_cal jsonb;
BEGIN
  EXECUTE format('SELECT unit,metadata->''calibration'' FROM %s WHERE recording_id=$1 FOR UPDATE',public.morlet_companion_parent(TG_RELID))
    INTO cur_unit,cur_cal USING NEW.recording_id;
  IF cur_unit IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  EXECUTE format('SELECT coalesce(max(revision),0) FROM %s WHERE recording_id=$1',TG_RELID::regclass) INTO cur USING NEW.recording_id;
  IF cur>0 THEN     -- the history stays one chain: each revision replaces what the previous one applied
    EXECUTE format('SELECT unit,calibration FROM %s WHERE recording_id=$1 AND revision=$2',TG_RELID::regclass)
      INTO last_unit,last_cal USING NEW.recording_id,cur;
    IF last_unit IS DISTINCT FROM cur_unit OR last_cal IS DISTINCT FROM cur_cal THEN
      RAISE EXCEPTION 'interpretation revision % is not applied to recording %',cur,NEW.recording_id;
    END IF;
  END IF;
  IF NEW.revision<>cur+1 THEN RAISE EXCEPTION 'interpretation revision must be %',cur+1; END IF;
  IF NEW.unit=cur_unit AND NEW.calibration IS NOT DISTINCT FROM cur_cal THEN
    RAISE EXCEPTION 'an interpretation revision must change the unit or the calibration';
  END IF;
  NEW.previous_unit:=cur_unit; NEW.previous_calibration:=cur_cal;
  NEW.recorded_at:=now(); NEW.recorded_by:=current_user;
  RETURN NEW;
END $$;

-- At commit, the recording must carry what its latest revision says: no history without the change.
CREATE FUNCTION public.morlet_interpretation_applied()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE cur_unit text; cur_cal jsonb; latest integer;
BEGIN
  EXECUTE format('SELECT unit,metadata->''calibration'' FROM %s WHERE recording_id=$1',public.morlet_companion_parent(TG_RELID))
    INTO cur_unit,cur_cal USING NEW.recording_id;
  IF cur_unit IS NULL THEN RETURN NULL; END IF;     -- the recording was deleted, and its history with it
  EXECUTE format('SELECT max(revision) FROM %s WHERE recording_id=$1',TG_RELID::regclass) INTO latest USING NEW.recording_id;
  IF NEW.revision=latest AND (cur_unit IS DISTINCT FROM NEW.unit OR cur_cal IS DISTINCT FROM NEW.calibration) THEN
    RAISE EXCEPTION 'interpretation revision % does not match recording %',NEW.revision,NEW.recording_id;
  END IF;
  RETURN NULL;
END $$;

CREATE FUNCTION public.morlet_interpretation_guard()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; rev_unit text; rev_cal jsonb;
BEGIN
  rel:=public.morlet_interpretation_relation(TG_RELID);
  IF rel IS NULL THEN RAISE EXCEPTION 'unit and calibration change only through morlet_correct_interpretation'; END IF;
  EXECUTE format('SELECT unit,calibration FROM %s WHERE recording_id=$1 ORDER BY revision DESC LIMIT 1',rel)
    INTO rev_unit,rev_cal USING NEW.recording_id;
  IF rev_unit IS NULL OR rev_unit IS DISTINCT FROM NEW.unit OR rev_cal IS DISTINCT FROM NEW.metadata->'calibration' THEN
    RAISE EXCEPTION 'unit and calibration change only through morlet_correct_interpretation';
  END IF;
  RETURN NEW;
END $$;

-- Applies a correction atomically and returns the current revision. An identical retry is a no-op.
CREATE FUNCTION public.morlet_correct_interpretation(collection regclass,recording_id text,unit text,calibration jsonb,reason text)
RETURNS integer LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; cur_unit text; cur_cal jsonb; cur integer;
BEGIN
  rel:=public.morlet_interpretation_relation(collection);
  IF rel IS NULL THEN RAISE EXCEPTION 'interpretation history is not enabled for this collection (morlet_enable_interpretation)'; END IF;
  IF jsonb_typeof(calibration)<>'object' THEN RAISE EXCEPTION 'calibration must be a JSON object'; END IF;
  IF btrim(reason)='' THEN RAISE EXCEPTION 'a correction needs a reason'; END IF;
  EXECUTE format('SELECT r.unit,r.metadata->''calibration'' FROM %s r WHERE r.recording_id=$1 FOR UPDATE',collection)
    INTO cur_unit,cur_cal USING recording_id;
  IF cur_unit IS NULL THEN RAISE EXCEPTION 'recording does not exist or is not visible'; END IF;
  EXECUTE format('SELECT coalesce(max(i.revision),0) FROM %s i WHERE i.recording_id=$1',rel) INTO cur USING recording_id;
  IF cur_unit=unit AND cur_cal IS NOT DISTINCT FROM calibration THEN RETURN cur; END IF;
  EXECUTE format('INSERT INTO %s(recording_id,revision,previous_unit,previous_calibration,unit,calibration,reason)
    VALUES ($1,$2,$3,$4,$5,$6,$7)',rel) USING recording_id,cur+1,cur_unit,cur_cal,unit,calibration,reason;
  EXECUTE format('UPDATE %s r SET unit=$2,metadata=jsonb_set(r.metadata,''{calibration}'',$3,true) WHERE r.recording_id=$1',collection)
    USING recording_id,unit,calibration;
  RETURN cur+1;
END $$;

-- The current revision of the visible listed recordings; no rows when the history is off or unreadable to this role.
-- Also no rows when row policies could hide revisions of a visible recording (#608,
-- morlet_interpretation_history_complete): an undercounted revision would be a guess.
CREATE FUNCTION public.morlet_interpretation_revisions(collection regclass,recording_ids text[])
RETURNS TABLE(recording_id text,revision integer)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  rel:=public.morlet_interpretation_relation(collection);
  IF rel IS NULL OR NOT public.morlet_interpretation_history_complete(rel) THEN RETURN; END IF;
  RETURN QUERY EXECUTE format('SELECT r.recording_id,coalesce((SELECT max(i.revision) FROM %s i
    WHERE i.recording_id=r.recording_id),0)::integer FROM %s r WHERE r.recording_id=ANY($1) ORDER BY 1',rel,collection)
    USING recording_ids;
END $$;

CREATE FUNCTION public.morlet_interpretation_history(collection regclass,recording_id text)
RETURNS TABLE(revision integer,previous_unit text,previous_calibration jsonb,unit text,calibration jsonb,reason text,
  recorded_at timestamptz,recorded_by text)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  rel:=public.morlet_interpretation_relation(collection);
  IF rel IS NULL THEN RAISE EXCEPTION 'interpretation history is not enabled for this collection (morlet_enable_interpretation)'; END IF;
  RETURN QUERY EXECUTE format('SELECT i.revision,i.previous_unit,i.previous_calibration,i.unit,i.calibration,i.reason,
    i.recorded_at,i.recorded_by FROM %s i WHERE i.recording_id=$1 ORDER BY i.revision',rel) USING recording_id;
END $$;

-- Active labels that need review after a correction: written under an older revision (`stale`) or before the history
-- could record one (`unversioned`). This lists them and changes nothing. truncated is true when more than max_rows exist.
CREATE FUNCTION public.morlet_interpretation_review(collection regclass,recording_id text DEFAULT NULL,max_rows integer DEFAULT 1000)
RETURNS TABLE(label_id bigint,label_recording_id text,start_sample bigint,end_sample bigint,label text,
  label_revision integer,current_revision integer,status text,truncated boolean)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; labels regclass;
BEGIN
  IF collection IS NULL OR max_rows IS NULL OR max_rows NOT BETWEEN 1 AND 100000 THEN
    RAISE EXCEPTION 'a collection and max_rows in 1..100000 are required';
  END IF;
  rel:=public.morlet_interpretation_relation(collection);
  IF rel IS NULL THEN RAISE EXCEPTION 'interpretation history is not enabled for this collection (morlet_enable_interpretation)'; END IF;
  SELECT to_regclass(format('%I.%I',n.nspname,cl.relname||'_labels')) INTO labels
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  IF labels IS NULL THEN RETURN; END IF;
  RETURN QUERY EXECUTE format('WITH cur AS (SELECT i.recording_id,max(i.revision) AS revision FROM %s i
      WHERE $1::text IS NULL OR i.recording_id=$1 GROUP BY i.recording_id),
    due AS (SELECT l.label_id,l.recording_id,l.start_sample,l.end_sample,l.label,l.interpretation_revision,c.revision
      FROM %s l JOIN cur c ON c.recording_id=l.recording_id
      WHERE NOT l.retracted AND (l.interpretation_revision IS NULL OR l.interpretation_revision<c.revision)
      ORDER BY l.recording_id,l.start_sample,l.label_id LIMIT $2+1)
    SELECT d.label_id,d.recording_id,d.start_sample,d.end_sample,d.label,d.interpretation_revision,d.revision,
      CASE WHEN d.interpretation_revision IS NULL THEN ''unversioned'' ELSE ''stale'' END,
      (SELECT count(*) FROM due)>$2
    FROM due d ORDER BY d.recording_id,d.start_sample,d.label_id LIMIT $2',rel,labels) USING recording_id,max_rows;
END $$;

-- Diagnostic support sets (#601). Raw-only v1; no implicit pin or causal-history claim.
CREATE FUNCTION public.morlet_calibration_relation(collection regclass)
RETURNS regclass LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass;
BEGIN
  SELECT to_regclass(format('%I.%I',n.nspname,c.relname||'_calibration_sets')) INTO rel
    FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=collection;
  IF rel IS NULL THEN RAISE EXCEPTION 'calibration sets are not enabled'; END IF;
  RETURN rel;
END $$;

CREATE FUNCTION public.morlet_calibration_capture(collection regclass,members jsonb)
RETURNS jsonb LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog
  SET timezone='UTC' SET extra_float_digits=3 AS $$
DECLARE rel record; m jsonb; rec jsonb; lab jsonb; contexts jsonb; acquisitions jsonb;
  result jsonb:='[]'; rid text; lo bigint; hi bigint; label_id bigint; total bigint:=0;
  s text; c text; channels regclass; raw bytea; history regclass; rec_revision jsonb; lab_revision jsonb;
BEGIN
  IF jsonb_typeof(members) IS DISTINCT FROM 'array' THEN RAISE EXCEPTION 'members must be an array'; END IF;
  IF jsonb_array_length(members) NOT BETWEEN 1 AND 100 THEN RAISE EXCEPTION 'expected 1..100 members'; END IF;
  IF (SELECT count(*) FROM jsonb_array_elements(members)) <>
     (SELECT count(DISTINCT (value->'recording_id',value->'start_sample',value->'end_sample')) FROM jsonb_array_elements(members)) THEN
    RAISE EXCEPTION 'duplicate calibration member';
  END IF;
  SELECT * INTO rel FROM public.morlet_context_relations(collection);
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  channels:=to_regclass(format('%I.%I',s,c||'_acq_channels'));
  history:=public.morlet_interpretation_relation(collection);
  FOR m IN SELECT value FROM jsonb_array_elements(members) ORDER BY value::text COLLATE "C" LOOP
    IF jsonb_typeof(m) IS DISTINCT FROM 'object' OR
       (SELECT array_agg(key ORDER BY key) FROM jsonb_object_keys(m) key) IS DISTINCT FROM
       ARRAY['end_sample','label_id','recording_id','start_sample']::text[] THEN
      RAISE EXCEPTION 'member requires exactly recording_id, start_sample, end_sample, label_id';
    END IF;
    IF jsonb_typeof(m->'recording_id') IS DISTINCT FROM 'string' OR
       jsonb_typeof(m->'start_sample') IS DISTINCT FROM 'number' OR
       jsonb_typeof(m->'end_sample') IS DISTINCT FROM 'number' OR
       jsonb_typeof(m->'label_id') IS DISTINCT FROM 'number' OR (m->>'start_sample') !~ '^[0-9]+$' OR (m->>'end_sample') !~ '^[0-9]+$' OR
       (m->>'label_id') !~ '^[0-9]+$' OR m->>'start_sample' IS NULL OR
       m->>'end_sample' IS NULL OR m->>'label_id' IS NULL THEN RAISE EXCEPTION 'invalid member fields'; END IF;
    rid:=m->>'recording_id'; lo:=(m->>'start_sample')::bigint; hi:=(m->>'end_sample')::bigint;
    label_id:=(m->>'label_id')::bigint;
    IF hi<=lo OR hi-lo>1000000 THEN RAISE EXCEPTION 'each member requires 1..1000000 samples'; END IF;
    total:=total+hi-lo;
    IF total>4000000 THEN RAISE EXCEPTION 'calibration set exceeds 4000000 samples'; END IF;
    EXECUTE format('SELECT jsonb_build_object(''sample_rate_hz'',sample_rate_hz,''channel'',channel,''unit'',unit,
      ''metadata'',metadata) FROM %s WHERE recording_id=$1',collection) INTO rec USING rid;
    IF rec IS NULL THEN RAISE EXCEPTION 'member recording unavailable'; END IF;
    -- The label's own columns, named: a column another feature adds later (interpretation_revision, #600) must not
    -- make an approved, unchanged member look changed.
    EXECUTE format('SELECT jsonb_build_object(''label_id'',l.label_id,''recording_id'',l.recording_id,
      ''start_sample'',l.start_sample,''end_sample'',l.end_sample,''label'',l.label,''note'',l.note,
      ''author'',l.author,''created_at'',l.created_at,''retracted'',l.retracted),to_jsonb(l)->''interpretation_revision''
      FROM %s l WHERE label_id=$1 AND recording_id=$2
      AND start_sample<=$3 AND end_sample>=$4 AND NOT retracted',rel.labels)
      INTO lab,lab_revision USING label_id,rid,lo,hi;
    IF lab IS NULL THEN RAISE EXCEPTION 'member requires a visible active label covering its interval'; END IF;
    -- The interpretation the member was captured under (#620): the recording's current revision and the one its label
    -- was written under. 'unversioned' without a history, or for a label older than it; 'unknown' when the history
    -- exists but this role cannot read it, so unreadable history is never reported as unchanged.
    IF history IS NULL THEN rec_revision:='"unversioned"';
    ELSIF NOT public.morlet_interpretation_history_complete(history) THEN
      -- unreadable, or row policies could hide revisions of a visible recording
      rec_revision:='"unknown"';
    ELSE
      EXECUTE format('SELECT to_jsonb(coalesce(max(revision),0)) FROM %s WHERE recording_id=$1',history)
        INTO rec_revision USING rid;
    END IF;
    lab_revision:=CASE WHEN history IS NULL OR lab_revision IS NULL OR lab_revision='null' THEN '"unversioned"'
      ELSE lab_revision END;
    EXECUTE format('SELECT coalesce(jsonb_agg(to_jsonb(x) ORDER BY x.ctx_id),''[]''::jsonb) FROM %1$s x
      WHERE recording_id=$1 AND start_sample<$3 AND coalesce(end_sample,start_sample+1)>$2
      AND NOT retracted AND NOT EXISTS(SELECT 1 FROM %1$s y WHERE y.supersedes=x.ctx_id)',rel.ctx)
      INTO contexts USING rid,lo,hi;
    acquisitions:='[]';
    IF channels IS NOT NULL THEN
      EXECUTE format('SELECT coalesce(jsonb_agg(to_jsonb(x) ORDER BY x.acquisition_id),''[]''::jsonb)
        FROM %s x WHERE recording_id=$1',channels) INTO acquisitions USING rid;
    END IF;
    raw:=public.morlet_read_interval_raw(collection,rid,lo,hi);
    result:=result||jsonb_build_array(m||jsonb_build_object('recording',rec,'label',lab,'context',contexts,
      'acquisitions',acquisitions,'acquisition_identity',CASE WHEN acquisitions='[]'::jsonb THEN 'unknown' ELSE 'recorded' END,
      'sample_sha256',encode(sha256(raw),'hex'),'sample_encoding','ieee754-f64-le',
      'time_axis_version',public.morlet_time_axis_version(collection,rid),
      'interpretation_revision',rec_revision,'label_revision',lab_revision,
      'availability','unknown'));
  END LOOP;
  RETURN jsonb_build_object('format','morlet-calibration-v1','collection',collection::text,
    'representation',jsonb_build_object('kind','raw','version',1),'members',result,
    'causal_replay',false,'retention','reference-only');
END $$;

CREATE FUNCTION public.morlet_calibration_guard()
RETURNS trigger LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE coll regclass:=TG_ARGV[0]::regclass; captured jsonb;
BEGIN
  IF TG_OP='TRUNCATE' OR TG_OP='DELETE' THEN RAISE EXCEPTION 'calibration revisions cannot be removed'; END IF;
  IF current_setting('transaction_isolation') NOT IN ('repeatable read','serializable') THEN
    RAISE EXCEPTION 'calibration writes require REPEATABLE READ or SERIALIZABLE';
  END IF;
  IF TG_OP='INSERT' THEN
    IF NEW.approved THEN RAISE EXCEPTION 'create a draft before approval'; END IF;
    NEW.created_by:=current_user; NEW.created_at:=transaction_timestamp(); NEW.ref_key:=gen_random_uuid();
  ELSE
    IF OLD.approved THEN RAISE EXCEPTION 'approved calibration revision is immutable; create another revision'; END IF;
    IF (NEW.set_id,NEW.revision) IS DISTINCT FROM (OLD.set_id,OLD.revision) THEN
      RAISE EXCEPTION 'calibration revision identity is immutable';
    END IF;
    NEW.created_by:=OLD.created_by; NEW.created_at:=OLD.created_at; NEW.ref_key:=OLD.ref_key;
  END IF;
  IF NEW.approved THEN
    IF NOT pg_has_role(current_user,TG_ARGV[1],'MEMBER') THEN
      RAISE EXCEPTION 'calibration approval requires membership of role %',TG_ARGV[1] USING ERRCODE='42501';
    END IF;
    IF NEW.members IS DISTINCT FROM OLD.members THEN RAISE EXCEPTION 'approval cannot edit membership'; END IF;
    IF NEW.approval_reason IS NULL OR btrim(NEW.approval_reason)='' THEN RAISE EXCEPTION 'approval reason required'; END IF;
    captured:=public.morlet_calibration_capture(coll,NEW.members);
    IF captured IS DISTINCT FROM OLD.manifest THEN RAISE EXCEPTION 'draft evidence changed; explicitly refresh the draft before approval'; END IF;
    NEW.approved_by:=current_user; NEW.approved_at:=transaction_timestamp();
  ELSE
    NEW.approved_by:=NULL; NEW.approved_at:=NULL; NEW.approval_reason:=NULL;
    captured:=public.morlet_calibration_capture(coll,NEW.members);
  END IF;
  -- All derived/audit columns are database generated, including on direct SQL writes.
  SELECT jsonb_agg(value ORDER BY value::text COLLATE "C") INTO NEW.members FROM jsonb_array_elements(NEW.members);
  NEW.manifest:=captured;
  NEW.manifest_text:=captured::text;
  NEW.manifest_sha256:=encode(sha256(convert_to(NEW.manifest_text,'UTF8')),'hex');
  SELECT array_agg(DISTINCT value->>'recording_id' ORDER BY value->>'recording_id') INTO NEW.recording_ids
    FROM jsonb_array_elements(NEW.members);
  RETURN NEW;
END $$;

CREATE FUNCTION public.morlet_enable_calibration_sets(collection regclass,approver_role regrole)
RETURNS regclass LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; rel regclass; owner oid; approver_name text;
BEGIN
  SELECT rolname INTO STRICT approver_name FROM pg_roles WHERE oid=approver_role;
  SELECT n.nspname,cl.relname,cl.relowner INTO s,c,owner FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace
    WHERE cl.oid=collection;
  IF NOT pg_has_role(current_user,owner,'USAGE') THEN RAISE EXCEPTION 'collection owner required' USING ERRCODE='42501'; END IF;
  IF octet_length(c)>45 THEN RAISE EXCEPTION 'collection name too long for calibration companion table'; END IF;
  PERFORM public.morlet_context_relations(collection);
  rel:=to_regclass(format('%I.%I',s,c||'_calibration_sets'));
  IF rel IS NOT NULL THEN
    -- Do not silently change the approval authority on an idempotent enable call.
    IF NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=rel AND tgname='morlet_calibration_guard'
      AND tgargs=convert_to(collection::text,'UTF8')||decode('00','hex')||
        convert_to(approver_name,'UTF8')||decode('00','hex')) THEN
      RAISE EXCEPTION 'calibration sets already enabled with another authority or collection identity';
    END IF;
    PERFORM public.morlet_calibration_bind_refs(collection);
    RETURN rel;
  END IF;
  EXECUTE format('CREATE TABLE %I.%I (
    set_id text NOT NULL CHECK(length(set_id) BETWEEN 1 AND 200), revision integer NOT NULL CHECK(revision>0),
    members jsonb NOT NULL, recording_ids text[] NOT NULL, manifest jsonb NOT NULL,
    manifest_text text NOT NULL, manifest_sha256 text NOT NULL,
    created_by name NOT NULL, created_at timestamptz NOT NULL,
    approved boolean NOT NULL DEFAULT false, approved_by name, approved_at timestamptz, approval_reason text,
    PRIMARY KEY(set_id,revision))',s,c||'_calibration_sets');
  rel:=to_regclass(format('%I.%I',s,c||'_calibration_sets'));
  EXECUTE format('CREATE TRIGGER morlet_calibration_guard BEFORE INSERT OR UPDATE OR DELETE ON %s
    FOR EACH ROW EXECUTE FUNCTION public.morlet_calibration_guard(%L,%L)',rel,collection::text,approver_name);
  EXECUTE format('CREATE TRIGGER morlet_calibration_truncate BEFORE TRUNCATE ON %s
    FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_calibration_guard(%L,%L)',rel,collection::text,approver_name);
  PERFORM public.morlet_calibration_bind_refs(collection);
  RETURN rel;
END $$;

-- Each revision records which recordings it was captured from, as references that a deletion cuts (ON DELETE SET
-- NULL). A later recording under a reused ID is a different recording: its reference stays cut, so row security never
-- shows the earlier evidence to whoever can see the new recording. Idempotent; it also brings tables enabled under
-- SQL 0.3.17 up to date (members whose recording no longer exists start cut).
CREATE FUNCTION public.morlet_calibration_bind_refs(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; rel regclass; refs regclass; ctx record;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  rel:=public.morlet_calibration_relation(collection);
  SELECT * INTO ctx FROM public.morlet_context_relations(collection);
  IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel AND attname='ref_key' AND NOT attisdropped) THEN
    EXECUTE format('ALTER TABLE %s ADD COLUMN ref_key uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE',rel);
    EXECUTE format('ALTER TABLE %s ALTER COLUMN ref_key DROP DEFAULT',rel);
  END IF;
  refs:=to_regclass(format('%I.%I',s,c||'_calibration_refs'));
  IF refs IS NULL THEN
    EXECUTE format('CREATE TABLE %1$I.%2$I (ref_key uuid NOT NULL, recording_id text NOT NULL,
      live text REFERENCES %1$I.%3$I(recording_id) ON DELETE SET NULL, PRIMARY KEY(ref_key,recording_id))',
      s,c||'_calibration_refs',c);
    refs:=format('%I.%I',s,c||'_calibration_refs')::regclass;
    -- Before the guard exists: a member whose recording is gone starts cut, never absent. So does one whose label
    -- is gone: labels are deleted with their recording and label IDs are never reused, so a recording recreated
    -- under the same ID before this table existed is recognised too.
    EXECUTE format('INSERT INTO %s(ref_key,recording_id,live) SELECT x.ref_key,r,
      CASE WHEN EXISTS(SELECT 1 FROM %s y WHERE y.recording_id=r) AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(x.members) m
        WHERE m->>''recording_id''=r AND NOT EXISTS(SELECT 1 FROM %s l WHERE l.label_id=(m->>''label_id'')::bigint
          AND l.recording_id=r)) THEN r END
      FROM %s x,unnest(x.recording_ids) r',refs,collection,ctx.labels,rel);
    EXECUTE format('CREATE TRIGGER morlet_calibration_refs_guard BEFORE INSERT OR UPDATE OR DELETE ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_calibration_refs_guard()',refs);
    EXECUTE format('CREATE TRIGGER morlet_calibration_refs_truncate BEFORE TRUNCATE ON %s
      FOR EACH STATEMENT EXECUTE FUNCTION public.morlet_calibration_refs_guard()',refs);
  END IF;
  IF NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=rel AND tgname='morlet_calibration_refs') THEN
    EXECUTE format('CREATE TRIGGER morlet_calibration_refs AFTER INSERT OR UPDATE OF members ON %s
      FOR EACH ROW EXECUTE FUNCTION public.morlet_calibration_track_refs()',rel);
  END IF;
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
END $$;

-- References are written only by MorletDB, and only a deletion changes one: it cuts it, and nothing restores it.
-- A new reference must name a member of an existing revision; a cut needs its recording to be gone.
CREATE FUNCTION public.morlet_calibration_refs_guard()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text; ok boolean;
BEGIN
  SELECT n.nspname,left(cl.relname,-length('_calibration_refs')) INTO s,c
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=TG_RELID;
  IF TG_OP='INSERT' AND NEW.live IS NOT DISTINCT FROM NEW.recording_id THEN
    EXECUTE format('SELECT EXISTS(SELECT 1 FROM %I.%I x WHERE x.ref_key=$1 AND $2=ANY(x.recording_ids))',s,c||'_calibration_sets')
      INTO ok USING NEW.ref_key,NEW.recording_id;
    IF ok THEN RETURN NEW; END IF;
  ELSIF TG_OP='UPDATE' AND NEW.live IS NULL AND OLD.live IS NOT NULL AND NEW.ref_key=OLD.ref_key
      AND NEW.recording_id=OLD.recording_id THEN
    EXECUTE format('SELECT NOT EXISTS(SELECT 1 FROM %I.%I y WHERE y.recording_id=$1)',s,c) INTO ok USING OLD.live;
    IF ok THEN RETURN NEW; END IF;
  END IF;
  RAISE EXCEPTION 'calibration references are maintained by MorletDB; a deleted member recording stays deleted';
END $$;

-- Records the members of a new or edited draft. A member whose earlier reference was cut stays cut: a revision that
-- once referred to a deleted recording never becomes visible through a new recording of the same ID; create another.
CREATE FUNCTION public.morlet_calibration_track_refs()
RETURNS trigger LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE refs regclass;
BEGIN
  IF TG_OP='UPDATE' AND NEW.recording_ids IS NOT DISTINCT FROM OLD.recording_ids THEN RETURN NULL; END IF;
  SELECT to_regclass(format('%I.%I',n.nspname,left(cl.relname,-length('_calibration_sets'))||'_calibration_refs')) INTO refs
    FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=TG_RELID;
  EXECUTE format('INSERT INTO %s(ref_key,recording_id,live) SELECT $1,r,r FROM unnest($2) r ON CONFLICT DO NOTHING',refs)
    USING NEW.ref_key,NEW.recording_ids;
  RETURN NULL;
END $$;

CREATE FUNCTION public.morlet_put_calibration_set(collection regclass,set_id text,revision integer,members jsonb,
  replace_draft boolean DEFAULT false,decision_at timestamptz DEFAULT NULL)
RETURNS jsonb LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass; existing record; canonical jsonb; result jsonb;
BEGIN
  IF collection IS NULL OR set_id IS NULL OR revision IS NULL OR members IS NULL OR replace_draft IS NULL THEN
    RAISE EXCEPTION 'calibration arguments cannot be NULL'; END IF;
  IF decision_at IS NOT NULL THEN RAISE EXCEPTION 'historical availability is not tracked; as-of calibration is unsupported'; END IF;
  rel:=public.morlet_calibration_relation(collection);
  SELECT jsonb_agg(value ORDER BY value::text COLLATE "C") INTO canonical FROM jsonb_array_elements(members);
  EXECUTE format('SELECT * FROM %s WHERE set_id=$1 AND revision=$2 FOR UPDATE',rel) INTO existing USING set_id,revision;
  IF existing.set_id IS NOT NULL THEN
    IF existing.members=canonical AND NOT replace_draft THEN RETURN to_jsonb(existing); END IF;
    IF NOT replace_draft THEN RAISE EXCEPTION 'conflicting calibration retry'; END IF;
    EXECUTE format('UPDATE %s AS x SET members=$3 WHERE set_id=$1 AND revision=$2 RETURNING to_jsonb(x)',rel)
      INTO result USING set_id,revision,members;
  ELSE
    EXECUTE format('INSERT INTO %s AS x(set_id,revision,members) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING RETURNING to_jsonb(x)',rel)
      INTO result USING set_id,revision,members;
  END IF;
  IF result IS NULL THEN RAISE EXCEPTION 'calibration revision unavailable or conflicting'; END IF;
  RETURN result;
END $$;

CREATE FUNCTION public.morlet_approve_calibration_set(collection regclass,set_id text,revision integer,expected_digest text,reason text)
RETURNS jsonb LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel regclass:=public.morlet_calibration_relation(collection); existing record; result jsonb;
BEGIN
  EXECUTE format('SELECT * FROM %s WHERE set_id=$1 AND revision=$2 FOR UPDATE',rel) INTO existing USING set_id,revision;
  IF existing.set_id IS NULL THEN RAISE EXCEPTION 'calibration revision unavailable'; END IF;
  IF existing.manifest_sha256<>expected_digest THEN RAISE EXCEPTION 'draft digest changed; review again'; END IF;
  IF existing.approved THEN
    IF existing.approval_reason=reason AND existing.approved_by=current_user THEN RETURN to_jsonb(existing); END IF;
    RAISE EXCEPTION 'conflicting approval retry';
  END IF;
  EXECUTE format('UPDATE %s AS x SET approved=true,approval_reason=$3 WHERE set_id=$1 AND revision=$2 RETURNING to_jsonb(x)',rel)
    INTO result USING set_id,revision,reason;
  RETURN result;
END $$;

CREATE FUNCTION public.morlet_get_calibration_set(collection regclass,set_id text,revision integer)
RETURNS jsonb LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE result jsonb;
BEGIN
  EXECUTE format('SELECT to_jsonb(x) FROM %s x WHERE set_id=$1 AND revision=$2',public.morlet_calibration_relation(collection))
    INTO result USING set_id,revision;
  IF result IS NULL THEN RAISE EXCEPTION 'calibration revision unavailable'; END IF;
  RETURN result;
END $$;

CREATE FUNCTION public.morlet_resolve_calibration_set(collection regclass,set_id text,revision integer)
RETURNS jsonb LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE saved jsonb; current_manifest jsonb; statuses jsonb:='[]'; m jsonb; item jsonb; fresh jsonb; status text;
BEGIN
  saved:=public.morlet_get_calibration_set(collection,set_id,revision);
  FOR m IN SELECT value FROM jsonb_array_elements(saved->'manifest'->'members') LOOP
    item:=jsonb_build_object('recording_id',m->'recording_id','start_sample',m->'start_sample',
      'end_sample',m->'end_sample','label_id',m->'label_id');
    BEGIN
      current_manifest:=public.morlet_calibration_capture(collection,jsonb_build_array(item));
      fresh:=current_manifest->'members'->0;
      -- Captured before the history existed (or under SQL 0.3.17, which did not record revisions): revision 0 now
      -- means no correction since, so it matches. Any later correction is a change even if it was reverted (#620).
      IF m->>'interpretation_revision'='unversioned' AND fresh->'interpretation_revision'='0'::jsonb THEN
        fresh:=jsonb_set(fresh,'{interpretation_revision}','"unversioned"');
      END IF;
      IF m->>'label_revision'='unversioned' AND fresh->'label_revision'='0'::jsonb THEN
        fresh:=jsonb_set(fresh,'{label_revision}','"unversioned"');
      END IF;
      status:=CASE
        WHEN fresh-'interpretation_revision'-'label_revision' IS DISTINCT FROM m-'interpretation_revision'-'label_revision'
          THEN 'changed'
        WHEN 'unknown' IN (fresh->>'interpretation_revision',m->>'interpretation_revision') THEN 'unverified'
        WHEN fresh=m THEN 'unchanged' ELSE 'changed' END;
      statuses:=statuses||jsonb_build_array(item||jsonb_build_object('status',status));
    EXCEPTION WHEN OTHERS THEN
      -- Do not turn corruption, permissions, cancellation or operational failures into missing evidence.
      IF SQLSTATE='P0001' AND (SQLERRM='member recording unavailable' OR
          SQLERRM='member requires a visible active label covering its interval' OR
          SQLERRM='source interval is incomplete or not fully visible' OR
          SQLERRM LIKE 'samples of recording % were compacted to level %') THEN
        statuses:=statuses||jsonb_build_array(item||jsonb_build_object('status','unavailable'));
      ELSE RAISE; END IF;
    END;
  END LOOP;
  RETURN jsonb_build_object('set_id',set_id,'revision',revision,'approved',saved->'approved',
    'manifest_sha256',saved->'manifest_sha256','members',statuses,
    'needs_review',EXISTS(SELECT 1 FROM jsonb_array_elements(statuses) x WHERE x->>'status'<>'unchanged'));
END $$;

-- Triggered captures (SQL 0.3.21, experimental; #688, docs/triggered-captures.md). One trigger event is one
-- acquisition: one recording per role, each with its own rate and length, whose offset is minus its pre-trigger
-- duration, so the trigger is at acquisition time 0. Three companion tables add what the acquisition cannot carry:
-- the capture series (one device position over time), the setups by fingerprint, and one capture row per trigger
-- with its idempotency key (series_id, epoch, seq), exact trigger time and completeness.

-- The SHA-256 (lowercase hex) of the setup's RFC 8785 canonical JSON, after validating it.
CREATE FUNCTION public.morlet_capture_fingerprint(setup jsonb)
RETURNS text LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT encode(sha256(public.morlet_capture_setup_canonical(setup)),'hex')
$$;

-- An opaque identifier: the SHA-256 (hex) of the parts, each as its UTF-8 byte length (4 bytes, big-endian) followed
-- by its UTF-8 bytes, so no part's text can imitate a separator. Never parsed.
CREATE FUNCTION public.morlet_capture_digest(parts text[])
RETURNS text LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT encode(sha256(coalesce(string_agg(int4send(octet_length(convert_to(p,'UTF8')))||convert_to(p,'UTF8'),''::bytea
    ORDER BY o),''::bytea)),'hex')
  FROM unnest(parts) WITH ORDINALITY u(p,o)
$$;

-- Capture members are immutable once their capture row is published (#710). Identical retries insert no
-- chunks; creation inserts its chunks before the capture row. Like the synchronous guard, this uses invoker
-- privileges and does not grant access to companion tables.
CREATE FUNCTION public.morlet_capture_append_guard() RETURNS trigger
LANGUAGE plpgsql SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE bad text;
BEGIN
  EXECUTE format('SELECT n.recording_id FROM morlet_capture_new n JOIN %s m USING(recording_id)
    JOIN %s c USING(acquisition_id) LIMIT 1',TG_ARGV[0],TG_ARGV[1]) INTO bad;
  IF bad IS NOT NULL THEN
    RAISE EXCEPTION 'capture recording % cannot be extended',bad
      USING HINT='Append a new capture; completed and incomplete capture buffers are immutable.';
  END IF;
  RETURN NULL;
END $$;

CREATE FUNCTION public.morlet_guard_capture_appends(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; chunks regclass;
BEGIN
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  SELECT r.chunks INTO chunks FROM public.morlet_stream_relations(collection) r;
  IF NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgrelid=chunks AND tgname='morlet_capture_append_guard') THEN
    EXECUTE format('CREATE TRIGGER morlet_capture_append_guard AFTER INSERT ON %s
      REFERENCING NEW TABLE AS morlet_capture_new FOR EACH STATEMENT
      EXECUTE FUNCTION public.morlet_capture_append_guard(%L,%L)',chunks,rel.channels::text,rel.captures::text);
  END IF;
END $$;

CREATE FUNCTION public.morlet_enable_captures(collection regclass)
RETURNS void LANGUAGE plpgsql VOLATILE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  PERFORM public.morlet_acquisition_relations(collection);  -- captures are acquisitions
  IF NOT (SELECT r.encoded FROM public.morlet_stream_relations(collection) r) THEN
    RAISE EXCEPTION 'captures need a collection with encoded chunks';
  END IF;
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    series_id text PRIMARY KEY CHECK(series_id<>''''),
    machine text NOT NULL,
    kind text NOT NULL CHECK(kind IN (''triggered'',''trend'')),
    provenance jsonb NOT NULL DEFAULT ''{}'' CHECK(jsonb_typeof(provenance)=''object''),
    extractor text NOT NULL DEFAULT ''morlet-energy-v1'' CHECK(extractor IN (''morlet-energy-v1'',''none'')),
    created_by name NOT NULL DEFAULT current_user,
    created_at timestamptz NOT NULL DEFAULT now())',s,c||'_capture_series');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    fingerprint text PRIMARY KEY CHECK(fingerprint=public.morlet_capture_fingerprint(setup)),
    setup jsonb NOT NULL)',s,c||'_capture_setups');
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    acquisition_id text PRIMARY KEY REFERENCES %1$I.%5$I(acquisition_id) ON DELETE CASCADE,
    series_id text NOT NULL REFERENCES %1$I.%3$I(series_id),
    epoch text NOT NULL,
    seq bigint CHECK(seq>=0),
    fingerprint text NOT NULL REFERENCES %1$I.%4$I(fingerprint),
    trigger_utc_ns bigint NOT NULL,
    trigger_uncertainty_ns bigint CHECK(trigger_uncertainty_ns>=0),
    clock_source text NOT NULL CHECK(clock_source IN (''daq'',''wallclock'',''controller'')),
    trigger_sample bigint NOT NULL CHECK(trigger_sample>=0),
    reference_role text NOT NULL,
    complete boolean NOT NULL,
    received_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE(series_id,epoch,seq))',s,c||'_captures',c||'_capture_series',c||'_capture_setups',c||'_acq');
  -- Without a device counter the trigger time is the key.
  EXECUTE format('CREATE UNIQUE INDEX %I ON %I.%I(series_id,trigger_utc_ns) WHERE seq IS NULL',
    c||'_cap_unsequenced',s,c||'_captures');
  EXECUTE format('CREATE INDEX %I ON %I.%I(series_id,trigger_utc_ns)',c||'_cap_trigger',s,c||'_captures');
  EXECUTE format('CREATE INDEX %I ON %I.%I(series_id,fingerprint,trigger_utc_ns)',c||'_cap_setup',s,c||'_captures');
  -- Indicators of capture recordings, computed once per recording, band set and indicator version, valid for the
  -- recording's samples [0, end_sample) (#699). Derived data like envelopes: it follows its recording. The suffix
  -- keeps the name within 63 bytes for a 46-byte collection name.
  EXECUTE format('CREATE TABLE %1$I.%2$I (
    recording_id text NOT NULL REFERENCES %1$I.%3$I(recording_id) ON DELETE CASCADE,
    bands float8[] NOT NULL,
    version text NOT NULL,
    end_sample bigint NOT NULL CHECK(end_sample>0),
    indicators float8[] NOT NULL,
    PRIMARY KEY(recording_id,bands,version,end_sample))',s,c||'_cap_indicators',c);
  PERFORM public.morlet_guard_capture_appends(collection);
  IF public.morlet_row_security_enabled(collection) THEN PERFORM public.morlet_enable_row_security(collection); END IF;
END $$;

CREATE FUNCTION public.morlet_capture_relations(collection regclass)
RETURNS TABLE(series regclass,setups regclass,captures regclass,acq regclass,channels regclass)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE s text; c text;
BEGIN
  SELECT n.nspname,cl.relname INTO s,c FROM pg_class cl JOIN pg_namespace n ON n.oid=cl.relnamespace WHERE cl.oid=collection;
  series:=to_regclass(format('%I.%I',s,c||'_capture_series'));
  setups:=to_regclass(format('%I.%I',s,c||'_capture_setups'));
  captures:=to_regclass(format('%I.%I',s,c||'_captures'));
  IF series IS NULL OR setups IS NULL OR captures IS NULL THEN
    RAISE EXCEPTION 'captures are not enabled for this collection (morlet_enable_captures)';
  END IF;
  SELECT a.acq,a.channels INTO acq,channels FROM public.morlet_acquisition_relations(collection) a;
  RETURN NEXT;
END $$;

-- Creates a capture series, or verifies an identical one (false). kind is 'triggered' or 'trend'; provenance is
-- device provenance (vendor, model, serial, firmware), which is not part of the setup. extractor is the feature
-- extractor of the series' recordings (#697): 'morlet-energy-v1' (segments for feature search) or 'none' (raw
-- samples only: faster appends and less storage; envelopes can still be built). It is fixed for the series.
CREATE FUNCTION public.morlet_create_capture_series(collection regclass,series_id text,machine text,kind text,
  provenance jsonb DEFAULT '{}'::jsonb,extractor text DEFAULT 'morlet-energy-v1')
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; existing record;
BEGIN
  IF collection IS NULL OR series_id IS NULL OR machine IS NULL OR kind IS NULL OR provenance IS NULL
    OR extractor IS NULL THEN
    RAISE EXCEPTION 'no argument may be NULL';
  END IF;
  IF kind NOT IN ('triggered','trend') THEN RAISE EXCEPTION 'kind must be triggered or trend'; END IF;
  IF extractor NOT IN ('morlet-energy-v1','none') THEN RAISE EXCEPTION 'extractor must be morlet-energy-v1 or none'; END IF;
  IF jsonb_typeof(provenance)<>'object' THEN RAISE EXCEPTION 'provenance must be a JSON object'; END IF;
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-capture-series/'||collection::oid||'/'||series_id,0));
  EXECUTE format('SELECT machine,kind,provenance,extractor FROM %s WHERE series_id=$1',rel.series) INTO existing USING series_id;
  IF existing.machine IS NOT NULL THEN
    IF existing.machine=machine AND existing.kind=kind AND existing.provenance=provenance
      AND existing.extractor=extractor THEN RETURN false; END IF;
    RAISE EXCEPTION 'capture series % already exists with different attributes',series_id;
  END IF;
  BEGIN
    EXECUTE format('INSERT INTO %s(series_id,machine,kind,provenance,extractor) VALUES ($1,$2,$3,$4,$5)',rel.series)
      USING series_id,machine,kind,provenance,extractor;
  EXCEPTION WHEN unique_violation THEN
    RAISE EXCEPTION 'capture series % already exists and is not visible to this role',series_id;
  END;
  RETURN true;
END $$;

-- Stores one triggered capture in one transaction (docs/triggered-captures.md): the setup if new, the acquisition
-- (an opaque ID derived from the key), one recording per role with the setup's rate (and channel, unit and quantum),
-- the memberships with offset_ns = minus the role's pre-trigger duration rounded to the nanosecond (the rounding as
-- offset_uncertainty_ns: 0 when exact, else 1), the samples (raw little-endian float64, as morlet_append_chunks_raw
-- takes them; an incomplete buffer is stored as given, never padded) and the capture row. The key is
-- (series_id, epoch, seq), or (series_id, trigger_utc_ns) when seq is NULL. An identical retry returns false; a
-- retry that differs in anything (setup, times, roles, samples, metadata) fails; any error leaves nothing.
-- roles[1] is the reference role: trigger_sample must equal its pretrigger_samples. metadata is added to the
-- acquisition's and every recording's metadata (for example the keys a row-security policy reads), next to
-- {"capture": {"series": ..., "fingerprint": ...}}.
CREATE FUNCTION public.morlet_append_capture(collection regclass,series_id text,epoch text,seq bigint,
  trigger_utc_ns bigint,trigger_uncertainty_ns bigint,clock_source text,trigger_sample bigint,setup jsonb,
  roles text[],samples bytea[],complete boolean,metadata jsonb DEFAULT '{}'::jsonb)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; fp text; acq_id text; existing record; ser record; spec jsonb; meta jsonb; k integer; n bigint;
  full_count integer:=0; rec_id text; rate numeric; num numeric; den numeric; off numeric; visible boolean; s bigint;
  m bigint; e bigint; ch record; have text[]; same boolean;
BEGIN
  IF collection IS NULL OR series_id IS NULL OR epoch IS NULL OR trigger_utc_ns IS NULL OR clock_source IS NULL
    OR trigger_sample IS NULL OR setup IS NULL OR roles IS NULL OR samples IS NULL OR complete IS NULL
    OR metadata IS NULL THEN
    RAISE EXCEPTION 'only seq and trigger_uncertainty_ns may be NULL';
  END IF;
  IF jsonb_typeof(metadata)<>'object' OR metadata ? 'capture' THEN
    RAISE EXCEPTION 'metadata must be a JSON object without a capture member';
  END IF;
  IF array_ndims(roles) IS DISTINCT FROM 1 OR array_ndims(samples) IS DISTINCT FROM 1
    OR array_lower(roles,1)<>1 OR array_lower(samples,1)<>1 OR cardinality(roles)<>cardinality(samples) THEN
    RAISE EXCEPTION 'roles and samples must be one-dimensional arrays of the same length, with subscripts from 1';
  END IF;
  IF array_position(roles,NULL) IS NOT NULL OR array_position(samples,NULL) IS NOT NULL
    OR (SELECT count(DISTINCT r) FROM unnest(roles) r)<>cardinality(roles) THEN
    RAISE EXCEPTION 'roles must be distinct and samples must not be NULL';
  END IF;
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  fp:=public.morlet_capture_fingerprint(setup);  -- validates the setup
  acq_id:=CASE WHEN seq IS NULL THEN public.morlet_capture_digest(ARRAY['capture','time',series_id,trigger_utc_ns::text])
    ELSE public.morlet_capture_digest(ARRAY['capture','seq',series_id,epoch,seq::text]) END;
  meta:=metadata||jsonb_build_object('capture',jsonb_build_object('series',series_id,'fingerprint',fp));
  -- One writer per key at a time: a concurrent identical call waits here, then (READ COMMITTED) finds the
  -- committed capture below and returns false.
  PERFORM pg_advisory_xact_lock(hashtextextended('morlet-capture/'||collection::oid||'/'||acq_id,0));
  IF seq IS NULL THEN
    EXECUTE format('SELECT * FROM %s k WHERE k.series_id=$1 AND k.trigger_utc_ns=$2 AND k.seq IS NULL',rel.captures)
      INTO existing USING series_id,trigger_utc_ns;
  ELSE
    EXECUTE format('SELECT * FROM %s k WHERE k.series_id=$1 AND k.epoch=$2 AND k.seq=$3',rel.captures)
      INTO existing USING series_id,epoch,seq;
  END IF;
  IF existing.acquisition_id IS NOT NULL THEN
    same:=existing.acquisition_id=acq_id AND existing.epoch=epoch AND existing.trigger_utc_ns=trigger_utc_ns
      AND existing.trigger_uncertainty_ns IS NOT DISTINCT FROM trigger_uncertainty_ns
      AND existing.clock_source=clock_source AND existing.trigger_sample=trigger_sample
      AND existing.reference_role=roles[1] AND existing.fingerprint=fp AND existing.complete=complete;
    IF same THEN
      EXECUTE format('SELECT metadata FROM %s WHERE acquisition_id=$1',rel.acq) INTO spec USING acq_id;
      same:=spec IS NOT DISTINCT FROM meta;
    END IF;
    IF same THEN
      EXECUTE format('SELECT array_agg(c.role ORDER BY c.role) FROM %s c WHERE c.acquisition_id=$1',rel.channels)
        INTO have USING acq_id;
      same:=(SELECT array_agg(r ORDER BY r) FROM unnest(roles) r) IS NOT DISTINCT FROM have;
    END IF;
    k:=1;
    WHILE same AND k<=cardinality(roles) LOOP
      EXECUTE format('SELECT c.recording_id,(r.checkpoint->>''end'')::bigint AS n,r.metadata FROM %s c
          JOIN %s r ON r.recording_id=c.recording_id WHERE c.acquisition_id=$1 AND c.role=$2',rel.channels,collection)
        INTO ch USING acq_id,roles[k];
      same:=ch.n IS NOT NULL AND octet_length(samples[k])%8=0 AND ch.n=octet_length(samples[k])/8
        AND ch.metadata IS NOT DISTINCT FROM meta
        AND (ch.n=0 OR public.morlet_read_interval_raw(collection,ch.recording_id,0,ch.n)=samples[k]);
      k:=k+1;
    END LOOP;
    IF same THEN RETURN false; END IF;
    RAISE EXCEPTION 'capture % of series % already exists with different attributes or samples',
      coalesce(seq::text,'at '||trigger_utc_ns),series_id;
  END IF;

  EXECUTE format('SELECT machine,kind,extractor FROM %s WHERE series_id=$1',rel.series) INTO ser USING series_id;
  IF ser.machine IS NULL THEN RAISE EXCEPTION 'capture series % does not exist or is not visible',series_id; END IF;
  IF ser.kind<>'triggered' THEN
    RAISE EXCEPTION 'capture series % is a % series; morlet_append_capture takes triggered captures only',series_id,ser.kind;
  END IF;
  IF (SELECT array_agg(r ORDER BY r) FROM unnest(roles) r)
    IS DISTINCT FROM (SELECT array_agg(r ORDER BY r) FROM jsonb_object_keys(setup->'roles') r) THEN
    RAISE EXCEPTION 'roles must be exactly the roles of the setup';
  END IF;
  FOR k IN 1..cardinality(roles) LOOP
    spec:=setup->'roles'->roles[k];
    -- the default extractor's range, for every series alike, so that a setup is valid or not whatever the series'
    -- extractor (and as in the embedded edition)
    IF (spec->>'rate_hz')::float8 NOT BETWEEN 128 AND 200000 THEN
      RAISE EXCEPTION 'role %: rate_hz % is outside 128..200000 Hz',roles[k],spec->>'rate_hz';
    END IF;
    n:=octet_length(samples[k]);
    IF n%8<>0 THEN RAISE EXCEPTION 'samples of role % must be a multiple of 8 bytes (little-endian float64)',roles[k]; END IF;
    n:=n/8;
    IF n>(spec->>'buffer_samples')::bigint THEN
      RAISE EXCEPTION 'role % has % samples, more than the setup''s buffer_samples %',roles[k],n,spec->>'buffer_samples';
    END IF;
    IF n=(spec->>'buffer_samples')::bigint THEN full_count:=full_count+1; END IF;
  END LOOP;
  IF complete AND full_count<cardinality(roles) THEN
    RAISE EXCEPTION 'a complete capture needs buffer_samples samples in every role';
  ELSIF NOT complete AND full_count=cardinality(roles) THEN
    RAISE EXCEPTION 'an incomplete capture misses samples in at least one role';
  END IF;
  IF trigger_sample<>(setup->'roles'->roles[1]->>'pretrigger_samples')::bigint THEN
    RAISE EXCEPTION 'trigger_sample must equal pretrigger_samples of the reference role % (roles[1])',roles[1];
  END IF;

  -- Setups are stored once per fingerprint. The table's check recomputes the fingerprint, so a row under it always
  -- holds this setup; a row another writer stored and this role cannot see is therefore the same setup.
  EXECUTE format('SELECT EXISTS(SELECT 1 FROM %s WHERE fingerprint=$1)',rel.setups) INTO visible USING fp;
  IF NOT visible THEN
    BEGIN
      EXECUTE format('INSERT INTO %s(fingerprint,setup) VALUES ($1,$2)',rel.setups) USING fp,setup;
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
  END IF;
  IF NOT public.morlet_create_acquisition(collection,acq_id,ser.machine,
      '1970-01-01 00:00:00+00'::timestamptz+floor(trigger_utc_ns::numeric/1000)::bigint*interval '1 microsecond',meta) THEN
    RAISE EXCEPTION 'acquisition % exists without its capture row',acq_id;
  END IF;
  FOR k IN 1..cardinality(roles) LOOP
    spec:=setup->'roles'->roles[k];
    rec_id:=public.morlet_capture_digest(ARRAY['capture-role',acq_id,roles[k]]);
    PERFORM public.morlet_start_recording(collection,rec_id,(spec->>'rate_hz')::float8,coalesce(spec->>'channel',roles[k]),
      coalesce(spec->>'unit',''),meta,512,256,'zscore',ser.extractor,coalesce((spec->>'quantum')::float8,1));
    -- Minus the pre-trigger duration pretrigger/rate in ns, exactly: rate = den/10^scale, so the duration is
    -- pretrigger*10^(9+scale)/den ns, rounded half up.
    rate:=(spec->>'rate_hz')::numeric;
    den:=rate*power(10::numeric,scale(rate));
    num:=(spec->>'pretrigger_samples')::numeric*power(10::numeric,9+scale(rate));
    off:=div(2*num+den,2*den);
    PERFORM public.morlet_add_acquisition_channel(collection,acq_id,rec_id,roles[k],(-off)::bigint,clock_source,
      CASE WHEN mod(num,den)=0 THEN 0::bigint ELSE 1::bigint END);
  END LOOP;
  FOR k IN 1..cardinality(roles) LOOP
    rec_id:=public.morlet_capture_digest(ARRAY['capture-role',acq_id,roles[k]]);
    n:=octet_length(samples[k])/8;
    s:=0;
    WHILE s<n LOOP
      m:=least(262144,n-s);
      e:=public.morlet_append_chunks_raw(collection,rec_id,s,substring(samples[k] FROM (8*s+1)::integer FOR (8*m)::integer),32768);
      IF e IS DISTINCT FROM s+m THEN
        RAISE EXCEPTION 'the append of role % of capture % ended at % instead of %',roles[k],acq_id,e,s+m;
      END IF;
      s:=s+m;
    END LOOP;
  END LOOP;
  EXECUTE format('INSERT INTO %s(acquisition_id,series_id,epoch,seq,fingerprint,trigger_utc_ns,trigger_uncertainty_ns,
      clock_source,trigger_sample,reference_role,complete) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)',rel.captures)
    USING acq_id,series_id,epoch,seq,fp,trigger_utc_ns,trigger_uncertainty_ns,clock_source,trigger_sample,roles[1],complete;
  RETURN true;
END $$;

-- The query behind morlet_list_captures and morlet_capture_gaps: the captures of a series ($1) whose trigger lies in
-- [$2, $3), each with its predecessor in the series (by trigger time, whatever its setup or completeness) and the gap
-- between them: 'none', 'missed' (a jump in seq within an epoch; missed is the count) or 'unknown' (reason: an epoch
-- change, a capture without seq, or a seq that does not increase); NULL for the series' first capture.
CREATE FUNCTION public.morlet_capture_sequence_sql(captures regclass)
RETURNS text LANGUAGE sql STABLE STRICT PARALLEL SAFE SET search_path=pg_catalog AS $$
  SELECT format('SELECT k.*,p.acquisition_id AS p_acquisition_id,p.epoch AS p_epoch,p.seq AS p_seq,
      p.trigger_utc_ns AS p_trigger_utc_ns,
      CASE WHEN p.acquisition_id IS NULL THEN NULL
        WHEN k.seq IS NULL OR p.seq IS NULL OR p.epoch<>k.epoch OR k.seq<=p.seq THEN ''unknown''
        WHEN k.seq=p.seq+1 THEN ''none'' ELSE ''missed'' END AS gap,
      CASE WHEN p.acquisition_id IS NULL THEN NULL
        WHEN k.seq IS NULL OR p.seq IS NULL THEN ''no sequence number'' WHEN p.epoch<>k.epoch THEN ''epoch change''
        WHEN k.seq<=p.seq THEN ''sequence not increasing'' END AS reason,
      CASE WHEN p.epoch=k.epoch AND k.seq>p.seq THEN k.seq-p.seq-1 END AS missed
    FROM %1$s k LEFT JOIN LATERAL (SELECT q.acquisition_id,q.epoch,q.seq,q.trigger_utc_ns FROM %1$s q
        WHERE q.series_id=k.series_id AND q.trigger_utc_ns<=k.trigger_utc_ns
          AND (q.trigger_utc_ns,coalesce(q.seq,-1),q.acquisition_id)<(k.trigger_utc_ns,coalesce(k.seq,-1),k.acquisition_id)
        ORDER BY q.trigger_utc_ns DESC,coalesce(q.seq,-1) DESC,q.acquisition_id DESC LIMIT 1) p ON true
    WHERE k.series_id=$1 AND k.trigger_utc_ns>=$2 AND k.trigger_utc_ns<$3',captures)
$$;

-- Captures of a series with a trigger in [t_from, t_to) (UTC ns), in trigger order, at most lim, with the gap marker
-- before each one (gap_before: NULL for the series' first capture, else 'none', 'missed' or 'unknown'; missed_before:
-- the number of missed captures, NULL when unknown). fingerprint restricts the list to one setup and only_complete to
-- complete buffers; the markers still refer to the series' previous capture. Under row security only visible
-- captures count, so a capture the caller cannot see shows as missed.
CREATE FUNCTION public.morlet_list_captures(collection regclass,series_id text,t_from bigint,t_to bigint,
  fingerprint text DEFAULT NULL,only_complete boolean DEFAULT false,lim integer DEFAULT 1000)
RETURNS TABLE(acquisition_id text,epoch text,seq bigint,trigger_utc_ns bigint,trigger_uncertainty_ns bigint,
  clock_source text,trigger_sample bigint,reference_role text,setup_fingerprint text,complete boolean,
  received_at timestamptz,gap_before text,missed_before bigint)
LANGUAGE plpgsql STABLE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record;
BEGIN
  IF collection IS NULL OR series_id IS NULL OR t_from IS NULL OR t_to IS NULL OR only_complete IS NULL OR lim IS NULL THEN
    RAISE EXCEPTION 'only fingerprint may be NULL';
  END IF;
  IF t_to<=t_from THEN RAISE EXCEPTION 't_to must be after t_from'; END IF;
  IF lim NOT BETWEEN 1 AND 100000 THEN RAISE EXCEPTION 'lim must be 1..100000'; END IF;
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  RETURN QUERY EXECUTE format('SELECT x.acquisition_id,x.epoch,x.seq,x.trigger_utc_ns,x.trigger_uncertainty_ns,
      x.clock_source,x.trigger_sample,x.reference_role,x.fingerprint,x.complete,x.received_at,x.gap,x.missed
    FROM (%s) x WHERE ($4::text IS NULL OR x.fingerprint=$4) AND (NOT $5 OR x.complete)
    ORDER BY x.trigger_utc_ns,coalesce(x.seq,-1),x.acquisition_id LIMIT $6',
    public.morlet_capture_sequence_sql(rel.captures))
    USING series_id,t_from,t_to,fingerprint,only_complete,lim;
END $$;

-- The gaps of a series before each capture with a trigger in [t_from, t_to): 'missed' ranges of seq within an epoch
-- (first_missed..last_missed, missed captures), and 'unknown' spans where the number of missed captures cannot be
-- known (reason: an epoch change, no sequence number, or a sequence that does not increase), never reported as zero.
-- Nothing is reported before the series' first capture or after the last one in the range. Under row security only
-- visible captures count.
CREATE FUNCTION public.morlet_capture_gaps(collection regclass,series_id text,t_from bigint,t_to bigint)
RETURNS TABLE(kind text,reason text,epoch_before text,epoch_after text,first_missed bigint,last_missed bigint,
  missed bigint,acquisition_before text,trigger_before_ns bigint,acquisition_after text,trigger_after_ns bigint)
LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record;
BEGIN
  IF t_to<=t_from THEN RAISE EXCEPTION 't_to must be after t_from'; END IF;
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  RETURN QUERY EXECUTE format('SELECT x.gap,x.reason,x.p_epoch,x.epoch,
      CASE WHEN x.gap=''missed'' THEN x.p_seq+1 END,CASE WHEN x.gap=''missed'' THEN x.seq-1 END,
      CASE WHEN x.gap=''missed'' THEN x.missed END,x.p_acquisition_id,x.p_trigger_utc_ns,x.acquisition_id,x.trigger_utc_ns
    FROM (%s) x WHERE x.gap IN (''missed'',''unknown'')
    ORDER BY x.trigger_utc_ns,coalesce(x.seq,-1),x.acquisition_id',public.morlet_capture_sequence_sql(rel.captures))
    USING series_id,t_from,t_to;
END $$;

-- The collection's capture indicator cache when this role may read it and samples cannot change without their end
-- changing (no memory levels); else NULL (#699).
CREATE FUNCTION public.morlet_capture_indicator_cache(collection regclass)
RETURNS regclass LANGUAGE plpgsql STABLE STRICT SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE cache regclass;
BEGIN
  SELECT to_regclass(format('%I.%I',ns.nspname,cl.relname||'_cap_indicators')) INTO cache
    FROM pg_class cl JOIN pg_namespace ns ON ns.oid=cl.relnamespace WHERE cl.oid=collection;
  IF cache IS NULL OR (SELECT m.episodes FROM public.morlet_memory_relations(collection) m) IS NOT NULL
      OR NOT has_table_privilege(cache,'SELECT') THEN
    RETURN NULL;
  END IF;
  RETURN cache;
END $$;

-- Indicators of a whole capture recording: rms, peak, crest_factor, kurtosis, then the band RMS of each band
-- (morlet_interval_indicators); NULL for a recording without samples. They are cached in <c>_cap_indicators
-- (#699) per recording, band set and version, for the recording's current end, so a comparison against a long
-- history does not decode every history capture again. Values are stored as computed (float8, bit for bit). The
-- cache is skipped where samples can change without the end changing (memory levels compact them), and writing to
-- it is best effort: a role or transaction that cannot write (read-only, no privilege, row security) computes as
-- before.
CREATE FUNCTION public.morlet_capture_indicators(collection regclass,recording_id text,bands float8[])
RETURNS float8[] LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE n bigint; i record; v float8[]; cache regclass; key float8[]:=coalesce(bands,'{}'::float8[]);
BEGIN
  EXECUTE format('SELECT (checkpoint->>''end'')::bigint FROM %s WHERE recording_id=$1',collection) INTO n USING recording_id;
  IF n IS NULL OR n=0 THEN RETURN NULL; END IF;
  cache:=public.morlet_capture_indicator_cache(collection);
  IF cache IS NOT NULL THEN
    EXECUTE format('SELECT indicators FROM %s WHERE recording_id=$1 AND bands=$2 AND version=''v3'' AND end_sample=$3',
      cache) INTO v USING recording_id,key,n;
    IF v IS NOT NULL THEN RETURN v; END IF;
  END IF;
  SELECT * INTO i FROM public.morlet_interval_indicators(collection,recording_id,0,n,bands);
  v:=ARRAY[i.rms,i.peak,i.crest_factor,i.kurtosis]||coalesce(i.band_rms,
    array_fill(NULL::float8,ARRAY[coalesce(array_length(bands,1),0)]));
  IF cache IS NOT NULL AND has_table_privilege(cache,'INSERT') AND current_setting('transaction_read_only')='off' THEN
    BEGIN
      EXECUTE format('INSERT INTO %s(recording_id,bands,version,end_sample,indicators) VALUES ($1,$2,''v3'',$3,$4)
        ON CONFLICT DO NOTHING',cache) USING recording_id,key,n,v;
    -- refused (privilege, row security, read-only) or the recording deleted meanwhile: keep the computed values
    EXCEPTION WHEN insufficient_privilege OR read_only_sql_transaction OR foreign_key_violation THEN NULL;
    END;
  END IF;
  RETURN v;
END $$;

-- Compares a capture with the previous complete captures of its series with the same setup (fingerprint), at most
-- `previous` of them, per role and indicator (rms, peak, crest_factor, kurtosis and the band RMS of each [low, high)
-- band in Hz, from morlet_interval_indicators over each recording's samples). For each: the value, the number of
-- history values, its rank among them and itself (ascending: 1 + the number of history values below it), the
-- history's median and median absolute deviation (MAD), and the robust deviation 0.6745*(value - median)/MAD.
-- status is 'within' (|deviation| <= 3.5), 'outside' (above, or a value off a history whose MAD is 0),
-- 'insufficient_history' (fewer than 5 history values; no deviation) or 'undefined' (no value, for example the
-- kurtosis of a constant signal). A rank and a deviation describe the history; they are not a diagnosis.
CREATE FUNCTION public.morlet_compare_capture(collection regclass,acquisition_id text,previous integer DEFAULT 20,
  bands float8[] DEFAULT NULL)
RETURNS TABLE(role text,indicator text,value float8,history integer,rank integer,median float8,mad float8,
  robust_deviation float8,status text)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path=pg_catalog AS $$
DECLARE rel record; cap record; ch record; names text[]; hist_ids text[]; cur float8[]; vals float8[]; h record;
  hv float8[]; allv float8[]; j integer; med float8; dev float8; cache regclass; cached text;
BEGIN
  IF collection IS NULL OR acquisition_id IS NULL OR previous IS NULL THEN
    RAISE EXCEPTION 'only bands may be NULL';
  END IF;
  IF previous NOT BETWEEN 1 AND 1000 THEN RAISE EXCEPTION 'previous must be 1..1000'; END IF;
  IF bands IS NOT NULL AND cardinality(bands)>0 AND (array_ndims(bands)<>2 OR array_length(bands,2)<>2) THEN
    RAISE EXCEPTION 'bands must be an n x 2 array of [low, high) in Hz';
  END IF;
  IF cardinality(bands)=0 THEN bands:=NULL; END IF;
  SELECT * INTO rel FROM public.morlet_capture_relations(collection);
  EXECUTE format('SELECT * FROM %s WHERE acquisition_id=$1',rel.captures) INTO cap USING acquisition_id;
  IF cap.acquisition_id IS NULL THEN
    RAISE EXCEPTION 'capture % does not exist or is not visible',acquisition_id;
  END IF;
  names:=ARRAY['rms','peak','crest_factor','kurtosis']||coalesce(ARRAY(SELECT format('band_rms[%s,%s)',bands[b][1],
    bands[b][2]) FROM generate_subscripts(bands,1) b ORDER BY b),'{}');
  EXECUTE format('SELECT array_agg(q.acquisition_id) FROM (SELECT k.acquisition_id FROM %s k
      WHERE k.series_id=$1 AND k.fingerprint=$2 AND k.complete AND k.acquisition_id<>$3
        AND (k.trigger_utc_ns,coalesce(k.seq,-1),k.acquisition_id)<($4,coalesce($5,-1),$3)
      ORDER BY k.trigger_utc_ns DESC,coalesce(k.seq,-1) DESC,k.acquisition_id DESC LIMIT $6) q',rel.captures)
    INTO hist_ids USING cap.series_id,cap.fingerprint,cap.acquisition_id,cap.trigger_utc_ns,cap.seq,previous;
  -- The history's cached indicators in one query per role (#699); only the missing ones are computed.
  cache:=public.morlet_capture_indicator_cache(collection);
  cached:=CASE WHEN cache IS NULL THEN 'NULL::float8[]' ELSE format('(SELECT x.indicators FROM %s x
      WHERE x.recording_id=c.recording_id AND x.bands=$3 AND x.version=''v3'' AND x.end_sample=%s)',
      cache,public.morlet_recording_end_sql(collection,'r.')) END;
  FOR ch IN EXECUTE format('SELECT c.role,c.recording_id FROM %s c WHERE c.acquisition_id=$1 ORDER BY c.role',
      rel.channels) USING cap.acquisition_id
  LOOP
    cur:=public.morlet_capture_indicators(collection,ch.recording_id,bands);
    allv:=NULL;  -- one row per history capture with this role
    FOR h IN EXECUTE format('SELECT c.recording_id,%s AS v FROM %s c JOIN %s r ON r.recording_id=c.recording_id
        WHERE c.acquisition_id=ANY($1) AND c.role=$2',cached,rel.channels,collection)
      USING coalesce(hist_ids,'{}'),ch.role,coalesce(bands,'{}'::float8[])
    LOOP
      hv:=coalesce(h.v,public.morlet_capture_indicators(collection,h.recording_id,bands));
      IF hv IS NOT NULL THEN allv:=allv||ARRAY[hv]; END IF;
    END LOOP;
    FOR j IN 1..cardinality(names) LOOP
      role:=ch.role; indicator:=names[j]; value:=cur[j];
      vals:=coalesce(ARRAY(SELECT allv[r][j] FROM generate_subscripts(allv,1) r WHERE allv[r][j] IS NOT NULL),'{}');
      history:=cardinality(vals);
      rank:=CASE WHEN value IS NULL THEN NULL ELSE 1+(SELECT count(*) FROM unnest(vals) v WHERE v<value) END;
      median:=NULL; mad:=NULL; robust_deviation:=NULL;
      IF history>0 THEN
        SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY v) INTO med FROM unnest(vals) v;
        SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY abs(v-med)) INTO dev FROM unnest(vals) v;
        median:=med; mad:=dev;
      END IF;
      IF value IS NULL THEN status:='undefined';
      ELSIF history<5 THEN status:='insufficient_history';
      ELSE
        robust_deviation:=CASE WHEN mad>0 THEN 0.6745*(value-median)/mad WHEN value=median THEN 0 END;
        status:=CASE WHEN robust_deviation IS NULL OR abs(robust_deviation)>3.5 THEN 'outside' ELSE 'within' END;
      END IF;
      RETURN NEXT;
    END LOOP;
  END LOOP;
END $$;
