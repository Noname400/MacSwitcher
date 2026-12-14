import os
import subprocess
import unittest
from pathlib import Path
import sys
from unittest.mock import patch

sys.path.insert(0, 'scripts')
import release


class ReleaseTests(unittest.TestCase):
    def test_release_rejects_missing_or_local_settings_before_build(self):
        developer = 'Developer ID Application: Example (ABCDEFGHIJ)'
        for identity, profile, missing in [
            ('', 'example', 'DEVELOPER_ID'),
            ('-', 'example', 'DEVELOPER_ID'),
            ('Apple Development: Example', 'example', 'DEVELOPER_ID'),
            (developer, '', 'NOTARY_PROFILE'),
            (developer, '   ', 'NOTARY_PROFILE'),
        ]:
            with self.subTest(identity=identity, profile=profile):
                result = subprocess.run(['make', 'release'], capture_output=True, text=True,
                                        env={'PATH': os.environ['PATH'], 'DEVELOPER_ID': identity,
                                             'NOTARY_PROFILE': profile, 'SIGN_IDENTITY': '-'})
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(missing, result.stderr)
                self.assertEqual(result.stdout, '')


    @patch('builtins.print')
    def test_only_accepted_submission_can_be_stapled(self, _print):
        for reply in ['{}', '{"status":"Invalid"}', '{"status":"In Progress"}', 'not json']:
            with patch.object(subprocess, 'run') as run:
                run.return_value.stdout = reply
                with self.assertRaises((SystemExit, ValueError)):
                    release.notarize(Path('test.zip'), Path('test.app'), 'example')
                self.assertEqual(run.call_count, 1)
        with patch.object(subprocess, 'run') as run:
            run.return_value.stdout = '{"status":"Accepted"}'
            release.notarize(Path('test.zip'), Path('test.app'), 'example')
            commands = [call.args[0] for call in run.call_args_list]
            self.assertIn('--wait', commands[0])
            self.assertEqual([cmd[2] for cmd in commands], ['submit', 'staple', 'validate'])
            self.assertTrue(all(call.kwargs['check'] for call in run.call_args_list))


    @patch('builtins.print')
    @patch('subprocess.run')
    def test_distribution_checks_both_copies_before_output(self, run, _print):
        identity = 'Developer ID Application: Example (ABCDEFGHIJ)'
        run.return_value.stdout = '{"status":"Accepted"}'
        with patch.object(Path, 'mkdir'), patch.object(Path, 'symlink_to'):
            release.package(Path('stage'), '1.2.3', identity, 'example')
        commands = [call.args[0] for call in run.call_args_list]
        signs = [cmd for cmd in commands if '--sign' in cmd]
        self.assertEqual(len(signs), 2)
        self.assertIn('runtime', signs[0])
        for cmd in signs:
            self.assertIn('--timestamp', cmd)
            self.assertIn(identity, cmd)
        self.assertEqual([cmd[3].suffix for cmd in commands if 'submit' in cmd], ['.zip', '.dmg'])
        for folder in ['unpack', 'mount']:
            app = Path('stage') / folder / 'MacSwitcher.app'
            self.assertIn(('xcrun', 'stapler', 'validate', app), commands)
            self.assertTrue(any(cmd[0] == 'spctl' and cmd[-1] == app for cmd in commands))
        self.assertEqual(commands[-1][:2], ('hdiutil', 'detach'))


    @patch('subprocess.run')
    def test_unknown_or_ambiguous_identity_blocks_profile_and_build(self, run):
        identity = 'Developer ID Application: Example (ABCDEFGHIJ)'
        entry = f'  1) {"A" * 40} "{identity}"\n'
        for output in ['', entry * 2]:
            run.reset_mock()
            run.return_value.stdout = output
            with self.assertRaises(SystemExit):
                release.preflight(identity, 'example')
            self.assertEqual(run.call_count, 1)
        run.return_value.stdout = entry
        release.preflight(identity, 'example')
        self.assertIn('history', run.call_args.args[0])


    @patch('subprocess.run')
    def test_dirty_tree_stops_before_keychain(self, run):
        run.return_value.stdout = ' M README.md'
        with self.assertRaisesRegex(SystemExit, 'clean'):
            release.main('developer', 'profile', [])
        self.assertEqual(run.call_count, 1)
        self.assertEqual(run.call_args.args[0][:2], ('git', 'status'))


if __name__ == '__main__':
    unittest.main()
