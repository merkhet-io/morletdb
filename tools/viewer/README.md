# MorletDB Studio

MorletDB Studio is the web app for recordings in MorletDB. Its code is `tools/viewer` (`viewer.py` serves it), so
commands and paths still say "viewer"; in Docker with demo data: [examples/studio](../../examples/studio/README.md).

![The spectrum of a bearing with an outer-race defect: the comb of outer-race harmonics lines up with the fault-frequency markers computed from shaft speed and bearing geometry.](../../assets/screenshots/studio-spectrum.jpg)

A local, read-only web page for looking at recordings the way the context workflow
sees them:
- the waveform, with zoom, pan and min/max per pixel computed in the database;
- context, segment and label lanes;
- a click on a segment compares it with history (`morlet_compare_summary` and
  per-value `morlet_compare_to_history`);
- a selected window searches for similar windows (`morlet_search_envelope_interval`);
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
- **Compare with history** and **Similar windows**: as before.

The spectrum states its segment, averaging, window, resolution and unit; the spectrogram its segment, window and
resolution; the indicators their band segment. Against a database
before SQL 0.3.19 the tabs say so and the rest of the viewer works as before.

![A spectrogram of the spindle demo: tooth-passing lines per program block and, in block N20, chatter at 870 Hz.](../../assets/screenshots/studio-spectrogram.jpg)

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
  guards against DNS rebinding.
- **Access token beyond loopback.** With `--listen` on another address (for example `0.0.0.0` in a container, as in
  [examples/studio](../../examples/studio/README.md)), every request also needs an access token. It is
  `MORLET_VIEWER_ACCESS_TOKEN` (16 to 256 characters of letters, digits, `_` or `-`; anything else is refused at start)
  or a random one per start. The address printed at start carries it as `?access=…`; opening it once sets an HttpOnly,
  SameSite=Strict cookie and drops the token from the address. Without the cookie the server answers 401. Publish the
  port only where you would accept that the token holder sees what the database role sees; there is no TLS.
- **Read-only by default.** Every reading session starts with
  `default_transaction_read_only=on` and a 20 s statement timeout. Without
  `--allow-labels` the server writes nothing to the database. The only other POST is
  the optional assistant, which reads through the same read-only sessions.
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
