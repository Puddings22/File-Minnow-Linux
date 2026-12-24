#!/usr/bin/env bash
# Runs inside an ephemeral distro container, never on the user's host.
set -euo pipefail
if [[ ! -f /.dockerenv || "${MINNOW_PACKAGE_TEST:-}" != 1 ]]; then
  echo 'Refusing host installation: use a disposable test container.' >&2
  exit 2
fi
base_package=$1
upgrade_package=$2
export DEBIAN_FRONTEND=noninteractive
# Minimal Ubuntu containers strip /usr/share/doc by policy. Restore normal
# desktop installation behavior so the package's included notices are checked.
for dpkg_policy in /etc/dpkg/dpkg.cfg.d/*; do
  sed -i '\@path-exclude=/usr/share/doc/@d' "$dpkg_policy"
done
apt-get update
apt-get install -y --no-install-recommends "$base_package"
test "$(stat -c '%a' /usr/bin/file-minnow)" = 755
test -f /usr/share/applications/org.fileminnow.FileMinnow.desktop
test -f /usr/share/icons/hicolor/scalable/apps/file-minnow.svg
test -f /usr/share/nemo/actions/file-minnow-search-here.nemo_action
test -f /usr/share/kio/servicemenus/file-minnow-search-here.desktop
test -f /usr/share/doc/file-minnow/licenses/dependencies.json
test ! -e /etc/systemd/user/default.target.wants/file-minnow.service
test ! -e /root/.config/autostart/file-minnow.desktop
mkdir -p /tmp/minnow-files
printf 'fixture\n' > /tmp/minnow-files/invoice.pdf
file-minnow --data-dir /tmp/minnow-cache index --root /tmp/minnow-files
test "$(file-minnow --data-dir /tmp/minnow-cache search ext:pdf)" = /tmp/minnow-files/invoice.pdf
settings_before=$(sha256sum /tmp/minnow-cache/settings.json)
dpkg -i "$upgrade_package"
test "$(sha256sum /tmp/minnow-cache/settings.json)" = "$settings_before"
# Desktop search: GNOME Shell provider, KRunner plugin, D-Bus activation.
test -f /usr/share/gnome-shell/search-providers/org.fileminnow.FileMinnow.search-provider.ini
test -f /usr/share/krunner/dbusplugins/file-minnow.desktop
grep -q '^Exec=/usr/bin/file-minnow search-provider$' /usr/share/dbus-1/services/org.fileminnow.FileMinnow.SearchProvider.service
test "$(file-minnow --data-dir /tmp/minnow-cache search ext:pdf)" = /tmp/minnow-files/invoice.pdf

# The GUI's native libraries must be covered by the application package. These
# additional packages are the isolated test infrastructure and software renderer.
apt-get install -y --no-install-recommends xvfb xdotool xclip imagemagick dbus-x11 python3 python3-dbus python3-gi gir1.2-glib-2.0 gir1.2-gtk-3.0 python3-xlib libgl1-mesa-dri
python3 /tests/test_ui.py --binary /usr/bin/file-minnow --tray --output /tmp/minnow-ui-proof
cat /tmp/minnow-ui-proof/result.json
python3 /tests/test_search_provider.py --binary /usr/bin/file-minnow
python3 /tests/test_login.py --binary /usr/bin/file-minnow --output /tmp/minnow-login-proof
dpkg --remove file-minnow
test ! -e /usr/bin/file-minnow
test ! -e /usr/share/applications/org.fileminnow.FileMinnow.desktop
test "$(sha256sum /tmp/minnow-cache/settings.json)" = "$settings_before"
test -f /tmp/minnow-cache/index.bin
printf 'FILE_MINNOW_DEB_QA_PASS: install, upgrade, native UI, desktop search, remove, user data preserved\n'
