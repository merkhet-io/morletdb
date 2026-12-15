# B10: TileDB beside MorletDB

- `PROTOCOL.md`: the frozen protocol and its deviations (D1–D6).
- `RESULTS.md`: what the run shows. `DEFECTS.md`: defects found in either system and where they were filed.
- `results/`: raw result files; `analyze.py` regenerates `results/summary.md` from them
  (`python3 analyze.py > results/summary.md`).
- `repro/`: minimal reproductions written after the run (not timed results).

## Rebuilding the images

`run_b10.sh` expects two images, `b10-morletdb:0.4.0-beta.10` (`docker/server`) and `b10-harness`
(`docker/harness`). Some of their build inputs aren't in git, because they are release artifacts or large builds:

- **`docker/server/`:** `postgresql-18-pg-morlet_0.4.0.beta.10-1_arm64.deb` and
  `morletdb-0.1.0b8-py3-none-manylinux_2_34_aarch64.whl`, from the GitHub release `v0.4.0-beta.10`. Check them
  against `docker/server/SHA256SUMS` (the release's checksums) before building.
- **`docker/harness/vendor/`:**
  - `tiledb-core/`: TileDB's `tiledb-linux-arm64-2.30.0` release, extracted;
  - `tiledb_vector_search-0.16.0-cp313-cp313-linux_aarch64.whl`: built from the PyPI source distribution with the
    workaround in DEFECTS.md D1 (`TILEDB_PATH` pointing at `tiledb-core`, `BUILD_TESTS=OFF`,
    `scikit-build-core<0.10`, `cmake<4`); its build log is `results/tvs-build.log`;
  - the same MorletDB wheel as above.

  `results/pip-freeze.txt` records the resulting Python environment (its `/opt/vendor` paths are these files
  inside the image).

The run used Docker on Apple silicon (linux/arm64). `results/run.log` records the harness image ID only; the server
image `b10-morletdb:0.4.0-beta.10` used by the run is `sha256:0211479b1c52d0c9137580f6c7a07c936860ee535cd2b22f6f6b1b14c2ff0ecf (created 2026-12-06T14:11:40.963917209Z)`, read from the local image after the run
(it was not rebuilt since).
