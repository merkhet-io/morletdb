# The MorletDB metric bridge as a service (cli.py run): publishes metrics of new waveform windows and delivers them to
# every PostgreSQL and InfluxDB (1.x, 2.x, 3) sink. Build context: the repository root.
#   docker build -f tools/bridge/Dockerfile -t morlet-bridge .
FROM python:3.12.12-slim
RUN pip install --no-cache-dir "psycopg[binary]==3.2.10" && useradd --create-home bridge
COPY tools/bridge/morlet_bridge.py tools/bridge/cli.py tools/bridge/schema.sql /opt/morlet/bridge/
COPY tools/ingest/influx_lp.py tools/ingest/influx_source.py /opt/morlet/ingest/
USER bridge
ENTRYPOINT ["python", "-I", "/opt/morlet/bridge/cli.py"]
CMD ["run", "--interval", "10"]
