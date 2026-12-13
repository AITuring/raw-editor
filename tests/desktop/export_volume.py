"""Small, throwaway macOS volume for native batch export fault tests."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


class ExportVolume:
    def __init__(self):
        self.root = Path(tempfile.mkdtemp(prefix='raw-export-disk-')).resolve()
        self.image = self.root / 'volume.dmg'
        self.mount = self.root / 'mount'
        self.filler = self.mount / 'reserved.bin'

    @staticmethod
    def command(*args):
        subprocess.run(['/usr/bin/hdiutil', *args], check=True, timeout=90)

    def __enter__(self):
        try:
            self.command('create', '-size', '96m', '-fs', 'HFS+', '-volname',
                         'ExportTest', self.image)
            self.attach()
            return self
        except BaseException:
            self.close()
            raise

    def attach(self):
        self.mount.mkdir(exist_ok=True)
        if any(self.mount.iterdir()):
            raise RuntimeError('Temporary mount path occupied')
        self.command('attach', '-nobrowse', '-noautoopen', '-mountpoint', self.mount, self.image)
        if not self.mount.is_mount() or self.root.stat().st_dev == self.mount.stat().st_dev:
            raise RuntimeError('Expected a private test disk')

    def detach(self):
        if self.mount.is_mount():
            self.command('detach', self.mount)
        if self.mount.is_mount():
            raise RuntimeError('Test disk still mounted')
        self.mount.mkdir(exist_ok=True)

    def fill(self):
        usage = shutil.disk_usage(self.mount)
        if not self.mount.is_mount() or usage.total > 100 * 1024**2:
            raise RuntimeError('Refusing to fill anything except the temporary 96 MiB disk')
        count = usage.free // (256 * 1024) - 1
        with self.filler.open('xb') as file:
            for _ in range(count):
                file.write(b'x' * (256 * 1024))
            file.flush()
            os.fsync(file.fileno())
        print('TEST VOLUME FREE', shutil.disk_usage(self.mount).free, flush=True)

    def close(self):
        self.detach()
        self.mount.rmdir()
        self.image.unlink(missing_ok=True)
        self.root.rmdir()

    def __exit__(self, *_):
        self.close()
