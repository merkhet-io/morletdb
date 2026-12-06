# B10 defect log

Defects found while running B10 (PROTOCOL.md, question 4), in either system. Each entry has the system and
version, what happens, a minimal reproduction, and its status. MorletDB defects become MorletDB issues. TileDB
defects are filed upstream only after the owner reviews them.

## D1. TileDB-Vector-Search: the source build links the x86_64 TileDB core on Linux aarch64

- **System:** TileDB-Vector-Search 0.16.0 source distribution (PyPI), Linux aarch64 (Debian bookworm, Python 3.13).
- **What happens:** PyPI has no Linux aarch64 wheel, so `pip` builds from source. The superbuild downloads a
  prebuilt TileDB core, and `cmake/Modules/DownloadPrebuiltTileDB.cmake` (`detect_artifact_name`) maps every
  non-Windows, non-Apple system to `TILEDB_LINUX-X86_64`, whatever the processor. The link step then fails with
  `libtiledb.so.2.30: error adding symbols: file in wrong format`. TileDB publishes a `tiledb-linux-arm64-2.30.0`
  core, so only the selection is missing.
- **Two further build problems on the way:** with `scikit-build-core` ≥ 0.10 the build stops at once
  (`Use build.targets instead of cmake.targets`), because `pyproject.toml` sets `cmake.targets` without a
  `minimum-version`; and the test targets build by default (`BUILD_TESTS=ON`).
- **Reproduction:** in `python:3.13-bookworm` on arm64, with `scikit-build-core<0.10`, `cmake<4`, pybind11,
  setuptools-scm, numpy and `tiledb==0.36.1` installed: `pip wheel --no-build-isolation --no-deps
  tiledb-vector-search==0.16.0`.
- **Workaround used:** `TILEDB_PATH` pointing at TileDB's linux-arm64 2.30.0 release, and `BUILD_TESTS=OFF`.
- **Status:** found 2026-12-06 before any data was loaded. Not filed; awaiting the owner's review.
