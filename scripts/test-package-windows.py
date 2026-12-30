"""Run with Python, makensis and 7z (or 7zz) on PATH, from any directory."""

import runpy
import subprocess
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

package = runpy.run_path(str(Path(__file__).with_name('package-windows.py')))
source = package['SOURCE']


class Packages(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        app = self.root / 'Conrod'
        app.mkdir()
        (app / 'Conrod.exe').write_bytes(b'stub')

    def test_portable(self):
        path = self.root / 'portable.zip'
        package['portable'](path)
        with ZipFile(path) as archive:
            self.assertIn('Conrod/Conrod.exe', archive.namelist())
            self.assertEqual(archive.read('Conrod/lightroom-plugin/ConrodBridge.lrplugin/Info.lua'),
                             (source / 'Info.lua').read_bytes())
            self.assertFalse(any('\\' in p for p in archive.namelist()))

    def test_setup(self):
        setup = self.root / 'installer.exe'
        files = [f'File "/oname=lightroom-plugin\\{source.name}\\{p.relative_to(source)}" "{p}"'
                 for p in source.rglob('*') if p.is_file()]
        for payload in [files, files[:-1], [], files + ['File /oname=lightroom-plugin\\README.md Conrod/Conrod.exe']]:
            script = ['OutFile installer.exe', 'Section', 'SetOutPath $INSTDIR',
                      'File Conrod/Conrod.exe', *payload, 'SectionEnd']
            subprocess.run(['makensis', '-V1', '-'], input='\n'.join(script) + '\n',
                           text=True, check=True, cwd=self.root)
            if payload == files:
                package['check_setup'](setup)
            else:
                with self.assertRaises(SystemExit):
                    package['check_setup'](setup)


if __name__ == '__main__':
    unittest.main()
