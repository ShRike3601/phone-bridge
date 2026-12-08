//! Thumbnails from Windows' own thumbnail engine (Explorer's), for what the `image` crate can't
//! decode: videos, HEIC (when the Windows HEIF extension is installed), PDFs with a preview handler…
//! Raw COM through windows-sys: one interface method, so no extra crate.

use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};

use windows_sys::{
    core::{GUID, HRESULT},
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP},
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::Shell::SHCreateItemFromParsingName,
    },
};

const IID_ISHELLITEMIMAGEFACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);
const SIIGBF_BIGGERSIZEOK: i32 = 0x1;
const SIIGBF_THUMBNAILONLY: i32 = 0x8; // never fall back to the file-type icon

#[repr(C)]
struct FactoryVtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_image: unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut HBITMAP) -> HRESULT,
}

/// RGB pixels (width, height, data) of Windows' thumbnail for `path`, about `size` px; None if it has none.
pub fn rgb(path: &Path, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    // Canonical paths start with \\?\ , which the thumbnail engine fails on; plain C:\… works.
    let s = path.as_os_str().to_string_lossy();
    let plain = s.strip_prefix(r"\\?\").filter(|p| !p.starts_with("UNC")).unwrap_or(&s);
    let wide: Vec<u16> = std::ffi::OsStr::new(plain).encode_wide().chain(Some(0)).collect();
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32); // per thread; repeat calls are harmless
        let mut f: *mut c_void = null_mut();
        if SHCreateItemFromParsingName(wide.as_ptr(), null_mut(), &IID_ISHELLITEMIMAGEFACTORY, &mut f) < 0 || f.is_null() {
            return None;
        }
        let vt = &**(f as *mut *const FactoryVtbl);
        let mut hbm: HBITMAP = null_mut();
        let hr = (vt.get_image)(f, SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY, &mut hbm);
        (vt.release)(f);
        if hr < 0 || hbm.is_null() {
            return None;
        }
        let out = pixels(hbm);
        DeleteObject(hbm);
        out
    }
}

unsafe fn pixels(hbm: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut bm: BITMAP = std::mem::zeroed();
    if GetObjectW(hbm, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h, // top-down rows
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..std::mem::zeroed()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(null_mut());
    let lines = GetDIBits(dc, hbm, 0, h as u32, bgra.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    DeleteDC(dc);
    if lines == 0 {
        return None;
    }
    let rgb = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    Some((w as u32, h as u32, rgb))
}
