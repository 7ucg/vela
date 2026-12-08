// Reference — the iOS shell. A UIView backed by a CAMetalLayer; the layer is the
// surface wgpu renders into. Build only on macOS/Xcode; link libwgpu_mobile.a
// (crate-type "staticlib", target aarch64-apple-ios).

import UIKit
import QuartzCore

// Rust FFI (declare the C symbol exported from the renderer lib).
// On the Rust side: #[no_mangle] pub extern "C" fn vela_spike_attach(layer: *mut c_void)
// which wraps the CAMetalLayer pointer in a RawWindowHandle::UiKit and creates the
// wgpu surface — then renders the same quad as lib.rs. See mobile/README.md.
@_silgen_name("vela_spike_attach")
func vela_spike_attach(_ layer: UnsafeMutableRawPointer)

final class MetalView: UIView {
    // Make the view's backing layer a CAMetalLayer.
    override class var layerClass: AnyClass { CAMetalLayer.self }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        let metalLayer = layer as! CAMetalLayer
        metalLayer.contentsScale = UIScreen.main.scale
        // Hand the layer pointer to Rust; wgpu takes it from here.
        vela_spike_attach(Unmanaged.passUnretained(metalLayer).toOpaque())
    }
}
