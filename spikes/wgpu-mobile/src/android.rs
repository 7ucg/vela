//! Android JNI surface handoff — the `extern "system"` entry points the Kotlin
//! shell (`mobile/android/MainActivity.kt`) calls. Compiled only for the Android
//! target (`#[cfg(target_os = "android")]` in lib.rs), because it needs the
//! `jni`/`ndk`/`raw-window-handle` deps and an `ANativeWindow`.
//!
//! The handoff: turn the Java `Surface` into an `ANativeWindow`, wrap it as a
//! raw window handle, create a wgpu surface from it (Vulkan + downlevel limits),
//! then render a Vela `.vl` program on-device: parse + compile + run the
//! bundled `scene.vl`, lay its scene out with the engine, and paint the draw
//! commands with `velora_gpu`'s instanced-quad pipeline — the SAME renderer as
//! desktop and web, so the phone can't drift from them.

use jni::objects::JObject;
use jni::sys::jobject;
use jni::JNIEnv;
use ndk::native_window::NativeWindow;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use std::ptr::NonNull;
use velavm::Vm;
use velora_engine::{layout, Color, DrawCmd};
use velora_gpu::WindowRenderer;

/// Background behind the scene (its own bg fill covers the scene area; this
/// shows in the margins). Matches scene.vl's `#12121a`.
const BG: Color = [18, 18, 26, 255];

/// Parse, compile and run the bundled `scene.vl`, then lay its scene out into
/// draw commands — the whole Vela front half, on the phone.
fn scene_cmds() -> Vec<DrawCmd> {
    let src = include_str!("../scene.vl");
    let ast = vela_parser::parse(src).expect("parse scene.vl");
    let prog =
        vela_compiler::compile(&ast).unwrap_or_else(|e| panic!("compile scene.vl: {}", e.msg));
    let mut vm = Vm::new(prog);
    // register_pure = the host-independent stdlib (hex_color/layout/…); no fs/
    // clock/http natives, which the phone shell doesn't need.
    vela_std::register_pure(&mut vm);
    let scene = vm.run().expect("run scene.vl");
    let node = vela_std::scene_to_node(&scene).expect("scene.vl main() must return a scene");
    layout(&node)
}

/// Route wgpu's `log` output and Rust panic messages to logcat (once). Without
/// this, a panic's message goes to stderr (dropped on Android) — only the
/// native backtrace survives, which hides *why* it aborted.
fn init_logging() {
    use std::sync::Once;
    static START: Once = Once::new();
    START.call_once(|| {
        android_logger::init_once(
            android_logger::Config::default().with_max_level(log::LevelFilter::Info),
        );
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    });
}

/// `MainActivity.surfaceCreated` → render one frame of the quad into the view.
///
/// # Safety
/// `surface` must be a valid `android.view.Surface` jobject from the JVM.
#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeSurfaceCreated(
    env: JNIEnv,
    _this: JObject,
    surface: jobject,
) {
    init_logging();
    let window = unsafe {
        NativeWindow::from_surface(env.get_native_interface(), surface as *mut _)
            .expect("ANativeWindow_fromSurface")
    };
    pollster::block_on(render_once(window));
}

async fn render_once(window: NativeWindow) {
    let (w, h) = (window.width().max(1) as u32, window.height().max(1) as u32);

    // Vulkan only: the GL/EGL fallback wants an EGL display handle the Android
    // window handoff can't give. Adreno speaks Vulkan.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    // Build the target by hand: `from_window` leaves the display handle None, and
    // wgpu-core rejects (instance None, surface None) with MissingDisplayHandle.
    // `window` outlives the single synchronous frame below, so its ptr stays valid.
    let window_ptr = NonNull::new(window.ptr().as_ptr().cast()).unwrap();
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(window_ptr)),
        })
    }
    .expect("create_surface");

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        })
        .await
        .expect("no suitable GPU adapter");
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            // Desktop-default limits exceed many mobile GPUs (e.g. Adreno); ask
            // for the downlevel set, bumped to the adapter's real max resolution.
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .expect("no device");

    // Hand the surface + downlevel device to velora-gpu, which picks the format,
    // configures, and builds its instanced-quad pipeline — the same one desktop
    // and web use. Then paint the .vl scene's draw commands.
    let mut renderer = WindowRenderer::from_parts(surface, &adapter, device, queue, w, h);
    renderer.draw(&scene_cmds(), BG);
}

/// `MainActivity.surfaceDestroyed`. The single-frame render owns nothing past
/// `present`, so there is nothing to tear down yet (a real render loop would
/// drop its surface + device here).
#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _this: JObject,
) {
}
