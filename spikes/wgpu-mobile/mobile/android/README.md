# Vela spike — Android shell

A minimal Android app that creates a `SurfaceView` and hands its `Surface` to
the Rust renderer (`libwgpu_mobile.so`), which draws one frame of the quad via
wgpu. The native entry points live in `../../src/android.rs`; the Kotlin shell
is `app/src/main/kotlin/dev/vela/spike/MainActivity.kt`.

## Prerequisites

- Android SDK (platform 34, build-tools) + a JDK 17
- The Android NDK (28.2.x) and the `aarch64-linux-android` Rust target, with the
  linker configured in `../../.cargo/config.toml` (machine-specific, gitignored)
- A device with **USB debugging** enabled, or Android Studio

## Build

1. Cross-compile the renderer to arm64 (produces `target/aarch64-linux-android/release/libwgpu_mobile.so`):

   ```
   cd ../.. && cargo build --target aarch64-linux-android --release --lib
   ```

2. Build the APK (the `copyNativeLib` task copies the `.so` into
   `app/src/main/jniLibs/arm64-v8a/` first):

   ```
   gradle assembleDebug          # or ./gradlew once the wrapper jar exists
   ```

   The wrapper jar isn't committed; run `gradle wrapper` once, or open the
   project in Android Studio, to generate `gradlew` + the jar.

3. Install + run on the connected device:

   ```
   adb install -r app/build/outputs/apk/debug/app-debug.apk
   adb shell am start -n dev.vela.spike/.MainActivity
   ```

## Status

Headless-verified: the arm64 `.so` builds and exports
`Java_dev_vela_spike_MainActivity_nativeSurface{Created,Destroyed}`. The APK
build and on-device GPU run are **not** verified here — they need the Android
SDK/Gradle and a connected device with USB debugging.
