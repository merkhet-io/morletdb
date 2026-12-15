# B10 MorletDB server (PROTOCOL.md, "Systems"): the 0.4.0-beta.10 PostgreSQL 18 package with pinned pgvector.
FROM postgres:18.7
COPY postgresql-18-pg-morlet_0.4.0.beta.10-1_arm64.deb /tmp/
RUN apt-get update \
 && apt-get install -y --no-install-recommends postgresql-18-pgvector=0.8.7-2.pgdg13+1 /tmp/postgresql-18-pg-morlet_0.4.0.beta.10-1_arm64.deb \
 && rm -rf /var/lib/apt/lists/* /tmp/*.deb
