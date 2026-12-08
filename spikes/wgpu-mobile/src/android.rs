//! Android JNI surface handoff — the `extern "system"` entry points the Kotlin
//! shell (`mobile/android/MainActivity.kt`) calls. Compiled only for the Android
//! target (`#[cfg(target_os = "android")]` in lib.rs), because it needs the
//! `jni`/`ndk`/`raw-window-handle` deps and an `ANativeWindow`.
//!
//! Reactive on-device: a persistent VM + velora-gpu renderer live across frames
//! (in a thread-local — every JNI call here comes from the Android UI thread).
//! The Kotlin shell drives a frame each VSync via `Choreographer` and forwards
//! touches, so the bundled `scene.vl` animates and reacts — the phone mirror of
//! the desktop host and the web rAF loop, over the SAME engine + renderer.
//!
//! Host natives given to the program (as on the desktop host):
//!   `frame()` · `mouse()` (`{x,y,down}`, surface px) · `recall`/`remember`.

use jni::objects::JObject;
use jni::sys::{jint, jobject};
use jni::JNIEnv;
use ndk::native_window::NativeWindow;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Rc;
use velavm::{Value, Vm};
use velora_engine::{layout, Color};
use velora_gpu::WindowRenderer;

/// Background behind the scene (its own bg fill covers the scene area; this
/// shows in the margins). Matches scene.vl's `#12121a`.
const BG: Color = [18, 18, 26, 255];

type Mouse = Rc<Cell<(i64, i64, bool)>>;

/// Everything that must survive between frames. Field order is drop order:
/// `renderer` (and the surface it holds) drops before `_window`, whose
/// `ANativeWindow` the surface points into.
struct AppState {
    renderer: WindowRenderer,
    vm: Vm,
    frame: Rc<Cell<i64>>,
    mouse: Mouse,
    _window: NativeWindow,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

/// Register `recall`/`remember` on `vm`, backed by a store that outlives each
/// per-frame `vm.run()` — the program's cross-frame memory (as on the host).
fn register_state(vm: &mut Vm) {
    let store: Rc<RefCell<HashMap<String, Value>>> = Rc::new(RefCell::new(HashMap::new()));
    let r = store.clone();
    vm.register(
        "recall",
        Box::new(move |a: &[Value]| match a {
            [Value::Str(k), d] => Ok(r.borrow().get(k.as_str()).cloned().unwrap_or(d.clone())),
            _ => Err("recall(key, default): key must be a string".into()),
        }),
    );
    let w = store;
    vm.register(
        "remember",
        Box::new(move |a: &[Value]| match a {
            [Value::Str(k), v] => {
                w.borrow_mut().insert(k.to_string(), v.clone());
                Ok(v.clone())
            }
            _ => Err("remember(key, value): key must be a string".into()),
        }),
    );
}

/// Build the persistent state: the Vulkan surface + downlevel device (the
/// Android-specific handoff velora-gpu can't do with its safe path), the
/// velora-gpu renderer, and a VM with `scene.vl` compiled and the host natives
/// registered.
fn build_state(window: NativeWindow) -> AppState {
    let (w, h) = (window.width().max(1) as u32, window.height().max(1) as u32);

    // Vulkan only: the GL/EGL fallback wants an EGL display handle the Android
    // window handoff can't give. Adreno speaks Vulkan.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    // Build the target by hand: `from_window` leaves the display handle None, and
    // wgpu-core rejects (instance None, surface None) with MissingDisplayHandle.
    // `window` is owned by the returned AppState, so its ptr stays valid.
    let window_ptr = NonNull::new(window.ptr().as_ptr().cast()).unwrap();
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(window_ptr)),
        })
    }
    .expect("create_surface");

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: Some(&surface),
        ..Default::default()
    }))
    .expect("no suitable GPU adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        // Desktop-default limits exceed many mobile GPUs (e.g. Adreno); ask for
        // the downlevel set, bumped to the adapter's real max resolution.
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("no device");

    let renderer = WindowRenderer::from_parts(surface, &adapter, device, queue, w, h);

    // Compile scene.vl with the host natives declared, then register them.
    let src = include_str!("../scene.vl");
    let ast = vela_parser::parse(src).expect("parse scene.vl");
    let prog = vela_compiler::compile_with_natives(&ast, &["frame", "mouse", "recall", "remember"])
        .unwrap_or_else(|e| panic!("compile scene.vl: {}", e.msg));
    let mut vm = Vm::new(prog);
    vela_std::register_pure(&mut vm);

    let frame = Rc::new(Cell::new(0i64));
    let f = frame.clone();
    vm.register("frame", Box::new(move |_| Ok(Value::Int(f.get()))));

    let mouse: Mouse = Rc::new(Cell::new((0, 0, false)));
    let m = mouse.clone();
    vm.register(
        "mouse",
        Box::new(move |_| {
            let (x, y, down) = m.get();
            Ok(Value::map(vec![
                (Value::str("x"), Value::Int(x)),
                (Value::str("y"), Value::Int(y)),
                (Value::str("down"), Value::Bool(down)),
            ]))
        }),
    );
    register_state(&mut vm);

    AppState {
        renderer,
        vm,
        frame,
        mouse,
        _window: window,
    }
}

/// Run the program for the current frame and paint it. Bumps the frame counter,
/// re-runs `main()`, lays the scene out, and draws — one tick of the loop.
fn draw_frame(st: &mut AppState) {
    st.frame.set(st.frame.get().wrapping_add(1));
    let scene = match st.vm.run() {
        Ok(s) => s,
        Err(e) => {
            log::error!("scene.vl runtime error: {e}");
            return;
        }
    };
    let node = match vela_std::scene_to_node(&scene) {
        Ok(n) => n,
        Err(e) => {
            log::error!("scene.vl: {e}");
            return;
        }
    };
    st.renderer.draw(&layout(&node), BG);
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

/// `MainActivity.surfaceCreated` → build the persistent state and draw frame 0.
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
    let mut state = build_state(window);
    draw_frame(&mut state);
    STATE.with(|s| *s.borrow_mut() = Some(state));
}

/// `MainActivity`'s Choreographer callback → render one frame. Called each
/// VSync; a no-op if the surface is gone.
#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeFrame(_env: JNIEnv, _this: JObject) {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            draw_frame(st);
        }
    });
}

/// `MainActivity.onTouchEvent` → update the pointer state the `mouse()` native
/// reads. `down` is 0/1 (ACTION_UP vs DOWN/MOVE).
#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeMouse(
    _env: JNIEnv,
    _this: JObject,
    x: jint,
    y: jint,
    down: jint,
) {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref() {
            st.mouse.set((x as i64, y as i64, down != 0));
        }
    });
}

/// `MainActivity.surfaceDestroyed` → drop the renderer (and its surface) before
/// the `ANativeWindow` it points into goes away.
#[no_mangle]
pub extern "system" fn Java_dev_vela_spike_MainActivity_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _this: JObject,
) {
    STATE.with(|s| *s.borrow_mut() = None);
}
