//! The material of the floating assistant window.
//!
//! Translucency is a comfort feature only. The window asks Windows 11 for its own acrylic
//! backdrop (the system draws it, so moving and resizing stay smooth) and anything that fails
//! leaves a solid surface. Nothing here touches screen capture or display affinity.

#[cfg(windows)]
use std::ffi::c_void;

/// Windows draws no acrylic while "Transparency effects" is off (Settings > Personalization > Colors).
/// A missing value counts as on, which is the Windows default.
#[cfg(windows)]
fn transparency_enabled() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut data: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` and `size` are live locals and `size` is the byte length of `data`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut data).cast::<c_void>()),
            Some(&mut size),
        )
    };
    status.0 != 0 || data != 0
}

/// Applies the material and reports whether a translucent backdrop is now showing.
/// `dark` tells the system which tint to use, because the page cannot influence it.
#[cfg(windows)]
pub fn apply(window: &tauri::WebviewWindow, translucent: bool, dark: bool) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Controls::MARGINS;

    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    // With the system effect off the page would be translucent over nothing; report it so the page stays solid.
    let translucent = translucent && transparency_enabled();
    let tint = i32::from(dark);
    let backdrop: DWM_SYSTEMBACKDROP_TYPE = if translucent {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    // Extending the frame over the whole client area lets the backdrop show through the page.
    let edge = if translucent { -1 } else { 0 };
    let margins = MARGINS {
        cxLeftWidth: edge,
        cxRightWidth: edge,
        cyTopHeight: edge,
        cyBottomHeight: edge,
    };
    // SAFETY: every pointer refers to a live local of the size that is passed beside it.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&tint).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        // Windows 10 and early Windows 11 reject this attribute: the page then stays solid.
        let accepted = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&backdrop).cast::<c_void>(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok();
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        translucent && accepted
    }
}

#[cfg(not(windows))]
pub fn apply(_window: &tauri::WebviewWindow, _translucent: bool, _dark: bool) -> bool {
    false
}
