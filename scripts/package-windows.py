"""Finish the portable zip and check both Windows downloads before signing."""

import shutil
import subprocess
import sys
from pathlib import Path
from zipfile import ZipFile

PLUGIN = Path('lightroom-plugin/ConrodBridge.lrplugin')
SOURCE = Path(__file__).resolve().parents[1] / PLUGIN


def check(package, paths, prefix=''):
    expected = {prefix + (PLUGIN / p.relative_to(SOURCE)).as_posix()
                for p in SOURCE.rglob('*') if p.is_file()}
    if prefix + PLUGIN.as_posix() + '/Info.lua' not in expected:
        raise SystemExit(f'Missing plug-in manifest in {SOURCE}')
    actual = {p for p in paths if p.startswith(prefix + 'lightroom-plugin/')}
    if actual != expected:
        raise SystemExit(f'{package}: missing {sorted(expected - actual)}, '
                         f'unexpected {sorted(actual - expected)}')


def check_setup(setup):
    listing = subprocess.check_output(
        [shutil.which('7z') or '7zz', 'l', '-ba', '-slt', '-sccUTF-8', setup],
        encoding='utf-8')
    check(setup, (line.removeprefix('Path = ').replace('\\', '/')
                  for line in listing.splitlines() if line.startswith('Path = ')))


def portable(zip_path):
    # The workflow has staged the executable and its resources in Conrod/.
    app = zip_path.parent / 'Conrod'
    shutil.copytree(SOURCE, app / PLUGIN)
    shutil.make_archive(str(zip_path.with_suffix('')), 'zip', app.parent, app.name)
    with ZipFile(zip_path) as archive:
        check(zip_path, (p.filename for p in archive.infolist() if not p.is_dir()), 'Conrod/')


if __name__ == '__main__':
    setup, zip_path = map(Path, sys.argv[1:])
    check_setup(setup)
    portable(zip_path)
