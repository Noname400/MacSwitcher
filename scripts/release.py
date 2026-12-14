"""Build distribution assets independently of the local app signing policy."""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def settings():
    identity = os.environ.get('DEVELOPER_ID', '')
    profile = os.environ.get('NOTARY_PROFILE', '')
    if not re.fullmatch(r'Developer ID Application: .+ \([A-Z0-9]{10}\)', identity):
        sys.exit('DEVELOPER_ID: expected full Developer ID Application certificate name')
    if not profile.strip() or profile.startswith('-'):
        sys.exit('NOTARY_PROFILE: expected notarytool keychain profile name')
    return identity, profile


def run(*args, capture=False):
    return subprocess.run(args, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def preflight(identity, profile):
    listing = run('security', 'find-identity', '-v', '-p', 'codesigning', capture=True)
    names = re.findall(r'^\s*\d+\) [0-9A-Fa-f]{40} "(.+)"$', listing, re.MULTILINE)
    if names.count(identity) != 1:
        sys.exit('DEVELOPER_ID: expected exactly one valid matching signing identity')
    run('xcrun', 'notarytool', 'history', '--keychain-profile', profile, capture=True)


def notarize(archive, target, profile):
    reply = json.loads(run('xcrun', 'notarytool', 'submit', archive,
                           '--keychain-profile', profile, '--wait', '--output-format', 'json',
                           capture=True))
    print('Notary submission:', reply.get('id'), reply.get('status'))
    if reply.get('status') != 'Accepted':
        sys.exit('Notarization not accepted')
    run('xcrun', 'stapler', 'staple', target)
    run('xcrun', 'stapler', 'validate', target)


def verify_signature(path, identity):
    team = identity[-11:-1]
    requirement = ('anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists '
                   'and certificate leaf[field.1.2.840.113635.100.6.1.13] exists '
                   f'and certificate leaf[subject.OU] = "{team}"')
    run('codesign', '--verify', '--strict', '--all-architectures', '-R', requirement, path)


def verify_app(app, identity):
    verify_signature(app, identity)
    binary = app / 'Contents/MacOS/MacSwitcher'
    run('xcrun', 'lipo', binary, '-verify_arch', 'arm64', 'x86_64')
    run(binary, '--version')
    run(binary, '--check-resources')


def verify_copy(folder, identity):
    app = folder / 'MacSwitcher.app'
    verify_app(app, identity)
    run('xcrun', 'stapler', 'validate', app)
    run('spctl', '--assess', '--type', 'execute', '--verbose', app)


def package(stage, version, identity, profile):
    app = stage / 'MacSwitcher.app'
    out = stage / 'assets'
    out.mkdir()
    zipfile = out / f'MacSwitcher-{version}.zip'
    dmg = out / f'MacSwitcher-{version}.dmg'
    run('codesign', '--force', '--timestamp', '--options', 'runtime', '--sign', identity, app)
    verify_app(app, identity)
    submission = stage / 'submit.zip'
    run('ditto', '-c', '-k', '--keepParent', app, submission)
    notarize(submission, app, profile)
    # ZIP files cannot be stapled. Rebuild from the ticketed bundle.
    run('ditto', '-c', '-k', '--keepParent', app, zipfile)
    run('ditto', '-xk', zipfile, stage / 'unpack')
    verify_copy(stage / 'unpack', identity)

    image = stage / 'image'
    image.mkdir()
    run('ditto', app, image / app.name)
    (image / 'Applications').symlink_to('/Applications')
    run('hdiutil', 'create', '-srcfolder', image, '-volname', 'MacSwitcher', '-format', 'UDZO', dmg)
    run('codesign', '--timestamp', '--sign', identity, dmg)
    verify_signature(dmg, identity)
    notarize(dmg, dmg, profile)
    verify_signature(dmg, identity)
    run('hdiutil', 'verify', dmg)
    run('spctl', '--assess', '--type', 'open', '--context', 'context:primary-signature', dmg)
    mount = stage / 'mount'
    mount.mkdir()
    run('hdiutil', 'attach', '-readonly', '-nobrowse', '-mountpoint', mount.absolute(), dmg)
    try:
        verify_copy(mount, identity)
    finally:
        run('hdiutil', 'detach', mount.absolute())
    return out


def build(stage, data):
    # Only request the Universal executable: `make app` has a local signing fallback.
    binary = stage / 'MacSwitcher'
    run('make', f'BUILD={stage}', binary)
    version = run(binary, '--version', capture=True).strip()
    match = re.fullmatch(r'MacSwitcher (\d+\.\d+\.\d+)', version)
    if not match:
        sys.exit('Unexpected MacSwitcher version')
    contents = stage / 'MacSwitcher.app/Contents'
    (contents / 'MacOS').mkdir(parents=True)
    (contents / 'Resources').mkdir()
    shutil.copy(binary, contents / 'MacOS/MacSwitcher')
    plist = contents / 'Info.plist'
    shutil.copy('Resources/Info.plist', plist)
    run('plutil', '-insert', 'CFBundleShortVersionString', '-string', match[1], plist)
    for resource in data:
        shutil.copy(resource, contents / 'Resources')
    return match[1]


def main(identity, profile, data):
    if run('git', 'status', '--porcelain', '--untracked-files=normal', capture=True):
        sys.exit('Release requires a clean working tree')
    destination = Path('build/release')
    if destination.exists() or destination.is_symlink():
        sys.exit('Move existing build/release aside first')
    preflight(identity, profile)
    destination.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir='build', prefix='.release-') as tmp:
        stage = Path(tmp).absolute().relative_to(Path.cwd())
        version = build(stage, data)
        assets = package(stage, version, identity, profile)
        checksums = run('shasum', '-a', '256', *sorted(assets.iterdir()), capture=True)
        checksums = checksums.replace(f'{assets}/', '')
        (assets / 'SHA256SUMS').write_text(checksums)
        assets.rename(destination)
        print(destination, checksums, sep='\n')


if __name__ == '__main__':
    main(*settings(), sys.argv[1:])
