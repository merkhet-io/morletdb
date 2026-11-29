# MorletDB Studio in one command

MorletDB Studio (waveforms, context, spectral analysis and the optional assistant) on synthetic demo data, in Docker:

```sh
cd examples/studio
docker compose up -d --build        # the first build compiles pg_morlet from this checkout (about 10 minutes)
docker compose logs viewer          # prints the address to open: http://127.0.0.1:8765/?access=...
docker compose down -v              # removes everything
```

It starts three services:

| Service | Role |
|---|---|
| `morletdb` | PostgreSQL 17 with pg_morlet, built from this checkout (`deploy/Dockerfile`) |
| `demo` | `tools/viewer/demo.py`, once: a CNC spindle (8 parts, two channels, context, an air cut and chatter) and a pump bearing, healthy and with an outer-race defect |
| `viewer` | `tools/viewer/viewer.py`, read-only, published on 127.0.0.1:8765 only (another port: `STUDIO_PORT=8800`) |

Inside its container the viewer listens on all interfaces, so it also requires an access token: the address in its log
carries it, and opening that address once sets a cookie for this browser. Set `MORLET_VIEWER_ACCESS_TOKEN` to choose the
token instead of a random one per start: 16 to 256 characters of letters, digits, `_` or `-` (it goes into a URL and a
cookie; anything else is refused at start).

## A tour

1. **Fleet** lists both collections. Click `public.demo_bearing`.
2. Open `pump-7-de-2026-10-15`. On **Spectrum**, switch to dB and drag over 0–600 Hz. Under fault frequencies enter
   1476 rpm, 9 rolling elements, 7.94 mm, 39.04 mm and 0°. The comb of peaks at 88, 176, 264 Hz and up sits on the
   outer-race (BPFO) markers. The healthy recording from 1 October has no such comb. Tick **Envelope of** 2000-5000:
   the envelope spectrum shows the outer-race frequency and its harmonics as its highest peaks.
3. **Indicators** shows the defect as a crest factor near 8 and a kurtosis above 5, against about 3 and 2 for the
   healthy bearing, and as four times the RMS in 1000–5000 Hz.
4. In `public.demo_spindle`, open `part-007-vib` and the **Spectrogram**: each program block has its own
   tooth-passing line, and block N20 adds chatter at 870 Hz. Click the N20 segment for **Compare with history**.

Everything is computed on request from the stored samples (`morlet_spectrum`, `morlet_spectrogram`,
`morlet_interval_indicators`, SQL 0.3.19). Spectra say which segment, window, resolution and unit they used; indicators
state their unit and band segment.
See [docs/spectral-analysis.md](../../docs/spectral-analysis.md) and the [viewer](../../tools/viewer/README.md).

## Assistant (optional)

The ✦ Assistant button asks Claude about the recordings ("Find bearing faults"), with read-only tools that compute
peaks and indicators in the database and never send stored samples. Enter an API key in its settings, or start with
`ANTHROPIC_API_KEY` set in your shell; compose passes it to the viewer. What is shared, and with whom, is in the
[viewer's README](../../tools/viewer/README.md#assistant-optional).

## With a released image

With 0.4.0-beta.8 (SQL 0.3.19) or later, pull its image first; compose then builds only the small viewer image:

```sh
export MORLET_IMAGE=ghcr.io/merkhet-io/morletdb:<version>
docker pull "$MORLET_IMAGE"
docker compose up -d                # no --build: the database image is already there
```

Synthetic data and demo credentials, for trying Studio only.
