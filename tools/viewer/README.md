# MorletDB Studio

MorletDB Studio is the web app for recordings in MorletDB. Its code is `tools/viewer` (`viewer.py` serves it), so
commands and paths still say "viewer"; in Docker with demo data: [examples/studio](../../examples/studio/README.md).

![The spectrum of a bearing with an outer-race defect: the comb of outer-race harmonics lines up with the fault-frequency markers computed from shaft speed and bearing geometry.](../../assets/screenshots/studio-spectrum.jpg)

A local web page, read-only by default, for looking at recordings the way the context workflow
sees them:
- the waveform, with zoom, pan and min/max per pixel computed in the database;
- context, segment and label lanes;
- a click on a segment compares it with history (`morlet_compare_summary` and
  per-value `morlet_compare_to_history`);
- a selected window runs an investigation (the Python SDK's `Client.investigate`, as the MCP server does): similar
  stored windows with coverage and evidence states. A match or a similar occurrence opens
  [side by side](#side-by-side-574) with the query;
- per value, where the segment sits in its history (dots: history, bar: this
  segment), and similar other occurrences of the context
  (`morlet_history_neighbors`) with their labels; click one to open it. They are
  for browsing, not diagnosis: their labels describe those occurrences, and in
  [C4](../../evaluation/context/c4/results/RESULTS.md) they named the event worse
  than the machine's last label;
- with `--allow-labels`, label a selection or a segment, or retract a label, from
  the page;
- for recordings in an acquisition, the other channels are drawn under the waveform
  on the same acquisition-time axis. The comparison then also lists every channel
  side by side (`morlet_compare_acquisition`), with options for "history before
  this point only" and "include level (p75) in score".

```sh
python -m pip install -r tools/viewer/requirements.txt
DATABASE_URL=postgresql://user@localhost/db python tools/viewer/viewer.py   # http://127.0.0.1:8765
```

To try it on synthetic data, run `python tools/viewer/demo.py` against a scratch
database first. Unlike the viewer, the demo script writes: it drops and recreates
`demo_spindle*` tables, so use a role and database meant for that. It creates `demo_spindle`: 8 parts with program/block/tool/part
context, an air cut in part 6 (labelled) and chatter in part 7. Each part is an
acquisition with two channels: spindle vibration (5 kHz) and spindle current
(500 Hz, a separately clocked logger, +2 ms ± 1 ms).

## Spectral analysis (SQL 0.3.19 or later)

Under the waveform, tabs analyse the selection, or the visible range without one:

- **Spectrum** (`morlet_spectrum`): analysis lines (or automatic: 1 Hz or finer), window, peak or RMS amplitude or power
  density, a linear or dB axis. Drag to zoom into a frequency range and double-click to reset. The hover shows the
  nearest peak. Cursors:
  - **Harmonics:** click a peak to mark its multiples.
  - **Sidebands:** click a carrier, then give the spacing Δf, to mark carrier ± k·Δf.
  - **Fault frequencies:** enter the shaft speed and the bearing geometry (rolling elements, element and pitch diameter,
    contact angle) or a gear's tooth count to mark the outer and inner race, rolling element, cage and gear mesh
    frequencies with their harmonics. The chips turn each family on or off.
  The table lists the first 40 markers by frequency with the nearest peak and its value. The geometry stays in the page; nothing is
  written.
  **Envelope of** a band (`morlet_envelope_spectrum`) shows the repetition rate of impacts that ring a resonance; for
  the demo bearing, 2000-5000 Hz. **CSV** downloads the spectrum with its parameters.

  ![The envelope spectrum of the defective demo bearing: the outer-race frequency (88 Hz) and its harmonics are the highest peaks, on the fault-frequency markers.](../../assets/screenshots/studio-envelope.jpg)
- **Spectrogram** (`morlet_spectrogram`): columns that average their segments (never a subsample), on a single-hue
  scale in dB or linear, with the time and frequency of each cell on hover.
- **Indicators** (`morlet_interval_indicators`): RMS, peak, peak-to-peak, crest factor, kurtosis, skewness, mean, and
  the RMS in frequency bands you give (for example `10-1000, 1000-5000`).
- **Compare with history** and **Similar windows**: as before; [side by side](#side-by-side-574) below.

The spectrum states its segment, averaging, window, resolution and unit; the spectrogram its segment, window and
resolution; the indicators their band segment. Against a database
before SQL 0.3.19 the tabs say so and the rest of the viewer works as before.

![A spectrogram of the spindle demo: tooth-passing lines per program block and, in block N20, chatter at 870 Hz.](../../assets/screenshots/studio-spectrogram.jpg)

## Side by side (#574)

**Find similar** on a selection of at least 512 samples runs an investigation through the Python SDK
([`Client.investigate`](../../docs/python-sdk.md), the result the MCP server returns too), in one read-only snapshot. The
selection snaps to a stored window size (a power of two from 512 to 32,768 samples). With a selected segment that holds the
selection, the investigation also compares its context with history. The tab lists the matches with their recording and
original sample interval, the evidence states (`unsearched_ranges`, `coverage_unknown`, `insufficient_history`, ...) and
the SDK's notes. Without the SDK it falls back to the plain search and says so.

**Side by side** on a match (or on an occurrence in **Compare with history**) opens the query and that precedent next
to each other:

- **Own coordinates.** Each pane names its recording, channel, unit, rate and its zero-based, half-open sample interval
  `[start, end)` in that recording. The hover shows the sample number under the cursor in both panes.
- **Linked zoom on a time axis.** Both panes share one relative time axis (0 s is the start of each interval) and zoom and
  pan together. Recordings with different sample rates line up in seconds, not by sample index.
- **Scorer lag, as a display offset.** For a search match the page asks the SDK for the scorer's explanation
  (`Client.explain_match`, the search's `max_lag_fraction`) and shows the winning lag with its sign: a positive lag pairs
  query sample *t* + lag with precedent sample *t*, so a feature of the query lies that many samples earlier in the
  precedent ([search contract](../../docs/search-contract.md)). It is no finer than one envelope step (10 samples).
  **Align by scorer lag** shifts the precedent's drawing by the lag; its samples and coordinates stay as stored. History
  occurrences are found by context values, not by waveform, so they have no lag.
- **Original samples or overview.** A pane draws original samples when they fit its width, else the min/max of each
  pixel's samples, labelled "min/max overview (not original samples)".
- **Unavailable samples.** Ranges whose raw chunks are not stored (compacted by episodic memory, or not visible to this
  role) are hatched and labelled "unavailable", never filled or interpolated; the pane says how many samples in view are
  missing. Outside the recording the pane is shaded.
- **Context comparison.** A table marks each field matched, different or unknown: channel, sample rate, unit,
  calibration (`metadata.calibration`), every other metadata key, the context of the segment around each interval and,
  in an acquisition, the clock source. A field that one side does not record is unknown, not assumed equal.
- **Coverage and timing.** The coverage the investigation reports (samples per state of the compatible recordings, or
  "coverage unknown"), insufficient history and its evidence states. Per pane: the UTC time of the first and last
  sample with the uncertainty the server reports (`morlet_sample_utc`: anchors or start + rate, extrapolation, linear
  clock assumption), or "UTC unknown" with the reason; and an acquisition channel's clock source, offset and offset
  uncertainty. The demo recordings have no time axis, so their UTC is unknown; their current channel shows its
  +2 ms ± 1 ms clock offset.
- **Export evidence.** For a pair from an investigation, the page asks the server for the SDK's evidence bundle
  (`Client.export_evidence`, reference only: SHA-256 digests of every interval, no samples) and saves `manifest.json` and
  `report.html`. Put both into a new folder to check them with `morletdb.verify_evidence(folder,
  expected_manifest_sha256=...)`, using the manifest digest the page shows. The export is a fresh snapshot and can differ
  from the list on the page after new data. The server writes nothing; the browser saves the files.

Matches and occurrences are comparisons, not diagnoses: a precedent's labels describe that occurrence, not the query.
The investigation needs the Python SDK: installed (`python -m pip install ./sdk/python`), or this checkout's
`sdk/python/src`, which the viewer finds by itself; the Studio image includes it.

**Fleet** lists every collection the role can read, with recordings, channels, duration and the highest sample
rate. Click a collection to explore it.

To try it, `tools/viewer/demo.py` also creates `demo_bearing`: a healthy and a defective drive-end bearing, 30 s at
25.6 kHz. Enter 1476 rpm, 9 rolling elements, 7.94 mm, 39.04 mm and 0° to mark the outer-race frequency at 88.2 Hz.

## Labels from the page (opt-in)

```sh
DATABASE_URL=postgresql://... python tools/viewer/viewer.py --allow-labels
```

- **Adding a label:** select a range on the waveform (or click a segment), press
  **Label…**, then enter a label and an optional note.
- **Retracting a label:** click it in the labels lane.
- **The only writes:** `morlet_add_label` and `morlet_retract_label`, on a
  separate connection under the caller's role.
- **Why label:** labelled segments can be kept out of history (the default in the
  comparison), and labels are the evaluation sets of the future.

## Safety

- **Local by default.** The server binds to 127.0.0.1. It answers only requests
  addressed to `127.0.0.1` or `localhost` on its port (421 otherwise), which
  guards against DNS rebinding. Behind a reverse proxy a delegated login replaces this
  check (previous section).
- **Access token beyond loopback.** With `--listen` on another address (for example `0.0.0.0` in a container, as in
  [examples/studio](../../examples/studio/README.md)), every request also needs an access token. It is
  `MORLET_VIEWER_ACCESS_TOKEN` (16 to 256 characters of letters, digits, `_` or `-`; anything else is refused at start)
  or a random one per start. The address printed at start carries it as `?access=…`; opening it once sets an HttpOnly,
  SameSite=Strict cookie and drops the token from the address. Without the cookie the server answers 401. Publish the
  port only where you would accept that the token holder sees what the database role sees; there is no TLS.
- **Read-only by default.** Every reading session starts with
  `default_transaction_read_only=on` and a 20 s statement timeout. Without
  `--allow-labels` the server writes nothing to the database. The only other POST is
  the optional assistant, which reads through the same read-only sessions. Investigations, explanations and evidence
  exports run in those sessions too, in one read-only REPEATABLE READ snapshot, under the same role.
- **Guarded writes.** With `--allow-labels`, a write must carry a random token
  generated for this run. Only the served page knows it, and sends it as a custom
  header. A write must also be JSON, at most 10 kB, and come from this server's
  origin if the browser sends one. Another website open in the same browser can
  therefore not label or retract anything. It uses the caller's
  role, so permissions and row-level security apply unchanged.
- **Discovered names only.** Collections are accepted only if they are
  discovered stream collections the role can read. All values go through query
  parameters.
- **Self-contained page.** It loads nothing from the network: no CDN, no fonts,
  and a restrictive Content-Security-Policy. Only the server talks to the network,
  and only when you ask the optional assistant a question (to the model provider).

## Behind a reverse proxy (delegated login)

Studio can sit behind a proxy that already logs people in (a company portal, an OAuth proxy, a device's web front
end), so that people use their own login and nobody shares an access token.

```sh
# A JWT from the proxy's identity provider, verified offline against its public key, served under /morlet on a socket
python tools/viewer/viewer.py --unix-socket /run/morlet/studio.sock --base-path /morlet \
    --auth jwt --jwt-key idp-public.pem --jwt-issuer https://idp.example --jwt-audience studio \
    --read-scope studio.read --label-scope studio.label --allow-labels

# An authenticating proxy that sets X-Forwarded-User and X-Forwarded-Groups (Unix socket or loopback only)
python tools/viewer/viewer.py --listen 127.0.0.1 --auth header --groups-header X-Forwarded-Groups \
    --read-scope maintenance
```

- **Where it listens.**
  - `--unix-socket PATH` creates the socket with mode 0660, so only its owner and group can connect. Mode alone does
    not give the proxy access: run Studio as the proxy's user, or pass `--socket-group GROUP` (the proxy's group, of
    which Studio's user must be a member), and make sure the proxy can enter the socket's directory. A stale socket
    file (connection refused) is replaced; a live one, any other file at that path, or a socket that cannot be
    checked is refused.
  - `--base-path /morlet` is the prefix the proxy serves Studio under. Requests work with or without the prefix (proxies
    differ), and `/morlet` redirects to `/morlet/` when the proxy passes it on. The page calls the API under the base
    path, so it also works when the proxy strips the prefix and the address has no trailing slash. Without a base
    path the page uses relative paths.
- **`--auth jwt`.**
  - The token comes from `Authorization: Bearer …` or, with `--jwt-cookie NAME`, from a cookie.
  - `--jwt-key` is a PEM public key, a PEM certificate or a JWKS file, read at start; nothing is fetched over the
    network. Private keys and symmetric (HMAC) keys are refused.
  - Each key verifies only the algorithms of its own type (RSA: RS/PS, EC: ES with its curve, Ed25519/Ed448: EdDSA). A
    token without expiry, with the `none` algorithm, or with another issuer or audience (when `--jwt-issuer`,
    `--jwt-audience` are given) gets 401. 30 s of clock skew is allowed.
  - The user is `--user-claim` (default `sub`). The scopes are `--scope-claim` (default `scope`), a list or a
    space-separated string; a dotted path such as `realm_access.roles` reaches nested claims.
- **`--auth header`.** Studio trusts `--user-header` (default `X-Forwarded-User`, exactly one) and the comma- or
  space-separated `--groups-header`. Anyone who can reach Studio could set those headers, so this mode is refused
  unless Studio listens on a Unix socket or a loopback address that only the proxy uses.
- **Permissions.**
  - `--read-scope` (repeatable; any one is enough) is the scope or group needed to read. Without it, any authenticated
    identity can read.
  - `--label-scope` is needed for label writes, together with `--allow-labels`.
  - A missing or invalid login gets 401; a valid one without the scope gets 403.
- **What changes, and what doesn't.**
  - In these modes the login replaces the Host check and the access token: behind a proxy the Host is the proxy's
    name.
  - Writes keep their other guards: the page's per-run token header and JSON. If the browser sends an `Origin`, it
    must match `--public-origin` (repeatable) or, without it, the forwarded host.
  - The database connection is unchanged: reads are read-only sessions under the `DATABASE_URL` role. Labels are
    written under that role, so their author is the role, not the person who is logged in. Recording the person needs
    a SQL change (#690).
- **No TLS in Studio.** The proxy terminates TLS. Put the socket or the loopback port where only the proxy reaches
  it.

PyJWT and cryptography (in `requirements.txt`) are needed only for `--auth jwt`.

## Reading the comparison

- **Score:** the largest relative deviation over duration, std, crest and
  kurtosis. This is the score evaluated in C2 and C3. Dimmed values are shown but
  do not count.
- **Rank against history:** "exceeds k of n history segments" ranks the score
  against leave-one-out scores of the same context.
  - Status badges ("within history", "elevated", "unusual for this context")
    appear only with at least 20 history segments.
  - Below that, the rank is too coarse: exceeding all of 7 happens by chance one
    time in eight.
- **History excludes labelled segments** by default (checkbox), so a known air
  cut does not become "normal".
- **Tool age.** For gradual wear, time in use tracks nearly as well as sensor
  values (C1). Read scores next to tool age.

## Limits

- Overview requests cover at most 2^22 samples (zoom in for longer recordings).
- Spectral analysis takes at most 4,194,304 samples per spectrum and 67,108,864 per spectrogram, with work limits
  ([details](../../docs/spectral-analysis.md)); select a shorter range otherwise.
- Analysis tabs work on the open channel. Other channels of an acquisition are drawn and compared, not analysed
  together; there is no order tracking (it needs a tachometer channel), no alarm and no spectral mask yet.
- Fault-frequency geometry and cursors stay in the page; nothing is saved.
- No editing: context is added through SQL, labels with `--allow-labels` or SQL.

## Assistant (optional)

The ✦ Assistant button opens a side panel where you can ask about the recordings in plain language ("Find bearing
faults", "Compare with the others"). The assistant is Claude, running a read-only tool loop on this viewer's server
(`assistant.py`). Its tools list collections and recordings, compute spectrum or envelope-spectrum peaks and
condition indicators in the database, work out kinematic fault frequencies, and open things in the viewer. Each answer
shows the tool calls it made, and what it opens (recording, interval, tab, envelope band, bearing geometry) is applied
visibly in the page. It cannot write.

- **API key.** Enter it in the panel's settings. By default it stays only in the page's memory; tick "remember in this
  browser" to keep it in this browser's local storage. Alternatively, start the viewer with `ANTHROPIC_API_KEY` set
  (the studio passes it through from your shell). The server uses the key for each question and never stores, logs
  or returns it.
- **Data access.** *Metadata only* (the default) shares collection and recording names, rates, units, durations and
  metadata (free-form JSON, passed on as stored, cut to 2,000 characters per recording). *Computed results* also shares
  the spectrum peaks and indicators the assistant computes. The assistant's tools never read or send stored samples,
  but anything written into a recording's metadata is sent as it is. Whatever is shared goes to the model provider
  under your key and its terms.
- **Model.** `claude-opus-5-5` by default; another model id can be entered. With "fall back to another model if one
  declines" (on by default) the provider may answer with another model when the first declines a request.
- **Requests.** The page's POST needs a per-run session token that only the served page carries, a same-origin JSON
  request and, beyond loopback, the access cookie. Conversations are kept in the server's memory (the newest 20, at
  most 80 messages each, one question at a time) and are lost when it stops.
- **Page actions.** The server checks what the assistant asks the page to show (the recording exists, the interval
  lies inside it and spans at most 4,194,304 samples, the band satisfies 0 ≤ low < high ≤ half the sample rate, the speed,
  counts and diameters are positive and the contact angle lies in [0°, 90°)), and the page checks again. An answer that arrives after you changed the recording is labelled as such,
  and its view changes are not applied.

It needs the `anthropic` package (in `requirements.txt`). `test_assistant.py` tests the tool loop, the data levels,
the page actions, the request guard and that the key is never echoed, all with a fake model client.
