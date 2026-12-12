#!/bin/bash
# Build clockface Debian/Ubuntu packages (no root needed).
#   build-deb.sh [build|pack|all] [amd64|arm64|both]     (default: all both)
#
#   amd64  desktop build (eframe, X11/Wayland):  cargo build --release --locked
#   arm64  Pi KMS build for clock.local (Debian 13 trixie):
#          sdcard/cross-build.sh --kms  (trixie container, --no-default-features --features kms)
#
# Output: <repo>/packages/clockface_<ver>-<rev>_<arch>.deb and .deb.sha256
# Env: OUT_DIR (default <repo>/packages), DEB_REVISION (default 1).
# Needs: bash, cargo (amd64), docker or podman (arm64), dpkg-deb, readelf, gzip, sha256sum, git.
# The kiosk service, config and provisioning stay in sdcard/; this package ships only the binary and docs.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CF="$ROOT/clockface"
OUT_DIR="${OUT_DIR:-$ROOT/packages}"
REV="${DEB_REVISION:-1}"
VER="$(sed -n 's/^version = "\(.*\)"/\1/p' "$CF/Cargo.toml" | head -1)"
GIT_SHA="$(git -C "$ROOT" rev-parse HEAD)"
GIT_DATE="$(git -C "$ROOT" log -1 --format=%cD)"
SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct)"
export SOURCE_DATE_EPOCH

CMD="${1:-all}"
WHICH="${2:-both}"
case "$WHICH" in both) ARCHES="amd64 arm64" ;; amd64|arm64) ARCHES="$WHICH" ;; *) echo "bad arch: $WHICH" >&2; exit 2 ;; esac

bin_path() {
  case "$1" in
    amd64) echo "$CF/target/release/clockface" ;;
    arm64) echo "$ROOT/sdcard/out/clockface" ;;
  esac
}

do_build() {
  case "$1" in
    amd64)
      (cd "$CF" && cargo build --release --locked)
      strip --strip-unneeded "$(bin_path amd64)"
      ;;
    arm64)
      "$ROOT/sdcard/cross-build.sh" --kms
      ;;
  esac
}

# Map a NEEDED soname to a package name (Ubuntu 24.04+/26.04 and Debian 13 trixie).
dep_for_soname() {
  case "$1" in
    libasound.so.2) echo "libasound2t64 | libasound2" ;;
    libgcc_s.so.1) echo "libgcc-s1" ;;
    libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|librt.so.1|ld-linux-*.so.*) echo "libc6" ;;
    libxkbcommon.so.0) echo "libxkbcommon0" ;;
    libwayland-client.so.0) echo "libwayland-client0" ;;
    libX11.so.6) echo "libx11-6" ;;
    libxcb.so.1) echo "libxcb1" ;;
    libudev.so.1) echo "libudev1" ;;
    libinput.so.10) echo "libinput10" ;;
    libdrm.so.2) echo "libdrm2" ;;
    libgbm.so.1) echo "libgbm1" ;;
    libEGL.so.1) echo "libegl1" ;;
    libGLESv2.so.2) echo "libgles2" ;;
    *) echo "UNKNOWN:$1" ;;
  esac
}

do_pack() {
  local recs="timewarp"
  local arch="$1" bin ver_full deps libc_min soname d pkg stage doc kind
  bin="$(bin_path "$arch")"
  [[ -x "$bin" ]] || { echo "missing binary $bin (run: build-deb.sh build $arch)" >&2; exit 1; }
  case "$(readelf -h "$bin" | sed -n 's/^ *Machine: *//p')" in
    *X86-64*) [[ "$arch" == amd64 ]] || { echo "$bin is x86-64, not $arch" >&2; exit 1; } ;;
    *AArch64*) [[ "$arch" == arm64 ]] || { echo "$bin is AArch64, not $arch" >&2; exit 1; } ;;
  esac
  ver_full="${VER}-${REV}"
  deps=""
  for soname in $(readelf -d "$bin" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'); do
    d="$(dep_for_soname "$soname")"
    [[ "$d" == UNKNOWN:* ]] && { echo "no package mapping for NEEDED $soname; add it to dep_for_soname" >&2; exit 1; }
    case ", $deps, " in *", $d, "*) ;; *) deps="${deps:+$deps, }$d" ;; esac
  done
  libc_min="$(readelf -W --dyn-syms "$bin" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -1)"
  deps="${deps//libc6/libc6 (>= ${libc_min})}"
  # The kms build opens the display stack at run time (not in NEEDED).
  if [[ "$arch" == arm64 ]]; then
    deps="${deps}, libgbm1, libegl1, libgles2, libdrm2"
    kind="This arm64 build is the Raspberry Pi KMS kiosk: it draws straight to the display (DRM/KMS, no X11 or Wayland) and drives the WS281x SPI LED strip."
    feat="KMS kiosk build: --no-default-features --features kms"
  else
    kind="This amd64 build is the desktop build: it opens an X11 or Wayland window (fullscreen unless --windowed)."
    feat="desktop build: default features"
    # winit and glutin open these at run time (not in NEEDED).
    recs="timewarp, libegl1 | libgl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libwayland-client0, libwayland-egl1"
  fi

  pkg="$OUT_DIR/clockface_${ver_full}_${arch}.deb"
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  doc="$stage/usr/share/doc/clockface"
  mkdir -p "$stage/DEBIAN" "$stage/usr/bin" "$doc" "$stage/usr/share/man/man1" "$OUT_DIR"
  install -m 0755 "$bin" "$stage/usr/bin/clockface"
  install -m 0644 "$CF/clockface.example.toml" "$doc/clockface.example.toml"
  install -m 0644 "$CF/fonts/OFL.txt" "$doc/OFL.txt"
  gzip -9n -c "$CF/README.md" > "$doc/README.md.gz"
  gzip -9n -c "$HERE/clockface.1" > "$stage/usr/share/man/man1/clockface.1.gz"
  {
    echo "clockface (${ver_full}) unstable; urgency=medium"; echo
    echo "  * Packaged from webaugur/TimeWarp ${GIT_SHA} (${arch}, ${feat})."; echo
    echo " -- David L Norris <dave@webaugur.com>  ${GIT_DATE}"
  } | gzip -9n > "$doc/changelog.Debian.gz"
  {
    echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
    echo "Upstream-Name: clockface"
    echo "Source: https://github.com/webaugur/TimeWarp"; echo
    echo "Files: *"
    echo "Copyright: 2026 David L Norris"
    echo "License: MIT"; echo
    echo "Files: usr/share/doc/clockface/OFL.txt"
    echo "Comment: Embedded fonts are under the SIL Open Font License (see OFL.txt)."
    echo " Embedded sounds, scene plates and the dial artwork are credited in README.md.gz."
    echo "License: OFL-1.1"; echo
    echo "License: MIT"
    sed -n '3,$p' "$ROOT/LICENSE" | sed 's/^$/./; s/^/ /'
  } > "$doc/copyright"
  chmod 0644 "$doc"/*
  local isize; isize="$(du -sk "$stage/usr" | cut -f1)"
  cat > "$stage/DEBIAN/control" <<EOF
Package: clockface
Version: ${ver_full}
Architecture: ${arch}
Maintainer: David L Norris <dave@webaugur.com>
Section: utils
Priority: optional
Installed-Size: ${isize}
Depends: ${deps}
Recommends: ${recs}
Homepage: https://github.com/webaugur/TimeWarp
Description: Roman-numeral grandfather clock kiosk
 clockface is a full-screen Roman-numeral grandfather clock with a sun and
 sky dial, weather, brass gauges, chimes and a read-only JSON API.
 .
 ${kind}
 .
 Sounds and fonts are compiled in. It installs only the binary and docs; it
 does not install a service or write any configuration.
EOF
  find "$stage" -type d -exec chmod 0755 {} +
  find "$stage/usr/share" -type f -exec chmod 0644 {} +
  find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
  dpkg-deb --root-owner-group --build "$stage" "$pkg" >/dev/null
  (cd "$OUT_DIR" && sha256sum "$(basename "$pkg")" > "$(basename "$pkg").sha256")
  echo "wrote $pkg"
}

for a in $ARCHES; do
  if [[ "$CMD" == build || "$CMD" == all ]]; then do_build "$a"; fi
  if [[ "$CMD" == pack || "$CMD" == all ]]; then do_pack "$a"; fi
done
