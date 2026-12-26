#!/usr/bin/env sh
set -eu

if [ "$#" -ne 5 ]; then
  echo "Usage: $0 <binary-path> <version> <arch-label> <deb-arch> <out-dir>" >&2
  exit 1
fi

BIN_PATH="$1"
VERSION="$2"
ARCH_LABEL="$3"
DEB_ARCH="$4"
OUT_DIR="$5"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$OUT_DIR"

# 1. Stage shared payload for the universal .run self-extracting installer
RUN_STAGE="$STAGE_DIR/run_payload"
mkdir -p \
  "$RUN_STAGE/icons/32x32" \
  "$RUN_STAGE/icons/64x64" \
  "$RUN_STAGE/icons/128x128" \
  "$RUN_STAGE/icons/256x256" \
  "$RUN_STAGE/icons/scalable"

cp "$BIN_PATH" "$RUN_STAGE/flint-ssh"
chmod 755 "$RUN_STAGE/flint-ssh"
cp "$SCRIPT_DIR/flint-ssh.desktop" "$RUN_STAGE/flint-ssh.desktop"
cp "$REPO_ROOT/icons/32x32.png" "$RUN_STAGE/icons/32x32/flint-ssh.png"
cp "$REPO_ROOT/icons/64x64.png" "$RUN_STAGE/icons/64x64/flint-ssh.png"
cp "$REPO_ROOT/icons/128x128.png" "$RUN_STAGE/icons/128x128/flint-ssh.png"
cp "$REPO_ROOT/icons/128x128@2x.png" "$RUN_STAGE/icons/256x256/flint-ssh.png"
cp "$REPO_ROOT/icons/app-icon.svg" "$RUN_STAGE/icons/scalable/flint-ssh.svg"
cp "$REPO_ROOT/LICENSE" "$RUN_STAGE/LICENSE"
cp "$REPO_ROOT/README.md" "$RUN_STAGE/README.md"
cp "$REPO_ROOT/README.zh-CN.md" "$RUN_STAGE/README.zh-CN.md"

PAYLOAD_TGZ="$STAGE_DIR/payload.tar.gz"
tar -C "$RUN_STAGE" -czf "$PAYLOAD_TGZ" .

OUT_RUN="$OUT_DIR/flint-ssh-linux-${ARCH_LABEL}-setup.run"
cat > "$OUT_RUN" <<'INSTALLER_EOF'
#!/usr/bin/env sh
set -eu

SILENT=0
AUTOSTART=0
WAIT_PID=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --silent)
      SILENT=1
      shift
      ;;
    --autostart)
      AUTOSTART=1
      shift
      ;;
    --pid)
      if [ "$#" -lt 2 ]; then
        echo "Missing argument for --pid" >&2
        exit 1
      fi
      WAIT_PID="$2"
      shift 2
      ;;
    --help|-h)
      echo "FlintSSH Installer"
      echo "Usage: $0 [--silent] [--autostart]"
      exit 0
      ;;
    *)
      shift
      ;;
  esac
done

TMP_EXTRACT="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_EXTRACT"
}
trap cleanup EXIT

ARCHIVE_LINE="$(awk '/^__ARCHIVE_BELOW__$/ {print NR + 1; exit 0}' "$0")"
if [ -z "$ARCHIVE_LINE" ]; then
  echo "Corrupt FlintSSH installer payload" >&2
  exit 1
fi
tail -n +"$ARCHIVE_LINE" "$0" | tar -xzf - -C "$TMP_EXTRACT"

if [ "$(id -u)" -eq 0 ]; then
  INSTALL_DIR="/opt/flint-ssh"
  BIN_DIR="/usr/local/bin"
  DESKTOP_DIR="/usr/share/applications"
  ICON_BASE="/usr/share/icons/hicolor"
else
  HOME_DIR="${HOME:-/tmp}"
  DATA_HOME="${XDG_DATA_HOME:-$HOME_DIR/.local/share}"
  INSTALL_DIR="$DATA_HOME/flint-ssh"
  BIN_DIR="$HOME_DIR/.local/bin"
  DESKTOP_DIR="$DATA_HOME/applications"
  ICON_BASE="$DATA_HOME/icons/hicolor"
fi

if [ -n "$WAIT_PID" ]; then
  I=0
  while [ "$I" -lt 50 ] && kill -0 "$WAIT_PID" 2>/dev/null; do
    I=$((I + 1))
    sleep 0.1
  done
fi

mkdir -p \
  "$INSTALL_DIR" \
  "$BIN_DIR" \
  "$DESKTOP_DIR" \
  "$ICON_BASE/32x32/apps" \
  "$ICON_BASE/64x64/apps" \
  "$ICON_BASE/128x128/apps" \
  "$ICON_BASE/256x256/apps" \
  "$ICON_BASE/scalable/apps"

cp "$TMP_EXTRACT/flint-ssh" "$INSTALL_DIR/flint-ssh.tmp"
chmod 755 "$INSTALL_DIR/flint-ssh.tmp"
mv -f "$INSTALL_DIR/flint-ssh.tmp" "$INSTALL_DIR/flint-ssh"
ln -sf "$INSTALL_DIR/flint-ssh" "$BIN_DIR/flint-ssh"

cp "$TMP_EXTRACT/LICENSE" "$INSTALL_DIR/LICENSE"
cp "$TMP_EXTRACT/README.md" "$INSTALL_DIR/README.md"
cp "$TMP_EXTRACT/README.zh-CN.md" "$INSTALL_DIR/README.zh-CN.md"

cp "$TMP_EXTRACT/icons/32x32/flint-ssh.png" "$ICON_BASE/32x32/apps/flint-ssh.png"
cp "$TMP_EXTRACT/icons/64x64/flint-ssh.png" "$ICON_BASE/64x64/apps/flint-ssh.png"
cp "$TMP_EXTRACT/icons/128x128/flint-ssh.png" "$ICON_BASE/128x128/apps/flint-ssh.png"
cp "$TMP_EXTRACT/icons/256x256/flint-ssh.png" "$ICON_BASE/256x256/apps/flint-ssh.png"
cp "$TMP_EXTRACT/icons/scalable/flint-ssh.svg" "$ICON_BASE/scalable/apps/flint-ssh.svg"

awk -v exec_line="Exec=$INSTALL_DIR/flint-ssh %U" '
  /^Exec=/ { print exec_line; next }
  { print }
' "$TMP_EXTRACT/flint-ssh.desktop" > "$DESKTOP_DIR/flint-ssh.desktop"
chmod 644 "$DESKTOP_DIR/flint-ssh.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$ICON_BASE" >/dev/null 2>&1 || true
fi

if [ "$SILENT" -eq 0 ]; then
  echo "FlintSSH installed successfully to $INSTALL_DIR/flint-ssh"
fi

if [ "$AUTOSTART" -eq 1 ]; then
  nohup "$INSTALL_DIR/flint-ssh" </dev/null >/dev/null 2>&1 &
fi

exit 0
__ARCHIVE_BELOW__
INSTALLER_EOF
cat "$PAYLOAD_TGZ" >> "$OUT_RUN"
chmod 755 "$OUT_RUN"

# 2. Build native .deb package for Debian / Ubuntu systems
DEB_ROOT="$STAGE_DIR/deb"
mkdir -p \
  "$DEB_ROOT/DEBIAN" \
  "$DEB_ROOT/usr/bin" \
  "$DEB_ROOT/usr/share/applications" \
  "$DEB_ROOT/usr/share/icons/hicolor/32x32/apps" \
  "$DEB_ROOT/usr/share/icons/hicolor/64x64/apps" \
  "$DEB_ROOT/usr/share/icons/hicolor/128x128/apps" \
  "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps" \
  "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps" \
  "$DEB_ROOT/usr/share/doc/flint-ssh"

cp "$BIN_PATH" "$DEB_ROOT/usr/bin/flint-ssh"
chmod 755 "$DEB_ROOT/usr/bin/flint-ssh"

awk '
  /^Exec=/ { print "Exec=/usr/bin/flint-ssh %U"; next }
  { print }
' "$SCRIPT_DIR/flint-ssh.desktop" > "$DEB_ROOT/usr/share/applications/flint-ssh.desktop"
chmod 644 "$DEB_ROOT/usr/share/applications/flint-ssh.desktop"

cp "$REPO_ROOT/icons/32x32.png" "$DEB_ROOT/usr/share/icons/hicolor/32x32/apps/flint-ssh.png"
cp "$REPO_ROOT/icons/64x64.png" "$DEB_ROOT/usr/share/icons/hicolor/64x64/apps/flint-ssh.png"
cp "$REPO_ROOT/icons/128x128.png" "$DEB_ROOT/usr/share/icons/hicolor/128x128/apps/flint-ssh.png"
cp "$REPO_ROOT/icons/128x128@2x.png" "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/flint-ssh.png"
cp "$REPO_ROOT/icons/app-icon.svg" "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps/flint-ssh.svg"
cp "$REPO_ROOT/LICENSE" "$DEB_ROOT/usr/share/doc/flint-ssh/copyright"
cp "$REPO_ROOT/README.md" "$DEB_ROOT/usr/share/doc/flint-ssh/README.md"
cp "$REPO_ROOT/README.zh-CN.md" "$DEB_ROOT/usr/share/doc/flint-ssh/README.zh-CN.md"
chmod 644 \
  "$DEB_ROOT/usr/share/icons/hicolor/"*/apps/* \
  "$DEB_ROOT/usr/share/doc/flint-ssh/"*

SHLIB_DIR="$STAGE_DIR/shlib"
mkdir -p "$SHLIB_DIR/debian"
cat > "$SHLIB_DIR/debian/control" <<'EOF'
Source: flint-ssh
Maintainer: FlintSSH <https://github.com/innboom/flint-ssh>

Package: flint-ssh
Architecture: any
EOF

DEB_DEPS=""
if command -v dpkg-shlibdeps >/dev/null 2>&1; then
  DEB_DEPS="$(
    cd "$SHLIB_DIR"
    dpkg-shlibdeps -O "$DEB_ROOT/usr/bin/flint-ssh" 2>/dev/null \
      | sed -n 's/^shlibs:Depends=//p'
  )"
fi

INSTALLED_KB="$(du -sk "$DEB_ROOT/usr" | awk '{print $1}')"

{
  echo "Package: flint-ssh"
  echo "Version: ${VERSION}"
  echo "Section: net"
  echo "Priority: optional"
  echo "Architecture: ${DEB_ARCH}"
  echo "Installed-Size: ${INSTALLED_KB}"
  if [ -n "$DEB_DEPS" ]; then
    echo "Depends: ${DEB_DEPS}"
  fi
  echo "Maintainer: FlintSSH <https://github.com/innboom/flint-ssh>"
  echo "Homepage: https://github.com/innboom/flint-ssh"
  echo "Description: Native pure-Rust & Slint SSH, SFTP, and AI operations desktop workbench"
} > "$DEB_ROOT/DEBIAN/control"

cat > "$DEB_ROOT/DEBIAN/postinst" <<'EOF'
#!/usr/bin/env sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
exit 0
EOF
chmod 755 "$DEB_ROOT/DEBIAN/postinst"

OUT_DEB="$OUT_DIR/flint-ssh-linux-${DEB_ARCH}.deb"
dpkg-deb --root-owner-group --build "$DEB_ROOT" "$OUT_DEB"
