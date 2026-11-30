//! Cross-platform clipboard abstraction backed by `arboard` with a headless-safe
//! `MemoryClipboard` implementation for deterministic unit and UI tests.

use std::borrow::Cow;
use std::fmt;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    Unavailable(String),
    OperationFailed(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "clipboard unavailable: {msg}"),
            Self::OperationFailed(msg) => write!(f, "clipboard operation failed: {msg}"),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// Abstraction over OS clipboard and in-memory test doubles.
pub trait ClipboardBackend: Send + Sync {
    fn get_text(&self) -> Result<String, ClipboardError>;
    fn set_text(&self, text: &str) -> Result<(), ClipboardError>;
    fn set_rgba_image(&self, width: usize, height: usize, bytes: &[u8]) -> Result<(), ClipboardError>;
}

/// Real OS clipboard using `arboard` (X11 + Wayland data-control on Linux, Win32 on Windows).
///
/// Opens `arboard::Clipboard` lazily so initialization never panics in headless CI.
pub struct SystemClipboard {
    inner: Mutex<Option<arboard::Clipboard>>,
}

impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    fn with_clipboard<T>(
        &self,
        f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, ClipboardError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| ClipboardError::Unavailable("clipboard mutex poisoned".to_string()))?;
        if guard.is_none() {
            let cb = arboard::Clipboard::new()
                .map_err(|e| ClipboardError::Unavailable(e.to_string()))?;
            *guard = Some(cb);
        }
        let cb = guard.as_mut().expect("clipboard initialized");
        f(cb).map_err(|e| ClipboardError::OperationFailed(e.to_string()))
    }
}

impl ClipboardBackend for SystemClipboard {
    fn get_text(&self) -> Result<String, ClipboardError> {
        self.with_clipboard(|cb| cb.get_text())
    }

    fn set_text(&self, text: &str) -> Result<(), ClipboardError> {
        self.with_clipboard(|cb| cb.set_text(text.to_string()))
    }

    fn set_rgba_image(
        &self,
        width: usize,
        height: usize,
        bytes: &[u8],
    ) -> Result<(), ClipboardError> {
        if width == 0 || height == 0 || bytes.len() != width * height * 4 {
            return Err(ClipboardError::OperationFailed(
                "invalid RGBA image dimensions or buffer length".to_string(),
            ));
        }
        self.with_clipboard(|cb| {
            cb.set_image(arboard::ImageData {
                width,
                height,
                bytes: Cow::Borrowed(bytes),
            })
        })
    }
}

/// Deterministic in-memory clipboard for headless CI and UI tests.
#[derive(Default)]
pub struct MemoryClipboard {
    text: Mutex<String>,
    last_image_dims: Mutex<Option<(usize, usize)>>,
}

impl MemoryClipboard {
    pub fn new(initial_text: impl Into<String>) -> Self {
        Self {
            text: Mutex::new(initial_text.into()),
            last_image_dims: Mutex::new(None),
        }
    }

    pub fn last_image_dimensions(&self) -> Option<(usize, usize)> {
        self.last_image_dims.lock().ok().and_then(|g| *g)
    }
}

impl ClipboardBackend for MemoryClipboard {
    fn get_text(&self) -> Result<String, ClipboardError> {
        self.text
            .lock()
            .map(|g| g.clone())
            .map_err(|_| ClipboardError::Unavailable("memory clipboard poisoned".to_string()))
    }

    fn set_text(&self, text: &str) -> Result<(), ClipboardError> {
        let mut g = self
            .text
            .lock()
            .map_err(|_| ClipboardError::Unavailable("memory clipboard poisoned".to_string()))?;
        *g = text.to_string();
        Ok(())
    }

    fn set_rgba_image(
        &self,
        width: usize,
        height: usize,
        bytes: &[u8],
    ) -> Result<(), ClipboardError> {
        if width == 0 || height == 0 || bytes.len() != width * height * 4 {
            return Err(ClipboardError::OperationFailed(
                "invalid RGBA image dimensions".to_string(),
            ));
        }
        let mut g = self
            .last_image_dims
            .lock()
            .map_err(|_| ClipboardError::Unavailable("memory clipboard poisoned".to_string()))?;
        *g = Some((width, height));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_clipboard_roundtrips_text_and_rgba_image() {
        let cb = MemoryClipboard::new("initial");
        assert_eq!(cb.get_text().unwrap(), "initial");
        cb.set_text("日本語クリップボードテスト").unwrap();
        assert_eq!(cb.get_text().unwrap(), "日本語クリップボードテスト");

        let rgba = vec![255u8; 4 * 4 * 4];
        cb.set_rgba_image(4, 4, &rgba).unwrap();
        assert_eq!(cb.last_image_dimensions(), Some((4, 4)));
        assert!(cb.set_rgba_image(4, 4, &[0u8; 3]).is_err());
    }

    #[test]
    fn system_clipboard_never_panics_when_constructed_lazily() {
        let cb = SystemClipboard::new();
        // Reject invalid image buffers even before touching OS backend.
        assert!(cb.set_rgba_image(0, 0, &[]).is_err());
    }
}
