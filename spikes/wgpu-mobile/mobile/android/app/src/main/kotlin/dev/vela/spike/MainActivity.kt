// The Android shell: owns a SurfaceView and hands its Surface to Rust, then
// drives a frame each VSync (Choreographer) and forwards touches — so the Vela
// program (scene.vl) animates and reacts on-device.
// The native lib (libwgpu_mobile.so) is cross-compiled by cargo and copied into
// jniLibs/arm64-v8a by the `copyNativeLib` Gradle task (see app/build.gradle).

package dev.vela.spike

import android.app.Activity
import android.os.Bundle
import android.view.Choreographer
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView

class MainActivity : Activity(), SurfaceHolder.Callback, Choreographer.FrameCallback {

    companion object {
        init { System.loadLibrary("wgpu_mobile") }
    }

    // implemented in Rust — src/android.rs in the wgpu-mobile crate
    private external fun nativeSurfaceCreated(surface: Surface)
    private external fun nativeSurfaceDestroyed()
    private external fun nativeFrame()
    private external fun nativeMouse(x: Int, y: Int, down: Int)

    private var running = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val view = SurfaceView(this)
        view.holder.addCallback(this)
        setContentView(view)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        // holder.surface is the native window wgpu will render into
        nativeSurfaceCreated(holder.surface)
        running = true
        Choreographer.getInstance().postFrameCallback(this)
    }

    override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, ht: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        running = false
        nativeSurfaceDestroyed()
    }

    // One render per VSync, re-posting itself until the surface goes away.
    override fun doFrame(frameTimeNanos: Long) {
        if (!running) return
        nativeFrame()
        Choreographer.getInstance().postFrameCallback(this)
    }

    override fun onTouchEvent(e: MotionEvent): Boolean {
        val down = e.actionMasked != MotionEvent.ACTION_UP &&
            e.actionMasked != MotionEvent.ACTION_CANCEL
        nativeMouse(e.x.toInt(), e.y.toInt(), if (down) 1 else 0)
        return true
    }
}
