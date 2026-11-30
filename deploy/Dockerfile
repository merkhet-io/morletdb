# Patch versions are fixed; image tags are not content-addressed. Record digests
# in a release manifest before claiming bit-for-bit reproducible release builds.
# PostgreSQL 18 by default; the release also builds PG_MAJOR=17 PG_VERSION=17.12 (tag <version>-pg17) for existing
# PostgreSQL 17 data directories. PG_VERSION must belong to PG_MAJOR.
ARG PG_MAJOR=18
ARG PG_VERSION=18.7
FROM postgres:${PG_VERSION}-bookworm AS postgres
ARG PG_MAJOR
# The runtime image omits server headers; obtain matching-major development
# headers in this build-only stage. Apt inputs are intentionally documented.
RUN apt-get update && apt-get install -y --no-install-recommends postgresql-server-dev-${PG_MAJOR} && rm -rf /var/lib/apt/lists/*
FROM rust:1.99.0-bookworm AS builder
ARG PG_MAJOR
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-dev libssl-dev pkg-config && rm -rf /var/lib/apt/lists/*
COPY --from=postgres /usr/lib/postgresql/${PG_MAJOR} /usr/lib/postgresql/${PG_MAJOR}
COPY --from=postgres /usr/include/postgresql /usr/include/postgresql
COPY --from=postgres /usr/share/postgresql/${PG_MAJOR} /usr/share/postgresql/${PG_MAJOR}
RUN cargo install cargo-pgrx --version 0.19.3 --locked --debug
RUN cargo pgrx init --pg${PG_MAJOR} /usr/lib/postgresql/${PG_MAJOR}/bin/pg_config
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY .cargo .cargo
COPY crates crates
COPY extensions extensions
COPY testdata testdata
WORKDIR /src/extensions/pg_morlet
RUN cargo pgrx package --pg-config /usr/lib/postgresql/${PG_MAJOR}/bin/pg_config \
      --no-default-features --features pg${PG_MAJOR}

FROM postgres:${PG_VERSION}-bookworm
ARG PG_MAJOR
COPY --from=builder /src/target/release/pg_morlet-pg${PG_MAJOR}/usr/lib/postgresql/${PG_MAJOR}/lib/ /usr/lib/postgresql/${PG_MAJOR}/lib/
COPY --from=builder /src/target/release/pg_morlet-pg${PG_MAJOR}/usr/share/postgresql/${PG_MAJOR}/extension/ /usr/share/postgresql/${PG_MAJOR}/extension/

COPY LICENSE /usr/share/doc/morletdb/LICENSE
# Sizes shared_buffers to a container memory limit under 512 MB, then runs the stock entrypoint (#466).
COPY deploy/morlet-entrypoint.sh /usr/local/bin/morlet-entrypoint.sh
ENTRYPOINT ["morlet-entrypoint.sh"]
CMD ["postgres"]
