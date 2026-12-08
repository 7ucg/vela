# Spike C — wgpu into a native mobile view

**The question this spike answers:** can a Rust `wgpu` renderer draw into a surface
owned by a native iOS/Android view? This is Velora's mobile backend in miniature.

**The answer, in one idea:** the renderer never creates its own window. The native
shell owns the view/surface and hands wgpu a **raw surface handle**; wgpu renders
into it. The portable renderer (`../src/lib.rs`) is identical to desktop/web —
only this handoff differs per platform.

```
native view (UIView / SurfaceView)
      │ gives a raw handle (CAMetalLayer ptr / ANativeWindow ptr)
      ▼
Rust: instance.create_surface_unsafe(SurfaceTargetUnsafe::from_window(handle))
      ▼
wgpu renders every frame into that surface  ← same pipeline as offscreen
```

## What's proven where

| Part | Status here (Linux) |
|------|---------------------|
| Portable wgpu pipeline (shader, render pass, readback) | ✅ runs on the AMD GPU → `../quad.png` |
| wgpu dependency tree compiles for Android | ✅ `cargo build --lib --target aarch64-linux-android` (NDK) |
| Android native-surface handoff on a device | ⬜ needs a device/emulator — code below |
| iOS build + native-surface handoff | ⬜ needs macOS/Xcode — code below |

The surface-handoff code below is **reference, not compiled here** (it couples to
`raw-window-handle` and needs the device SDKs). Build it on the right machine.

---

## The Rust surface entry (add when building on-device)

Add `raw-window-handle = "0.6"` and, for a real swapchain surface instead of the
offscreen texture, create the surface from the handle the shell passes in:

```rust
// instance + adapter as in lib.rs, but with compatible_surface: Some(&surface)
let surface = unsafe {
    instance.create_surface_unsafe(
        wgpu::SurfaceTargetUnsafe::from_window(&handle).expect("raw handle")
    )
}.expect("create_surface");

surface.configure(&device, &wgpu::SurfaceConfiguration {
    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
    format: surface.get_capabilities(&adapter).formats[0],
    width, height,
    present_mode: wgpu::PresentMode::Fifo,
    alpha_mode: wgpu::CompositeAlphaMode::Auto,
    view_formats: vec![],
    desired_maximum_frame_latency: 2,
});

// per frame:
let frame = surface.get_current_texture().unwrap();
let view = frame.texture.create_view(&Default::default());
// ...same render pass as lib.rs, drawing into `view`...
frame.present();
```

`handle` must implement `HasWindowHandle + HasDisplayHandle`. On Android you build a
`RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(native_window_ptr))`; on iOS a
`RawWindowHandle::UiKit(...)` from the layer. See each platform folder.

---

## Android

1. Build the native lib (works on this Linux box, see `../.cargo/config.toml`):
   ```bash
   cargo build --release --lib --target aarch64-linux-android
   # → target/aarch64-linux-android/release/libwgpu_mobile.so
   ```
2. Drop the `.so` into `app/src/main/jniLibs/arm64-v8a/`.
3. A `SurfaceView` gives you an `ANativeWindow` via JNI; pass its pointer to Rust.
   See [`android/MainActivity.kt`](android/MainActivity.kt) and
   [`android/jni.rs`](android/jni.rs).

## iOS

1. On macOS: add target `aarch64-apple-ios`, build `--lib` (crate-type `staticlib`
   gives `libwgpu_mobile.a`).
2. Link the `.a` into an Xcode app; a `CAMetalLayer`-backed `UIView` is the surface.
   See [`ios/MetalView.swift`](ios/MetalView.swift).

## Honest verdict (to fill in after running on a device)

- [ ] Android: quad visible in a `SurfaceView` on a real device?
- [ ] iOS: quad visible in a `CAMetalLayer` `UIView`?

Until those boxes are ticked, Spike C is **half proven**: the renderer and the
Android build path are confirmed; the on-device surface handoff is not.
