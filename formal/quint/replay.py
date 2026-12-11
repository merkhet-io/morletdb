#!/usr/bin/env python3
"""Replay Quint's ITF traces against a disposable PostgreSQL collection.

Requires --dsn explicitly. Never skips if PostgreSQL or traces are unavailable.
The extension must already be installed in this test database.
"""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import struct
import time
import uuid

import psycopg
from psycopg import sql

PAYLOADS = {0: [0.0, 1.0], 1: [-0.0, 1.0]}
ERRORS = {'conflict': 'conflicting replay at chunk offset',
          'gap': 'chunk offset must equal the next sample offset'}


def decode(value):
    if isinstance(value, list):
        return [decode(v) for v in value]
    if not isinstance(value, dict):
        return value
    if '#bigint' in value:
        return int(value['#bigint'])
    if '#map' in value:
        return {decode(k): decode(v) for k, v in value['#map']}
    if '#set' in value:
        return [decode(v) for v in value['#set']]
    if '#tup' in value:
        return tuple(decode(v) for v in value['#tup'])
    return {k: decode(v) for k, v in value.items()}


def bits(samples):
    return b''.join(struct.pack('<d', x) for x in samples)


def require(condition, message):
    if not condition:
        raise AssertionError(message)


class Database:
    def __init__(self, dsn):
        self.dsn = dsn
        self.schema = 'quint_' + uuid.uuid4().hex
        self.collection = self.schema + '.recordings'
        self.observer = self.connect(autocommit=True)
        self.observer.execute(sql.SQL('CREATE SCHEMA {}').format(sql.Identifier(self.schema)))
        self.observer.execute('SELECT morlet_create_stream_collection(%s,%s)',
                              (self.schema, 'recordings'))

    def connect(self, autocommit=False):
        c = psycopg.connect(self.dsn, autocommit=autocommit,
                            options=r'-c statement_timeout=10000 -c default_transaction_isolation=read\ committed')
        return c

    def start(self, rid):
        self.observer.execute('SELECT morlet_start_recording(%s::regclass,%s,1000,\'x\',\'V\')',
                              (self.collection, rid))

    def append(self, c, rid, offset, payload):
        return c.execute('SELECT morlet_append_chunk(%s::regclass,%s,%s,%s::float8[])',
                         (self.collection, rid, offset * 2, PAYLOADS[payload])).fetchone()[0]

    def check(self, rid, state):
        end = self.observer.execute(sql.SQL('SELECT end_sample FROM {}.recordings WHERE recording_id=%s')
                                    .format(sql.Identifier(self.schema)), (rid,)).fetchone()[0]
        require(end == state['checkpoint'] * 2, f'{rid}: checkpoint {end} != {state}')
        rows = self.observer.execute(sql.SQL('''SELECT start_sample,sample_count,
            morlet_decode_chunk(encoded) FROM {}.recordings_chunks
            WHERE recording_id=%s ORDER BY start_sample''').format(sql.Identifier(self.schema)),
            (rid,)).fetchall()
        require(len(rows) == len(state['chunks']), f'{rid}: chunk count mismatch')
        for i, (start, count, samples) in enumerate(rows):
            require((start, count) == (i * 2, 2), f'{rid}: non-contiguous chunk')
            require(bits(samples) == bits(PAYLOADS[state['chunks'][i]]), f'{rid}: sample bits differ')
        if end:
            samples = self.observer.execute('''SELECT samples FROM morlet_read_interval(
                %s::regclass,%s,0,%s)''', (self.collection, rid, end)).fetchone()[0]
            expected = [x for p in state['chunks'] for x in PAYLOADS[p]]
            require(bits(samples) == bits(expected), f'{rid}: interval read differs')

    def replay(self, path, coverage):
        trace = json.loads(path.read_text())
        require(trace['#meta']['status'] == 'ok', f'{path}: trace was not successful')
        states = [decode(s['s']) for s in trace['states']]
        require(len(states) == 61 and states[0]['event'] == 'init', f'{path}: incomplete trace')
        rid = path.stem
        self.start(rid)
        clients = {w: self.connect() for w in (0, 1)}
        lost = set()
        try:
            for index, state in enumerate(states):
                event, actor = state['event'], state['actor']
                coverage[event] += 1
                if event == 'execute':
                    request = state['clients'][actor]
                    result = request['result']
                    coverage[result] += 1
                    if result in ERRORS:
                        try:
                            self.append(clients[actor], rid, request['offset'], request['payload'])
                        except psycopg.Error as error:
                            # PostgreSQL releases locks on abort. Keep INERROR until
                            # the model's rollback/crash action resets this client.
                            require(ERRORS[result] in str(error), f'{path}:{index}: wrong error: {error}')
                        else:
                            raise AssertionError(f'{path}:{index}: accepted {result}')
                    else:
                        end = self.append(clients[actor], rid, request['offset'], request['payload'])
                        require(end == len(state['staged']) * 2, f'{path}:{index}: wrong return value')
                        if actor in lost:
                            require(result == 'replay', 'lost acknowledgement retry was not a replay')
                            coverage['lost-ack-retry'] += 1
                            lost.remove(actor)
                elif event == 'commit':
                    clients[actor].commit()
                elif event == 'rollback':
                    clients[actor].rollback()
                elif event in ('crash', 'loseReply'):
                    clients[actor].close()
                    clients[actor] = self.connect()
                    if event == 'loseReply':
                        lost.add(actor)
                elif event not in ('init', 'request', 'acknowledge'):
                    raise AssertionError(f'unknown event {event}')
                self.check(rid, state)
        finally:
            for c in clients.values():
                c.close()

    def concurrent(self, release, offset, payload, expected):
        """Observe an actual blocked row-lock waiter before releasing the first writer."""
        rid = f'concurrent-{release}-{offset}-{payload}'
        self.start(rid)
        first, second = self.connect(), self.connect()
        try:
            require(self.append(first, rid, 0, 0) == 2, 'first append failed')
            with ThreadPoolExecutor(max_workers=1) as pool:
                future = pool.submit(self.append, second, rid, offset, payload)
                try:
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline:
                        blockers = self.observer.execute('SELECT pg_blocking_pids(%s)',
                                                          (second.info.backend_pid,)).fetchone()[0]
                        if first.info.backend_pid in blockers:
                            break
                        require(not future.done(), 'second append did not wait for the recording lock')
                        time.sleep(0.01)
                    else:
                        raise AssertionError('did not observe the recording lock wait')
                    getattr(first, release)()
                    if expected in ERRORS:
                        try:
                            future.result(timeout=10)
                        except psycopg.Error as error:
                            require(ERRORS[expected] in str(error), f'wrong waiter error: {error}')
                        else:
                            raise AssertionError(f'waiter accepted {expected}')
                        second.rollback()
                    else:
                        require(future.result(timeout=10) == expected, 'wrong waiter checkpoint')
                        second.commit()
                finally:
                    # Release the lock even if observation fails, before joining the worker.
                    first.rollback()
            chunks = ([0] if release == 'commit' else [])
            if isinstance(expected, int) and offset == len(chunks):
                chunks.append(payload)
            self.check(rid, {'checkpoint': len(chunks), 'chunks': chunks})
        finally:
            first.close()
            second.close()

    def failed_writer(self, result):
        """An aborted writer releases locks before the client sends ROLLBACK."""
        rid = 'failed-writer-' + result
        self.start(rid)
        first, second = self.connect(), self.connect()
        try:
            if result == 'conflict':
                self.append(second, rid, 0, 0)
                second.commit()
            offset = 0 if result == 'conflict' else 1
            try:
                self.append(first, rid, offset, 1)
            except psycopg.Error as error:
                require(ERRORS[result] in str(error), f'wrong failed-writer error: {error}')
            else:
                raise AssertionError(f'accepted {result}')
            require(first.info.transaction_status == psycopg.pq.TransactionStatus.INERROR,
                    'failed writer should await client cleanup')
            # No rollback or close of first: another writer must still make progress.
            next_offset = 1 if result == 'conflict' else 0
            require(self.append(second, rid, next_offset, 0) == (next_offset + 1) * 2,
                    'another writer could not advance after statement abort')
            second.commit()
            require(first.info.transaction_status == psycopg.pq.TransactionStatus.INERROR,
                    'interleaved writer unexpectedly reset the failed client')
            # As in the model, this client cannot execute again before cleanup.
            first.rollback()
            require(self.append(first, rid, next_offset, 0) == (next_offset + 1) * 2,
                    'retry after explicit cleanup failed')
            first.commit()
            self.check(rid, {'checkpoint': next_offset + 1, 'chunks': [0] * (next_offset + 1)})
        finally:
            first.close()
            second.close()

    def close(self):
        try:
            self.observer.execute(sql.SQL('DROP SCHEMA {} CASCADE').format(sql.Identifier(self.schema)))
        finally:
            self.observer.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--dsn', required=True, help='Disposable database with pg_morlet installed')
    parser.add_argument('--traces', type=Path, default=Path(__file__).parent / 'traces')
    args = parser.parse_args()
    paths = sorted(args.traces.glob('trace*.itf.json'))
    require(len(paths) == 100, f'expected 100 generated traces; found {len(paths)}')
    coverage = Counter()
    db = Database(args.dsn)
    try:
        for path in paths:
            db.replay(path, coverage)
        for event in ('request', 'execute', 'commit', 'rollback', 'crash', 'loseReply',
                      'acknowledge', 'new', 'replay', 'conflict', 'gap', 'lost-ack-retry'):
            require(coverage[event] > 0, f'missing trace coverage: {event}')
        lock_wait_cases = [
            ('commit', 0, 0, 2), ('commit', 0, 1, 'conflict'),
            ('commit', 1, 1, 4), ('rollback', 0, 1, 2),
            ('rollback', 1, 1, 'gap'),
        ]
        for case in lock_wait_cases:
            db.concurrent(*case)
        for result in ERRORS:
            db.failed_writer(result)
        print(json.dumps({
            'failed_writer_cases': len(ERRORS), 'traces': len(paths),
            'coverage': coverage, 'lock_wait_cases': len(lock_wait_cases),
        }, sort_keys=True))
    finally:
        db.close()


if __name__ == '__main__':
    main()
