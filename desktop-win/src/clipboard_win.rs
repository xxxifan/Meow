use std::path::PathBuf;
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_V};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_HDROP_FORMAT: u32 = 15;

pub enum ClipboardPayload {
    Files(Vec<PathBuf>),
    ImagePng { file_name: String, bytes: Vec<u8> },
    Text(String),
    Empty,
}

/// 检测当前物理键盘是否同时按下 Ctrl+V（绕过 egui-winit 在非文本剪贴板时吞掉 Key::V 的限制）
pub fn is_ctrl_v_down() -> bool {
    unsafe {
        let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let v = (GetAsyncKeyState(VK_V.0 as i32) as u16 & 0x8000) != 0;
        ctrl && v
    }
}

/// 读取 Windows 全局剪贴板变化序号（无锁原子读取，极低开销）
pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

struct ClipboardGuard;
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// 读取 Windows 剪贴板中复制的文件/多媒体路径列表（CF_HDROP）
pub fn read_clipboard_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_FORMAT).is_err() {
            return files;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return files;
        }
        let _guard = ClipboardGuard;
        let Ok(handle) = GetClipboardData(CF_HDROP_FORMAT) else {
            return files;
        };
        if handle.0.is_null() {
            return files;
        }
        let hglobal = HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return files;
        }
        let hdrop = HDROP(ptr);
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let written = DragQueryFileW(hdrop, i, Some(&mut buf));
            if written > 0 {
                let s = String::from_utf16_lossy(&buf[..written as usize]);
                let p = PathBuf::from(s);
                if p.is_file() {
                    files.push(p);
                }
            }
        }
        let _ = GlobalUnlock(hglobal);
    }
    files
}

pub fn read_clipboard_text() -> Option<String> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_text().ok())
        .filter(|s| !s.is_empty())
}

/// 读取剪贴板中的位图/截图并编码为标准 PNG 字节流
pub fn read_clipboard_image_png() -> Option<(String, Vec<u8>)> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    if img.width == 0 || img.height == 0 {
        return None;
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, img.width as u32, img.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(img.bytes.as_ref()).ok()?;
    }

    let stamp = crate::app_state::now_ymdhms_compact();
    let file_name = format!("clipboard_{}.png", stamp);
    Some((file_name, out))
}

/// 用于「推送剪贴板」按钮：优先识别复制的文件 -> 纯文本 -> 截图/图片
pub fn read_clipboard_for_push() -> ClipboardPayload {
    let files = read_clipboard_files();
    if !files.is_empty() {
        return ClipboardPayload::Files(files);
    }
    if let Some(txt) = read_clipboard_text() {
        return ClipboardPayload::Text(txt);
    }
    if let Some((file_name, bytes)) = read_clipboard_image_png() {
        return ClipboardPayload::ImagePng { file_name, bytes };
    }
    ClipboardPayload::Empty
}
