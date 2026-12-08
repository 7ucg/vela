// Reference — the Android shell. Owns a SurfaceView and hands its Surface to Rust.
// Put the cross-compiled libwgpu_mobile.so in app/src/main/jniLibs/arm64-v8a/.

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

    // implemented in Rust (see ../../src/android.rs)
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
