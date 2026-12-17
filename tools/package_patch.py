import argparse
import subprocess
from pathlib import Path, PurePosixPath
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]


def git(*args):
    return subprocess.check_output(['git', '-C', str(ROOT), *args])


def package(base, output):
    # No renames: an archive overlay cannot express removal of an existing path.
    changes = git('diff', '--name-status', '-z', '--no-renames', base, 'HEAD', '--').split(b'\0')
    if changes[-1:] == [b'']:
        changes.pop()
    if len(changes) % 2 or not changes:
        raise ValueError('no complete changes to package')
    members = {}
    for status, raw_path in zip(changes[::2], changes[1::2]):
        if status not in (b'A', b'M'):
            raise ValueError(f'overlay archive cannot represent {status!r}: {raw_path!r}')
        name = raw_path.decode('utf-8')
        path = PurePosixPath(name)
        if path.is_absolute() or '..' in path.parts or '\\' in name or name in members:
            raise ValueError(f'invalid archive member: {name!r}')
        mode = git('ls-tree', 'HEAD', '--', name).split(b' ', 1)[0]
        if mode not in (b'100644', b'100755'):
            raise ValueError(f'not a regular tracked file: {name}')
        members[name] = git('show', 'HEAD:' + name)
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_name(output.name + '.tmp')
    try:
        with ZipFile(temporary, 'w', ZIP_DEFLATED, compresslevel=9) as archive:
            for name, data in sorted(members.items()):
                archive.writestr(name, data)
        with ZipFile(temporary) as archive:
            if archive.testzip() is not None or sorted(archive.namelist()) != sorted(members):
                raise ValueError('archive integrity or manifest check failed')
            for name, data in members.items():
                if archive.read(name) != data:
                    raise ValueError(f'archive bytes differ for {name}')
        temporary.replace(output)
    finally:
        temporary.unlink(missing_ok=True)
    print(f'{output}: {len(members)} verified changed files')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Package verified changed tracked files.')
    parser.add_argument('--base', required=True)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    package(args.base, args.output.resolve())
