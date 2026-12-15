# B10 harness and client image (PROTOCOL.md, "Machine" and "Systems"). Build context: the repository root.
FROM rust:1.99.0-bookworm AS scorer
WORKDIR /src
# morlet-core inherits its package settings from the workspace root, so the workspace's manifests come along
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
COPY extensions/pg_morlet extensions/pg_morlet
COPY evaluation/tiledb_b10/scorer evaluation/tiledb_b10/scorer
RUN cd evaluation/tiledb_b10/scorer && cargo build --locked --release

FROM python:3.13-bookworm
COPY evaluation/tiledb_b10/docker/harness/vendor /opt/vendor
# TileDB-Vector-Search links the TileDB core it was built against (TileDB's linux-arm64 2.30.0 release)
RUN cp -a /opt/vendor/tiledb-core/lib/libtiledb.so* /usr/local/lib/ && ldconfig \
 && pip install --no-cache-dir numpy==2.3.5 tiledb==0.36.1 'psycopg[binary]==3.2.10' \
      /opt/vendor/morletdb-0.1.0b8-py3-none-manylinux_2_34_aarch64.whl \
      /opt/vendor/tiledb_vector_search-0.16.0-cp313-cp313-linux_aarch64.whl \
 && pip freeze > /opt/pip-freeze.txt
COPY --from=scorer /src/evaluation/tiledb_b10/scorer/target/release/libb10_scorer.so /opt/b10/libb10_scorer.so
WORKDIR /b10
