"""Small, throwaway macOS volume for native batch export fault tests."""
import errno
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
        self.device = self.mount.stat().st_dev

    def detach(self):
        if self.mount.is_mount():
            self.command('detach', self.mount)
        if self.mount.is_mount():
            raise RuntimeError('Test disk still mounted')
        self.mount.mkdir(exist_ok=True)

    def fill(self, *, exhaust=False):
        usage = shutil.disk_usage(self.mount)
        if (not self.mount.is_mount() or self.mount.stat().st_dev != self.device
                or self.device == self.root.stat().st_dev or usage.total > 100 * 1024**2):
            raise RuntimeError('Refusing to fill anything except the temporary 96 MiB disk')
        chunk = b'x' * (256 * 1024)
        with self.filler.open('xb', buffering=0) as file:
            if os.fstat(file.fileno()).st_dev != self.device:
                raise RuntimeError('Test disk changed before writing')
            for _ in range(usage.free // len(chunk) - 1):
                file.write(chunk)
            if exhaust:
                # A checkpoint needs only one allocation block. Stop on the
                # actual filesystem error, with a hard bound even on failure.
                block = bytes(os.fstatvfs(file.fileno()).f_frsize)
                try:
                    for _ in range(usage.total // len(block) + 1):
                        file.write(block)
                except OSError as error:
                    if error.errno != errno.ENOSPC:
                        raise
                else:
                    raise RuntimeError('Expected ENOSPC on the isolated checkpoint disk')
            os.fsync(file.fileno())
        print('TEST VOLUME FREE', shutil.disk_usage(self.mount).free, flush=True)

    def close(self):
        self.detach()
        self.mount.rmdir()
        self.image.unlink(missing_ok=True)
        self.root.rmdir()

    def __exit__(self, *_):
        self.close()
