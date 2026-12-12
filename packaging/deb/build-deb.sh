#!/bin/bash
# Build the timewarp Debian/Ubuntu package (pure Python, Architecture: all) without root.
# Output: <repo>/packages/timewarp_<ver>-<rev>_all.deb (+ .sha256). Optional argument: output directory.
# Needs: bash, dpkg-deb (--root-owner-group), gzip, sha256sum, git.
# Deliberately packages only the 'timewarp' CLI; the Rust 'clockface' kiosk (clockface/) is NOT included.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
OUT=${1:-$ROOT/packages}
REV=${DEB_REVISION:-1}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/pyproject.toml" | head -n1)
[ -n "$VERSION" ] || { echo "cannot read version from pyproject.toml" >&2; exit 1; }
FULL="$VERSION-$REV"
DEB="$OUT/timewarp_${FULL}_all.deb"
# Reproducible: pin mtimes to the last commit time.
EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$ROOT" log -1 --format=%ct)}

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/pkg"
LIB="$PKG/usr/lib/python3/dist-packages"
DOC="$PKG/usr/share/doc/timewarp"
mkdir -p "$LIB" "$DOC" "$PKG/usr/bin" "$PKG/usr/share/man/man1" "$PKG/DEBIAN"

# Python package (sources only; byte-compiled on install by py3compile in postinst)
cp -r "$ROOT/src/timewarp" "$LIB/timewarp"
find "$LIB" -name __pycache__ -type d -prune -exec rm -rf {} +
find "$LIB" -name '*.pyc' -delete

# Launcher
cat > "$PKG/usr/bin/timewarp" <<'EOF'
#!/usr/bin/python3
import sys

from timewarp.cli import main

if __name__ == "__main__":
    sys.exit(main())
EOF

# Docs
gzip -9n -c "$HERE/timewarp.1" > "$PKG/usr/share/man/man1/timewarp.1.gz"
gzip -9n -c "$ROOT/README.md" > "$DOC/README.md.gz"
cp "$HERE/copyright" "$DOC/copyright"
{
  echo "timewarp ($FULL) unstable; urgency=medium"
  echo
  echo "  * Debian/Ubuntu packaging of TimeWarp $VERSION for the IndianaDell ISO."
  echo
  echo " -- David L Norris <dave@webaugur.com>  $(date -u -d "@$EPOCH" '+%a, %d %b %Y %H:%M:%S +0000')"
} | gzip -9n > "$DOC/changelog.Debian.gz"

# Maintainer scripts
cat > "$PKG/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v py3compile >/dev/null 2>&1; then
    py3compile -p timewarp
fi
exit 0
EOF
cat > "$PKG/DEBIAN/prerm" <<'EOF'
#!/bin/sh
set -e
if command -v py3clean >/dev/null 2>&1; then
    py3clean -p timewarp
fi
exit 0
EOF

# Control
SIZE=$(du -sk --exclude=DEBIAN "$PKG" | cut -f1)
cat > "$PKG/DEBIAN/control" <<EOF
Package: timewarp
Version: $FULL
Architecture: all
Maintainer: David L Norris <dave@webaugur.com>
Section: utils
Priority: optional
Installed-Size: $SIZE
Depends: python3 (>= 3.11), python3-sgp4, python3-holidays, python3-rich, tzdata
Homepage: https://github.com/webaugur/TimeWarp
Description: local date calculators and sky almanac
 TimeWarp is a command-line toolbox: date and duration arithmetic (including
 negative spans), holidays, workdays, sun/moon/planet rise and set, eclipses,
 satellite passes from TLE files, JPL small-body lookups, and tropical and
 sidereal charts. Dates are ISO 8601 only; Swatch Internet Time is supported.
 .
 This package contains only the timewarp command. The clockface kiosk is not
 part of it.
EOF

# Normalise permissions and mtimes
find "$PKG" -type d -exec chmod 0755 {} +
find "$PKG" -type f -exec chmod 0644 {} +
chmod 0755 "$PKG/usr/bin/timewarp" "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/prerm"
find "$PKG" -exec touch -h -d "@$EPOCH" {} +

mkdir -p "$OUT"
dpkg-deb --root-owner-group -Zxz --build "$PKG" "$DEB" >/dev/null
( cd "$OUT" && sha256sum "$(basename "$DEB")" > "$(basename "$DEB").sha256" )
echo "Built $DEB"
cat "$DEB.sha256"
