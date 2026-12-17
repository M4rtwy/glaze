//! Layered windows, input and the message loop.

use std::cell::RefCell;
use std::collections::HashSet;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::IWICBitmap;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::layout;
use crate::render::{Icon, Renderer, BAR_HEIGHT};
use crate::system::{self, Status};

const APPBAR_MESSAGE: u32 = WM_APP + 1;
const TICK: usize = 1;
const QUIT_HOTKEY: i32 = 1;

enum Action {
    Open(String),
    App { path: String, exe: String },
    StartMenu,
}

struct Item {
    name: String,
    icon: Icon,
    action: Action,
}

pub struct Content {
    items: Vec<Item>,
    separator: usize,
}

struct State {
    renderer: Renderer,
    content: Content,
    bar: HWND,
    dock: HWND,
    scale: f32,
    status: Status,
    running: HashSet<String>,
    cursor: Option<f32>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn content(renderer: &Renderer) -> Result<Content> {
    let explorer = system::explorer().display().to_string();
    let mut items = vec![
        Item {
            name: "Finder".into(),
            icon: match renderer.file_icon("finder.png") {
                Some(icon) => icon,
                None => renderer.shell_icon(&explorer)?,
            },
            action: Action::Open(explorer),
        },
        Item {
            name: "Launchpad".into(),
            icon: renderer.file_icon("launchpad.png").unwrap_or(Icon::Launchpad),
            action: Action::StartMenu,
        },
    ];
    for path in system::installed_apps() {
        let text = path.display().to_string();
        let Ok(icon) = renderer.shell_icon(&text) else { continue };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut name = stem.clone();
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let exe = format!("{}.exe", stem.to_lowercase());
        items.push(Item { name, icon, action: Action::App { path: text, exe } });
    }
    let separator = items.len();
    items.push(Item {
        name: "System Settings".into(),
        icon: renderer.file_icon("settings.png").unwrap_or(Icon::Settings),
        action: Action::Open("ms-settings:".into()),
    });
    let bin = "shell:RecycleBinFolder";
    items.push(Item {
        name: "Trash".into(),
        icon: match renderer.file_icon("trash.png") {
            Some(icon) => icon,
            None => renderer.shell_icon(bin)?,
        },
        action: Action::Open(bin.into()),
    });
    Ok(Content { items, separator })
}

pub fn preview(renderer: Renderer, path: &str) -> Result<()> {
    let content = content(&renderer)?;
    let width = 1000.0;
    let resting = layout::dock(width, content.items.len(), Some(content.separator), None);
    let hovered = 2.min(content.items.len() - 1);
    let cursor = resting.slots[hovered].x + layout::ICON / 2.0;
    let geometry = layout::dock(width, content.items.len(), Some(content.separator), Some(cursor));
    let running = system::running();
    let dock = renderer.dock(
        width,
        1.0,
        &geometry,
        &icons(&content, &running),
        Some((hovered, &content.items[hovered].name)),
    )?;
    let bar = renderer.bar(width, 1.0, &system::status())?;
    renderer.save_preview(path, width, &bar, &dock)
}

fn icons<'a>(content: &'a Content, running: &HashSet<String>) -> Vec<(&'a Icon, bool)> {
    content
        .items
        .iter()
        .map(|item| {
            let active = matches!(&item.action, Action::App { exe, .. } if running.contains(exe));
            (&item.icon, active)
        })
        .collect()
}

/// Copies a rendered bitmap onto a layered window at the given screen position.
unsafe fn present(hwnd: HWND, bitmap: &IWICBitmap, x: i32, y: i32) -> Result<()> {
    let (mut width, mut height) = (0, 0);
    bitmap.GetSize(&mut width, &mut height)?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let screen = GetDC(None);
    let memory = CreateCompatibleDC(screen);
    let mut bits = std::ptr::null_mut();
    let dib = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, None, 0);
    let result = dib.and_then(|dib| {
        let buffer = std::slice::from_raw_parts_mut(bits as *mut u8, (width * height * 4) as usize);
        let copied = bitmap.CopyPixels(std::ptr::null(), width * 4, buffer);
        let old = SelectObject(memory, dib);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let updated = copied.and_then(|()| {
            UpdateLayeredWindow(
                hwnd,
                screen,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: width as i32, cy: height as i32 }),
                memory,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        });
        SelectObject(memory, old);
        let _ = DeleteObject(dib);
        updated
    });
    let _ = DeleteDC(memory);
    ReleaseDC(None, screen);
    result
}

impl State {
    unsafe fn screen(&self) -> (f32, i32) {
        let pixels = GetSystemMetrics(SM_CXSCREEN);
        (pixels as f32 / self.scale, GetSystemMetrics(SM_CYSCREEN))
    }

    unsafe fn geometry(&self) -> layout::Dock {
        let (width, _) = self.screen();
        layout::dock(width, self.content.items.len(), Some(self.content.separator), self.cursor)
    }

    unsafe fn draw_bar(&self) -> Result<()> {
        let (width, _) = self.screen();
        let bitmap = self.renderer.bar(width, self.scale, &self.status)?;
        present(self.bar, &bitmap, 0, 0)
    }

    unsafe fn draw_dock(&self) -> Result<()> {
        let (width, height) = self.screen();
        let geometry = self.geometry();
        let label = self
            .cursor
            .and_then(|x| geometry.hit(x))
            .map(|i| (i, self.content.items[i].name.as_str()));
        let bitmap = self.renderer.dock(
            width,
            self.scale,
            &geometry,
            &icons(&self.content, &self.running),
            label,
        )?;
        let y = height - (layout::WINDOW_HEIGHT * self.scale).ceil() as i32;
        present(self.dock, &bitmap, 0, y)
    }

    unsafe fn tick(&mut self) {
        let status = system::status();
        if status != self.status {
            self.status = status;
            let _ = self.draw_bar();
        }
        let running = system::running();
        if running != self.running {
            self.running = running;
            let _ = self.draw_dock();
        }
        show_taskbar(false);
    }
}

unsafe fn open(target: &str) {
    ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
}

unsafe fn chord(keys: &[VIRTUAL_KEY]) {
    let event = |key, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() },
        },
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| event(k, Default::default())).collect();
    inputs.extend(keys.iter().rev().map(|&k| event(k, KEYEVENTF_KEYUP)));
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn activate(action: &Action) {
    match action {
        Action::Open(target) => open(target),
        Action::App { path, exe } => {
            match system::app_windows().into_iter().find(|(_, name)| name == exe) {
                Some((window, _)) => {
                    if IsIconic(window).as_bool() {
                        let _ = ShowWindow(window, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(window);
                }
                None => open(path),
            }
        }
        Action::StartMenu => chord(&[VK_LWIN]),
    }
}

/// Shows or hides the Windows taskbar. Nothing is persisted, so restarting
/// Explorer also brings it back.
pub fn show_taskbar(visible: bool) {
    let command = if visible { SW_SHOWNA } else { SW_HIDE };
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        unsafe {
            if let Ok(taskbar) = FindWindowW(class, PCWSTR::null()) {
                let _ = ShowWindow(taskbar, command);
            }
        }
    }
}

/// Reserves the top of the screen so maximised windows stay below the bar.
unsafe fn reserve_top(bar: HWND, scale: f32, register: bool) {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: bar,
        uCallbackMessage: APPBAR_MESSAGE,
        uEdge: ABE_TOP,
        rc: RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: (BAR_HEIGHT * scale).ceil() as i32,
        },
        ..Default::default()
    };
    if register {
        SHAppBarMessage(ABM_NEW, &mut data);
        SHAppBarMessage(ABM_SETPOS, &mut data);
    } else {
        SHAppBarMessage(ABM_REMOVE, &mut data);
    }
}

unsafe fn confirm_quit(bar: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(menu, MF_STRING, 1, w!("Quit Glaze"));
    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    let _ = SetForegroundWindow(bar);
    let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, point.x, point.y, 0, bar, None);
    let _ = DestroyMenu(menu);
    if chosen.0 == 1 {
        PostQuitMessage(0);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let x = (l.0 & 0xffff) as i16 as f32;
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // The popup menu runs its own message loop, so no state is borrowed here.
        WM_LBUTTONUP | WM_RBUTTONUP
            if STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.bar == hwnd && x / s.scale < 46.0)) =>
        {
            confirm_quit(hwnd);
            return LRESULT(0);
        }
        _ => {}
    }

    // Activation and drawing can re-enter this procedure; skip if borrowed.
    let handled = STATE.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else { return false };
        let Some(state) = borrow.as_mut() else { return false };
        match message {
            WM_MOUSEMOVE if hwnd == state.dock => {
                state.cursor = Some(x / state.scale);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let _ = state.draw_dock();
                true
            }
            WM_MOUSELEAVE if hwnd == state.dock => {
                state.cursor = None;
                let _ = state.draw_dock();
                true
            }
            WM_LBUTTONUP if hwnd == state.dock => {
                state.cursor = Some(x / state.scale);
                if let Some(index) = state.geometry().hit(x / state.scale) {
                    activate(&state.content.items[index].action);
                }
                true
            }
            WM_TIMER if w.0 == TICK => {
                state.tick();
                true
            }
            WM_DISPLAYCHANGE if hwnd == state.bar => {
                reserve_top(state.bar, state.scale, false);
                reserve_top(state.bar, state.scale, true);
                let _ = state.draw_bar();
                let _ = state.draw_dock();
                true
            }
            _ => false,
        }
    });
    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, message, w, l)
    }
}

unsafe fn window(title: PCWSTR) -> Result<HWND> {
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        w!("GlazeSurface"),
        title,
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        GetModuleHandleW(None)?,
        None,
    )
}

pub fn run(renderer: Renderer) -> Result<()> {
    let content = content(&renderer)?;
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: w!("GlazeSurface"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let bar = window(w!("Glaze menu bar"))?;
        let dock = window(w!("Glaze dock"))?;
        let scale = GetDpiForSystem() as f32 / 96.0;
        let state = State {
            renderer,
            content,
            bar,
            dock,
            scale,
            status: system::status(),
            running: system::running(),
            cursor: None,
        };

        std::panic::set_hook(Box::new(|info| {
            show_taskbar(true);
            eprintln!("{info}");
        }));
        reserve_top(bar, scale, true);
        show_taskbar(false);
        let drawn = state.draw_bar().and_then(|()| state.draw_dock());
        STATE.set(Some(state));

        if drawn.is_ok() {
            let _ = ShowWindow(bar, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(dock, SW_SHOWNOACTIVATE);
            SetTimer(bar, TICK, 1000, None);
            // Ctrl+Alt+Q quits even if the bar is covered.
            let _ = RegisterHotKey(bar, QUIT_HOTKEY, MOD_CONTROL | MOD_ALT, u32::from(b'Q'));
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                if message.message == WM_HOTKEY && message.wParam.0 == QUIT_HOTKEY as usize {
                    break;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        reserve_top(bar, scale, false);
        show_taskbar(true);
        drawn
    }
}
