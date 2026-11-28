# The OPC UA test machine, the MorletDB OPC UA collector and the bridge's registration helper (examples/edge).
# Build context: the repository root.
FROM python:3.12.12-slim
RUN pip install --no-cache-dir asyncua==1.1.5 numpy==2.2.6 "psycopg[binary]==3.2.10" && useradd --create-home edge
COPY examples/collectors/opcua/server.py examples/collectors/opcua/collector.py examples/collectors/opcua/signal_model.py \
     examples/collectors/opcua/context_rows.py /opt/morlet/opcua/
COPY tools/bridge/morlet_bridge.py tools/bridge/cli.py tools/bridge/schema.sql /opt/morlet/bridge/
COPY examples/edge/follow.py /opt/morlet/
USER edge
