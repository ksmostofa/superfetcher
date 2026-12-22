#!/bin/sh
# Builds superfetcher-android.apk: the engine for each kind of phone, then the app around it.
# Needs the Android SDK and NDK and Java 17 or newer, as GitHub's machines have them. Gradle is fetched, and checked:
# newer ones than this no longer work with Android's own build plugin.
set -eux
cd "$(dirname "$0")/.."
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_NDK_LATEST_HOME}"
rustup update stable --no-self-update; rustup default stable
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --locked
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -P 26 build --release --locked
for p in arm64-v8a:aarch64-linux-android armeabi-v7a:armv7-linux-androideabi x86_64:x86_64-linux-android; do
  install -D "target/${p#*:}/release/superfetcher" "android/app/src/main/jniLibs/${p%:*}/libsuperfetcher.so"
done
if [ -n "${KEY:-}" ]; then
  KEYSTORE=$(mktemp); export KEYSTORE; echo "$KEY" | base64 -d > "$KEYSTORE"
fi
G=8.14.3; T=$(mktemp -d)
curl -fsSL -o "$T/g.zip" "https://services.gradle.org/distributions/gradle-$G-bin.zip"
echo "$(curl -fsSL "https://services.gradle.org/distributions/gradle-$G-bin.zip.sha256")  $T/g.zip" | sha256sum -c
unzip -q "$T/g.zip" -d "$T"
"$T/gradle-$G/bin/gradle" -p android --no-daemon assembleRelease
cp android/app/build/outputs/apk/release/app-release.apk superfetcher-android.apk
