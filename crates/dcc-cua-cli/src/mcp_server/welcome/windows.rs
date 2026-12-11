use super::recognition::{ImageText, Line, normalize};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

pub(super) fn image_text(png: &[u8]) -> windows::core::Result<ImageText> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(png)?;
    let buffer = writer.DetachBuffer()?;
    stream.WriteAsync(&buffer)?.join()?;
    stream.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (width, height) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    let maximum = OcrEngine::MaxImageDimension()?;
    if width == 0 || height == 0 || width > maximum || height > maximum {
        return Err(windows::core::Error::from(
            windows::Win32::Foundation::E_INVALIDARG,
        ));
    }
    let bitmap = decoder
        .GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore)?
        .join()?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, 0f32, 0f32);
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            left = left.min(r.X);
            top = top.min(r.Y);
            right = right.max(r.X + r.Width);
            bottom = bottom.max(r.Y + r.Height);
        }
        if right > left && bottom > top {
            lines.push(Line {
                words: normalize(&line.Text()?.to_string_lossy()),
                x: f64::from((left + right) * 0.5),
                y: f64::from((top + bottom) * 0.5),
            });
        }
    }
    Ok(ImageText {
        width,
        height,
        lines,
    })
}

pub(super) fn application_name(pid: u32, hwnd: u64) -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut actual = 0;
    // Only read the process image for this already authorized window.
    if unsafe {
        GetWindowThreadProcessId(
            HWND(usize::try_from(hwnd).ok()? as *mut _),
            Some(&mut actual),
        )
    } == 0
        || actual != pid
    {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut path = vec![0u16; 32768];
    let mut size = path.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(path.as_mut_ptr()),
            &mut size,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    ok.ok()?;
    let path = String::from_utf16(&path[..size as usize]).ok()?;
    Some(
        std::path::Path::new(&path)
            .file_name()?
            .to_str()?
            .to_owned(),
    )
}

/// Hold one workflow slot on this Windows logon session. Existence of the
/// object, rather than thread ownership, spans the async observe/act/verify loop.
pub(super) struct WelcomeSlot(windows_sys::Win32::Foundation::HANDLE);

// This handle is only closed on drop. No thread owns the mutex.
unsafe impl Send for WelcomeSlot {}

impl WelcomeSlot {
    pub(super) fn acquire() -> Result<Self, String> {
        Self::named(r"Local\DCC-CUA.welcome.v1")
    }

    pub(super) fn named(object: &str) -> Result<Self, String> {
        use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name: Vec<u16> = object.encode_utf16().chain(Some(0)).collect();
        // SAFETY: name is NUL-terminated; default security and no thread ownership.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let error = unsafe { GetLastError() };
        if handle.is_null() {
            return Err("welcome workflow slot unavailable".into());
        }
        let slot = Self(handle);
        if error == ERROR_ALREADY_EXISTS {
            return Err("another welcome workflow is active".into());
        }
        Ok(slot)
    }
}
impl Drop for WelcomeSlot {
    fn drop(&mut self) {
        // SAFETY: this instance uniquely owns this handle reference.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
