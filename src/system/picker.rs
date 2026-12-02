use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};
use std::cell::Cell;

thread_local! {
    static OWNER: Cell<Option<(RawWindowHandle, RawDisplayHandle)>> = const { Cell::new(None) };
}

struct Owner(RawWindowHandle, RawDisplayHandle);

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(self.1) })
    }
}

pub fn adopt(frame: &eframe::Frame) {
    if OWNER.get().is_some() {
        return;
    }
    if let (Ok(window), Ok(display)) = (frame.window_handle(), frame.display_handle()) {
        OWNER.set(Some((window.as_raw(), display.as_raw())));
    }
}

pub fn files() -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match OWNER.get() {
        Some((window, display)) => dialog.set_parent(&Owner(window, display)),
        None => dialog,
    }
}
