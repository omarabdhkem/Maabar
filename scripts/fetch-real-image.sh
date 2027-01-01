#!/bin/sh
# Fetch, verify and extract the real image pinned in scripts/real-images.lock.
#
# One source only: the archive named in the lock file. The checksum is the one the
# archive publishes for the package, and a mismatch stops here rather than producing
# a binary nobody can account for.
#
# Usage: scripts/fetch-real-image.sh [destination]   (default /tmp/busybox-arm64)
set -eu
root=$(dirname "$0")/..
lock="$root/scripts/real-images.lock"
out=${1:-/tmp/busybox-arm64}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

field() { sed -n "s/^$1 //p" "$lock"; }
archive=$(field archive)
packages=$(field packages)
filename=$(field filename)
want=$(field sha256)
member=$(field member)

printf 'fetching %s/%s\n' "$archive" "$packages"
curl -fsS --max-time 120 -o "$work/Packages.gz" "$archive/$packages"
printf 'fetching %s/%s\n' "$archive" "$filename"
curl -fsS --max-time 120 -o "$work/image.deb" "$archive/$filename"

got=$(sha256sum "$work/image.deb" | cut -d' ' -f1)
if [ "$got" != "$want" ]; then
    printf 'checksum mismatch: the archive gave %s, the lock says %s\n' "$got" "$want" >&2
    printf 'nothing was written. The archive and the lock disagree, which is a stop.\n' >&2
    exit 1
fi
printf 'checksum ok: %s\n' "$got"

python3 - "$work/image.deb" "$member" "$out" <<'PY'
import io, sys, tarfile, pathlib
deb, member, out = sys.argv[1], sys.argv[2], sys.argv[3]
data = pathlib.Path(deb).read_bytes()
if data[:8] != b'!<arch>\n':
    sys.exit('not an ar archive')
off, members = 8, {}
while off + 60 <= len(data):
    header = data[off:off + 60]
    name = header[0:16].decode().strip()
    size = int(header[48:58].decode().strip())
    members[name] = data[off + 60:off + 60 + size]
    off += 60 + size + (size % 2)
tar = tarfile.open(fileobj=io.BytesIO(members['data.tar.xz']))
pathlib.Path(out).write_bytes(tar.extractfile(tar.getmember(member)).read())
print('wrote', out, pathlib.Path(out).stat().st_size, 'bytes')
PY
