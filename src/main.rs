#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod layout;
mod render;
mod shell;
mod system;

use windows::core::{w, Result};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

/// Usage: `glaze` runs the overlay, `glaze --render out.png` draws it to a file
/// without opening windows, `glaze --restore` brings the taskbar back.
fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--restore") {
        shell::show_taskbar(true);
        return Ok(());
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let renderer = render::Renderer::new()?;
    match args.as_slice() {
        [flag, path] if flag == "--render" => {
            println!("font: {}", renderer.font_name());
            shell::preview(renderer, path)
        }
        _ => unsafe {
            let _mutex = CreateMutexW(None, false, w!("Local\\GlazeOverlay"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Ok(());
            }
            shell::run(renderer)
        },
    }
}
