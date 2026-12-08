//! Android JNI surface handoff — the `extern "system"` entry points the Kotlin
//! shell (`mobile/android/MainActivity.kt`) calls. Compiled only for the Android
//! target (`#[cfg(target_os = "android")]` in lib.rs), because it needs the
//! `jni`/`ndk`/`raw-window-handle` deps and an `ANativeWindow`.
//!
//! The handoff: turn the Java `Surface` into an `ANativeWindow`, wrap it as a
//! raw window handle, create a wgpu surface from it, then render one frame of
//! the SAME quad as the offscreen path — reusing `crate::make_pipeline` and
//! `crate::CLEAR`, so on-device and offscreen can't drift.

use crate::{make_pipeline, CLEAR};
use jni::objects::JObject;
use jni::sys::jobject;
use jni::JNIEnv;
use ndk::native_window::NativeWindow;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use std::ptr::NonNull;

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

    let config = surface
        .get_default_config(&adapter, w, h)
        .expect("surface unsupported by adapter");
    surface.configure(&device, &config);

    let pipeline = make_pipeline(&device, config.format);

    let frame = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
        // transient (timeout / occluded / outdated / lost) — skip this frame
        _ => return,
    };
    let view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rp"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&pipeline);
        rp.draw(0..6, 0..1);
    }
    queue.submit(Some(encoder.finish()));
    queue.present(frame);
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
