#!/bin/sh
set -eu
# Build the independently executed GPL receiver from an unchanged pinned source.
mirroleap_uxplay_revision=df67c212a433cf6dda3676dd40c097900d24e645
mirroleap_uxplay_sha256=168de53ed688f87c4022d79357ce91f9608ad5c53236bff95134d19b88efeb3f
mirroleap_uxplay_root=build/ios-receiver
mkdir -p "$mirroleap_uxplay_root/source" "$mirroleap_uxplay_root/upstream"
curl -fL --retry 3 "https://codeload.github.com/FDH2/UxPlay/tar.gz/$mirroleap_uxplay_revision" \
  -o "$mirroleap_uxplay_root/source/UxPlay-1.73.7.tar.gz"
echo "$mirroleap_uxplay_sha256  $mirroleap_uxplay_root/source/UxPlay-1.73.7.tar.gz" | sha256sum -c -
tar -xzf "$mirroleap_uxplay_root/source/UxPlay-1.73.7.tar.gz" --strip-components=1 -C "$mirroleap_uxplay_root/upstream"
cmake -S "$mirroleap_uxplay_root/upstream" -B "$mirroleap_uxplay_root/cmake" \
  -DCMAKE_BUILD_TYPE=Release -DNO_MARCH_NATIVE=ON
cmake --build "$mirroleap_uxplay_root/cmake" --parallel 4
install -m 755 "$mirroleap_uxplay_root/cmake/uxplay" "$mirroleap_uxplay_root/uxplay"
cp "$mirroleap_uxplay_root/upstream/LICENSE" "$mirroleap_uxplay_root/source/LICENSE"
cp scripts/build-ios-uxplay.sh "$mirroleap_uxplay_root/source/build-ios-uxplay.sh"
"$mirroleap_uxplay_root/uxplay" -v
