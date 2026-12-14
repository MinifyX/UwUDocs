#!/usr/bin/env bash
# The mobile app for Android: the Rust library for each ABI into android/app/src/main/jniLibs,
# then Gradle around it (NativeActivity, ML Kit's scanner; android/).
#
#   apps/mobile/scripts/android.sh [debug|release] [abi…]
#
#   debug    app-debug.apk (app.uwudocs.dev, next to an installed UwUDocs), signed with the debug key
#   release  release APK, signed when UWUDOCS_ANDROID_KEYSTORE &c. are set, otherwise unsigned
#   abi      arm64-v8a (default), x86_64
#
# Needs ANDROID_HOME (or ~/Library/Android/sdk) with NDK 30 or newer (the prebuilt Skia needs its
# libc++), and a JDK 17+ (JAVA_HOME; Android Studio's jbr will do).
set -euo pipefail
cd "$(dirname "$0")/../../.."
kind="${1:-debug}"
shift || true
abis=("${@:-arm64-v8a}")
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export ANDROID_HOME="$sdk"
ndk="${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}"
if [ -z "${JAVA_HOME:-}" ] && [ -d "/Applications/Android Studio.app/Contents/jbr/Contents/Home" ]; then
    export JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"
fi
host="$(ls "$ndk/toolchains/llvm/prebuilt" | head -1)"
llvm="$ndk/toolchains/llvm/prebuilt/$host/bin"
api=29
jni=apps/mobile/android/app/src/main/jniLibs
rm -rf "$jni"

for abi in "${abis[@]}"; do
    case "$abi" in
        arm64-v8a) target=aarch64-linux-android ;;
        x86_64) target=x86_64-linux-android ;;
        *) echo "unknown ABI $abi" >&2; exit 2 ;;
    esac
    upper="$(echo "$target" | tr 'a-z-' 'A-Z_')"
    export "CC_${target//-/_}=$llvm/$target$api-clang"
    export "AR_${target//-/_}=$llvm/llvm-ar"
    export "CARGO_TARGET_${upper}_LINKER=$llvm/$target$api-clang"
    # Skia (prebuilt, through Slint's Android backend) needs libc++, from NDK 30 on
    # (__hash_memory); linked in statically, nothing extra goes into the APK.
    export "CARGO_TARGET_${upper}_RUSTFLAGS=-Clink-arg=-lc++_static -Clink-arg=-lc++abi"
    cargo build -p uwudocs-mobile --lib --release --locked --target "$target"
    mkdir -p "$jni/$abi"
    out="${CARGO_TARGET_DIR:-target}/$target/release/libuwudocs_mobile.so"
    "$llvm/llvm-strip" --strip-debug -o "$jni/$abi/libuwudocs_mobile.so" "$out"
done

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
export UWUDOCS_ANDROID_VERSION_NAME="${UWUDOCS_ANDROID_VERSION_NAME:-$version}"
cd apps/mobile/android
case "$kind" in
    debug) ./gradlew --quiet assembleDebug && ls app/build/outputs/apk/debug/*.apk ;;
    release) ./gradlew --quiet assembleRelease && ls app/build/outputs/apk/release/*.apk ;;
    *) echo "unknown kind $kind" >&2; exit 2 ;;
esac
