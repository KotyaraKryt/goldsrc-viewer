#!/usr/bin/env bash
set -euo pipefail

binary=${1:?Укажите путь к goldsrc-viewer}
output=${2:?Укажите путь к файлу AppImage}
output=$(realpath -m "$output")
assets=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
appdir="$work/GoldSrcViewer.AppDir"

install -Dm755 "$binary" "$appdir/usr/bin/goldsrc-viewer"
install -Dm755 "$assets/AppRun" "$appdir/AppRun"
install -Dm644 "$assets/goldsrc-viewer.desktop" "$appdir/goldsrc-viewer.desktop"
install -Dm644 "$assets/goldsrc-viewer.svg" "$appdir/goldsrc-viewer.svg"
mkdir -p -- "$(dirname -- "$output")"

curl -fLsS --retry 3 https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage -o "$work/appimagetool"
curl -fLsS --retry 3 https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 -o "$work/runtime-x86_64"
(
    cd "$work"
    sha256sum -c <<'SUMS'
ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  appimagetool
2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  runtime-x86_64
SUMS
    chmod +x appimagetool
    ./appimagetool --appimage-extract > /dev/null
    ARCH=x86_64 ./squashfs-root/AppRun --runtime-file runtime-x86_64 --no-appstream "$appdir" "$output"
)
"$output" --appimage-extract-and-run --help
