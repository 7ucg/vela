// The Android shell: owns a SurfaceView and hands its Surface to Rust.
// The native lib (libwgpu_mobile.so) is cross-compiled by cargo and copied into
// jniLibs/arm64-v8a by the `copyNativeLib` Gradle task (see app/build.gradle).

package dev.vela.spike

import android.app.Activity
import android.os.Bundle
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView

class MainActivity : Activity(), SurfaceHolder.Callback {

    companion object {
        init { System.loadLibrary("wgpu_mobile") }
    }

    // implemented in Rust — src/android.rs in the wgpu-mobile crate
    private external fun nativeSurfaceCreated(surface: Surface)
    private external fun nativeSurfaceDestroyed()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val view = SurfaceView(this)
        view.holder.addCallback(this)
        setContentView(view)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        // holder.surface is the native window wgpu will render into
        nativeSurfaceCreated(holder.surface)
    }

    override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, ht: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        nativeSurfaceDestroyed()
    }
}
