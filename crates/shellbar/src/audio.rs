//! The system volume, through the Core Audio API: the default output device's master volume and
//! mute. COM must already be initialised on the calling thread (`Gfx::new` does that).
//!
//! The device is looked up again on every call, so switching between speakers and headphones is
//! picked up without listening for device notifications.

use windows::core::Result;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::volume_logic::Volume;

unsafe fn endpoint() -> Result<IAudioEndpointVolume> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
    device.Activate(CLSCTX_ALL, None)
}

/// The current volume, or `None` when there is no output device.
pub fn read() -> Option<Volume> {
    unsafe {
        let endpoint = endpoint().ok()?;
        Some(Volume {
            level: endpoint.GetMasterVolumeLevelScalar().ok()?,
            muted: endpoint.GetMute().ok()?.as_bool(),
        })
    }
}

/// Set the level (0..=1). Like the Windows slider, changing the level also unmutes.
pub fn set_level(level: f32) -> Result<()> {
    unsafe {
        let endpoint = endpoint()?;
        endpoint.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())?;
        endpoint.SetMute(false, std::ptr::null())
    }
}

pub fn set_muted(muted: bool) -> Result<()> {
    unsafe { endpoint()?.SetMute(muted, std::ptr::null()) }
}
