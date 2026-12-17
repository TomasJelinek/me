//! Hardware decoding for playback, when the machine has it: a Direct3D 11 device on the adapter
//! Windows picks by default (none is named here), which Media Foundation's own decoders use
//! through DXVA. Hardware transforms stay off, so the decoder is still Microsoft's; the vendor
//! code that loads is the adapter's user-mode display driver, which Direct3D needs, and only if
//! it passes the helper's image policy. Decoded pictures are read back and converted here as
//! software ones are.
use super::failure;
use std::io;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
            },
        },
        Media::MediaFoundation::{IMFDXGIBuffer, IMFDXGIDeviceManager, MFCreateDXGIDeviceManager},
    },
    core::Interface,
};

/// A Direct3D device shared with Media Foundation.
pub(super) struct Gpu {
    manager: IMFDXGIDeviceManager,
}

impl Gpu {
    /// A device for video decoding on the adapter Windows picks by default. Fails when there is
    /// none, its driver cannot load in this process or it cannot decode video.
    pub(super) fn open() -> io::Result<Self> {
        // SAFETY: valid output pointers; the device and manager are counted references this
        // scope owns, and the manager keeps its own reference to the device.
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                None,
            )
            .map_err(failure)?;
            let device = device.ok_or_else(no_device)?;
            // Media Foundation calls the device from its own threads.
            let _ = device
                .cast::<ID3D11Multithread>()
                .map_err(failure)?
                .SetMultithreadProtected(true);
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager).map_err(failure)?;
            let manager = manager.ok_or_else(no_device)?;
            manager.ResetDevice(&device, token).map_err(failure)?;
            Ok(Self { manager })
        }
    }

    pub(super) fn manager(&self) -> &IMFDXGIDeviceManager {
        &self.manager
    }
}

/// The height in rows of the texture behind a decoded picture. A two-plane picture read back
/// from it keeps the texture's layout: its chroma plane follows this many luma rows.
///
/// # Safety
/// `buffer` is live and used only on this thread.
pub(super) unsafe fn texture_rows(buffer: &IMFDXGIBuffer) -> Option<u32> {
    let mut texture: Option<ID3D11Texture2D> = None;
    let mut description = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a live buffer, an output pointer for the interface asked for and a description
    // the texture fills in.
    unsafe {
        buffer
            .GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())
            .ok()?;
        texture?.GetDesc(&raw mut description);
    }
    Some(description.Height)
}

fn no_device() -> io::Error {
    io::Error::other("No Direct3D device for video decoding")
}
