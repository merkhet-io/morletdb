#!/usr/bin/env python3
"""Pinned finite-state check, fault controls, and reproducible replay traces."""
import argparse
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent
QUINT = ROOT / 'node_modules/.bin/quint'


def run(*args, violation=False):
    p = subprocess.run([str(QUINT), *map(str, args)], text=True, capture_output=True, cwd=ROOT, timeout=300)
    print(p.stdout, end='')
    print(p.stderr, end='')
    if violation:
        if p.returncode == 0 or 'Invariant q_inv is violated' not in p.stdout:
            raise RuntimeError('negative control did not produce the expected invariant violation')
    elif p.returncode:
        raise RuntimeError(f'Quint failed with exit {p.returncode}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--traces-only', action='store_true')
    args = parser.parse_args()
    model = ROOT / 'append.qnt'
    run('typecheck', model)
    if not args.traces_only:
        options = ['--backend=tlc', '--apalache-version=0.62.4', '--invariant=safety',
                   '--verbosity=3', '--tlc-config=' + str(ROOT / 'tlc.json')]
        run('verify', model, *options)
        source = model.read_text()
        mutants = {
            'checkpoint-drift': ('checkpoint: s.staged.length()', 'checkpoint: s.staged.length() + 1'),
            'early-publication': ('owner: if (Set("new", "replay").contains(result))',
                                  'chunks: staged, owner: if (Set("new", "replay").contains(result))'),
            'early-acknowledgement': ('clients: s.clients.set(w,\n      { phase: "waiting"',
                                      'acked: s.acked.union(Set((offset, payload))), clients: s.clients.set(w,\n      { phase: "waiting"'),
            'conflict-accepted': ('"replay" else "conflict"', '"replay" else "replay"'),
        }
        with tempfile.TemporaryDirectory(prefix='morlet-quint-mutants-') as tmp:
            for name, (old, new) in mutants.items():
                if source.count(old) != 1:
                    raise RuntimeError(f'{name}: mutation target drift')
                path = pathlib.Path(tmp) / 'append.qnt'
                path.write_text(source.replace(old, new))
                print(f'Negative control: {name}', flush=True)
                run('verify', path, *options, violation=True)
    traces = ROOT / 'traces'
    traces.mkdir(exist_ok=True)
    for path in traces.glob('trace*.itf.json'):
        path.unlink()
    run('run', model, '--backend=typescript', '--invariant=safety', '--seed=42',
        '--max-samples=100', '--max-steps=60', '--n-traces=100',
        '--out-itf=' + str(traces / 'trace.itf.json'))
    count = len(list(traces.glob('trace*.itf.json')))
    if count != 100:
        raise RuntimeError(f'expected 100 generated traces; found {count}')


if __name__ == '__main__':
    main()
