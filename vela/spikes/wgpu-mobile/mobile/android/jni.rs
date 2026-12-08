// Reference — the Rust JNI entry points the Kotlin shell calls. NOT compiled by
// this spike (needs `jni`, `ndk`, `raw-window-handle` deps + the Android target).
// Add these deps and `mod jni;` to lib.rs when building the on-device app.
//
// This is the whole "wgpu into a native Android view" handoff in one function:
// turn the Java Surface into an ANativeWindow, wrap it as a raw window handle,
// and create a wgpu surface from it. From there, rendering is identical to the
// offscreen path in lib.rs — just draw into the swapchain view instead.

use jni::objects::JObject;
use jni::sys::jobject;
use jni::JNIEnv;
use ndk::native_window::NativeWindow;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, HasDisplayHandle, HasWindowHandle,
    RawDisplayHandle, RawWindowHandle,
};
use std::ptr::NonNull;

/// A thin wrapper so an ANativeWindow satisfies wgpu's surface-target traits.
struct AndroidWindow(NativeWindow);

impl HasWindowHandle for AndroidWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let ptr = NonNull::new(self.0.ptr().as_ptr().cast()).unwrap();
        let handle = RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(ptr));
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle) })
    }
}
impl HasDisplayHandle for AndroidWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        let handle = RawDisplayHandle::Android(AndroidDisplayHandle::new());
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(handle) })
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeSurfaceCreated(
    mut env: JNIEnv,
    _this: JObject,
    surface: jobject,
) {
    let window = unsafe {
        NativeWindow::from_surface(env.get_native_interface(), surface as *mut _)
            .expect("ANativeWindow_fromSurface")
    };
    let win = AndroidWindow(window);

    let instance = wgpu::Instance::default();
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::from_window(&win).unwrap())
    }
    .expect("create_surface");

    // adapter/device as in lib.rs but with compatible_surface: Some(&surface),
    // then surface.configure(...) and a render loop drawing the same quad.
    // (Left out here — see mobile/README.md for the per-frame surface code.)
    let _ = surface;
}

#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _this: JObject,
) {
    // drop the surface + stop the render loop
}
