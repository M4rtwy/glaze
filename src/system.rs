//! Read-only system information and app discovery.

use std::collections::HashSet;
use std::path::PathBuf;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, TRUE};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId,
    IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
};

#[derive(Clone, PartialEq, Default)]
pub struct Status {
    pub date: String,
    pub time: String,
    pub volume: Option<u32>,
    pub battery: Option<(u8, bool)>,
}

pub fn status() -> Status {
    let t = unsafe { GetLocalTime() };
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    Status {
        date: format!(
            "{} {} {}",
            DAYS[t.wDayOfWeek as usize % 7],
            t.wDay,
            MONTHS[(t.wMonth as usize + 11) % 12]
        ),
        time: format!("{:02}:{:02}", t.wHour, t.wMinute),
        volume: volume(),
        battery: battery(),
    }
}

fn volume() -> Option<u32> {
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        if endpoint.GetMute().ok()?.as_bool() {
            return Some(0);
        }
        Some((endpoint.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as u32)
    }
}

/// Charge percentage and whether AC power is connected.
fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

/// Top level windows that would appear on the taskbar, with their exe name.
pub fn app_windows() -> Vec<(HWND, String)> {
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> BOOL {
        let out = &mut *(out.0 as *mut Vec<(HWND, String)>);
        let listed = IsWindowVisible(hwnd).as_bool()
            && GetWindowTextLengthW(hwnd) > 0
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && GetWindow(hwnd, GW_OWNER).map_or(true, |o| o.is_invalid());
        if listed {
            if let Some(exe) = exe_name(hwnd) {
                out.push((hwnd, exe));
            }
        }
        TRUE
    }
    let mut out: Vec<(HWND, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

unsafe fn exe_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buffer = [0u16; 520];
    let mut len = buffer.len() as u32;
    let result = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buffer.as_mut_ptr()),
        &mut len,
    );
    let _ = CloseHandle(process);
    result.ok()?;
    let path = String::from_utf16_lossy(&buffer[..len as usize]);
    path.rsplit('\\').next().map(str::to_lowercase)
}

pub fn running() -> HashSet<String> {
    app_windows().into_iter().map(|(_, exe)| exe).collect()
}

fn env_path(var: &str, rest: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(|v| PathBuf::from(v).join(rest))
}

/// Discord installs each version into its own `app-x.y.z` folder.
fn discord() -> Option<PathBuf> {
    let root = env_path("LOCALAPPDATA", "Discord")?;
    let mut versions: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("Discord.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|p| p.join("Discord.exe"))
}

/// Third party apps from the reference screenshot that are installed here.
pub fn installed_apps() -> Vec<PathBuf> {
    let chrome = "Google\\Chrome\\Application\\chrome.exe";
    let candidates = [
        discord(),
        env_path("ProgramFiles", chrome)
            .filter(|p| p.is_file())
            .or_else(|| env_path("LOCALAPPDATA", chrome)),
        env_path("ProgramFiles(x86)", "Steam\\steam.exe"),
    ];
    candidates.into_iter().flatten().filter(|p| p.is_file()).collect()
}

pub fn explorer() -> PathBuf {
    env_path("WINDIR", "explorer.exe").unwrap_or_else(|| PathBuf::from("explorer.exe"))
}
