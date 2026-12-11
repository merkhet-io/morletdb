"""Fail closed when a successful simulator process emits incomplete output."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import check


class TraceGenerationTests(unittest.TestCase):
    def test_successful_process_must_produce_all_traces(self):
        for count in (0, 99, 100):
            with self.subTest(count=count), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                # Old output must not mask missing new traces.
                traces = root / 'traces'
                traces.mkdir()
                for i in range(100):
                    (traces / f'trace{i}.itf.json').write_text('{}')

                def simulator(*args, **kwargs):
                    if args[0] == 'run':
                        for i in range(count):
                            (traces / f'trace{i}.itf.json').write_text('{}')

                with patch.object(check, 'ROOT', root), patch.object(check, 'run', simulator), \
                        patch('sys.argv', ['check.py', '--traces-only']):
                    if count == 100:
                        check.main()
                    else:
                        with self.assertRaisesRegex(RuntimeError, f'found {count}'):
                            check.main()
