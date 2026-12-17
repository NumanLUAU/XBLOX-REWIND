/*
    written by: @corescripts
*/

// Direct Win32 calls for things the launcher used to do by starting reg.exe, taskkill and
// powershell. Child processes like those are what behaviour scanners flag on an unsigned exe.

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// >> registry

fn reg_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let sub = wide(subkey);
    let val = wide(value);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut size: u32 = 0;
    // an empty value name means the key's default value
    let name = if value.is_empty() { std::ptr::null() } else { val.as_ptr() };
    unsafe {
        if RegGetValueW(root, sub.as_ptr(), name, flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2 + 1];
        let mut size2 = (buf.len() * 2) as u32;
        if RegGetValueW(root, sub.as_ptr(), name, flags, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size2) != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }
}

pub fn reg_string_hkcu(subkey: &str, value: &str) -> Option<String> {
    reg_string(HKEY_CURRENT_USER, subkey, value)
}

pub fn reg_string_hkcr(subkey: &str, value: &str) -> Option<String> {
    reg_string(HKEY_CLASSES_ROOT, subkey, value)
}

// >> processes

pub fn terminate(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

// >> file dialog

/// The system open-file dialog. `filter` is "Label|*.a;*.b|Label2|*.*".
pub fn open_file_dialog(title: &str, filter: &str) -> Option<String> {
    let mut filter_w: Vec<u16> = filter.split('|').flat_map(|p| p.encode_utf16().chain(std::iter::once(0))).collect();
    filter_w.push(0);
    let title_w = wide(title);
    let mut file = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = title_w.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let end = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    Some(String::from_utf16_lossy(&file[..end]))
}

// >> end << //
