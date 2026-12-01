#![windows_subsystem = "windows"]

mod net;
mod verify;

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor, UpdateWindow,
    CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT,
    DT_RTLREADING, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FW_BOLD, FW_NORMAL, FW_SEMIBOLD,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_SZ,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, GetMessageW,
    GetSystemMetrics, LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SendMessageW, ShowWindow, TranslateMessage, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, DI_NORMAL,
    HTCAPTION, IDC_ARROW, IMAGE_ICON, LR_DEFAULTSIZE, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN, WM_PAINT, WM_USER, WNDCLASSEXW,
    WS_EX_APPWINDOW, WS_POPUP, WS_VISIBLE,
};

const WM_APP_UPDATE: u32 = WM_USER + 1;
const WM_APP_CLOSE: u32 = WM_USER + 2;

const WIN_W: i32 = 520;
const WIN_H: i32 = 278;

#[cfg(not(debug_assertions))]
const ORIGINS: &[&str] = &[
    "https://apexrealms.com",
    "https://play.apexrealms.com",
];

#[cfg(debug_assertions)]
const ORIGINS: &[&str] = &[
    "https://apexrealms.com",
    "https://play.apexrealms.com",
    "http://localhost:8000",
];

#[derive(Debug, Deserialize)]
struct RemoteConfig {
    launcher: LauncherMeta,
}

#[derive(Debug, Deserialize)]
struct LauncherMeta {
    version: String,
    #[serde(rename = "windowsDownloadUrl")]
    windows_download_url: String,
    sha256: String,
    size: u64,
    signature: String,
}

#[derive(Clone)]
struct UiState {
    stage_title: String,
    detail_line: String,
    metrics_line: String,
    progress: f32, // 0.0 ..= 1.0
    is_error: bool,
    is_done: bool,
    version_tag: String,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            stage_title: "جاري الاتصال بسيرفر APEXrealms...".to_string(),
            detail_line: "البحث عن أحدث إصدار رسمي موقّع رقمياً...".to_string(),
            metrics_line: "0%".to_string(),
            progress: 0.05,
            is_error: false,
            is_done: false,
            version_tag: "Web Installer".to_string(),
        }
    }
}

static GLOBAL_STATE: OnceLock<Arc<Mutex<UiState>>> = OnceLock::new();
static GLOBAL_ICON: OnceLock<usize> = OnceLock::new();

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_ui(hwnd: HWND, f: impl FnOnce(&mut UiState)) {
    if let Some(st) = GLOBAL_STATE.get() {
        if let Ok(mut guard) = st.lock() {
            f(&mut guard);
        }
    }
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_APP_UPDATE, 0, 0);
        }
    }
}

fn resolve_download_url(origin: &str, raw_path: &str) -> String {
    let trimmed = raw_path.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        let base = origin.trim_end_matches('/');
        let rel = trimmed.trim_start_matches('/');
        format!("{base}/{rel}")
    }
}

fn fetch_remote_config() -> Result<(RemoteConfig, String), String> {
    let mut last_err = String::from("تعذر الوصول إلى سيرفر التحديث");
    for &origin in ORIGINS {
        let url = format!("{}/config.json", origin.trim_end_matches('/'));
        match net::http_get_text(&url, 3_500) {
            Ok(body) => match serde_json::from_str::<RemoteConfig>(&body) {
                Ok(cfg) => return Ok((cfg, origin.to_string())),
                Err(e) => last_err = format!("تنسيق config.json غير صالح من {origin}: {e}"),
            },
            Err(e) => last_err = e,
        }
    }
    Err(format!(
        "تعذر الاتصال بسيرفر APEXrealms لجلب التحديث. تأكد من اتصالك بالإنترنت ثم أعد المحاولة.\n({last_err})"
    ))
}

fn read_reg_string(hkey: HKEY, value_name: &str) -> Option<String> {
    unsafe {
        let name_w = to_wide(value_name);
        let mut rtype: u32 = 0;
        let mut byte_len: u32 = 0;
        if RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            ptr::null_mut(),
            &mut rtype,
            ptr::null_mut(),
            &mut byte_len,
        ) != 0
            || rtype != REG_SZ
            || byte_len < 2
        {
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize + 1) / 2];
        if RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            ptr::null_mut(),
            &mut rtype,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        ) != 0
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn find_installed_launcher_exe() -> Option<PathBuf> {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let candidates = [
            PathBuf::from(&local_app)
                .join("Programs")
                .join("apexrealms-launcher")
                .join("APEXrealms Launcher.exe"),
            PathBuf::from(&local_app)
                .join("Programs")
                .join("APEXrealms Launcher")
                .join("APEXrealms Launcher.exe"),
        ];
        for c in candidates {
            if c.exists() {
                return Some(c);
            }
        }
    }

    // Fallback: inspect HKCU Uninstall registry entries for NSIS InstallLocation
    unsafe {
        let sub = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall");
        let mut root: HKEY = ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut root) == 0 {
            let mut idx: u32 = 0;
            let mut name_buf = [0u16; 256];
            loop {
                let mut name_len = name_buf.len() as u32;
                let rc = RegEnumKeyExW(
                    root,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                );
                if rc != 0 {
                    break;
                }
                idx += 1;

                let mut entry: HKEY = ptr::null_mut();
                if RegOpenKeyExW(root, name_buf.as_ptr(), 0, KEY_READ, &mut entry) == 0 {
                    let display = read_reg_string(entry, "DisplayName").unwrap_or_default();
                    if display.to_ascii_lowercase().contains("apexrealms") {
                        if let Some(loc) = read_reg_string(entry, "InstallLocation") {
                            let exe = Path::new(loc.trim_matches('"')).join("APEXrealms Launcher.exe");
                            if exe.exists() {
                                RegCloseKey(entry);
                                RegCloseKey(root);
                                return Some(exe);
                            }
                        }
                    }
                    RegCloseKey(entry);
                }
            }
            RegCloseKey(root);
        }
    }

    None
}

fn run_install_pipeline(hwnd: HWND, verify_only: bool) -> Result<(), String> {
    // Stage 1: Fetch config.json
    set_ui(hwnd, |s| {
        s.stage_title = "جاري الاتصال بسيرفر APEXrealms...".to_string();
        s.detail_line = "جلب معلومات أحدث إصدار رسمي للانشر...".to_string();
        s.progress = 0.08;
        s.metrics_line = "8%".to_string();
    });

    let (cfg, origin) = fetch_remote_config()?;
    let meta = cfg.launcher;
    let ver = meta.version.trim().to_string();

    set_ui(hwnd, |s| {
        s.version_tag = format!("v{ver}");
        s.stage_title = format!("التحقق من توقيع الإصدار v{ver}...");
        s.detail_line = "فحص التوقيع الرقمي Ed25519 والمصدر الرسمي...".to_string();
        s.progress = 0.12;
        s.metrics_line = "12%".to_string();
    });

    // Fail-fast signature & URL whitelist verification BEFORE downloading
    verify::verify_launcher_signature(&ver, &meta.sha256, meta.size, &meta.signature)?;

    let download_url = resolve_download_url(&origin, &meta.windows_download_url);
    if !verify::is_trusted_download_url(&download_url) {
        return Err(format!(
            "تم حظر رابط تنزيل غير موثوق خارج سيرفرات APEXrealms الرسمية:\n{download_url}"
        ));
    }

    // Stage 2: Stream full installer into %TEMP%
    let temp_setup = std::env::temp_dir().join(format!("APEXrealms_Setup_{ver}.exe"));
    let _ = std::fs::remove_file(&temp_setup);

    set_ui(hwnd, |s| {
        s.stage_title = format!("جاري تنزيل APEXrealms Launcher v{ver}...");
        s.detail_line = "تنزيل النسخة الكاملة من السيرفر الرسمي...".to_string();
        s.progress = 0.14;
        s.metrics_line = "0.0 MB".to_string();
    });

    let dl = net::download_file_with_sha256(&download_url, &temp_setup, meta.size, |done, total, mbps| {
        let frac = if total > 0 {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let done_mb = done as f64 / (1024.0 * 1024.0);
        let total_mb = total as f64 / (1024.0 * 1024.0);
        let pct = (frac * 100.0).round() as u32;
        set_ui(hwnd, |s| {
            s.progress = 0.14 + frac * 0.68;
            s.metrics_line = format!("{done_mb:.1} / {total_mb:.1} MB  •  {mbps:.1} MB/s  •  {pct}%");
        });
    });

    let dl = match dl {
        Ok(res) => res,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_setup);
            return Err(e);
        }
    };

    // Stage 3: Verify downloaded file SHA-256 + Size + Ed25519
    set_ui(hwnd, |s| {
        s.stage_title = "جاري التحقق الأمني من سلامة الملف...".to_string();
        s.detail_line = "مطابقة بصمة SHA-256 والتوقيع الرقمي Ed25519...".to_string();
        s.progress = 0.85;
        s.metrics_line = "85%".to_string();
    });

    if dl.bytes_written != meta.size {
        let _ = std::fs::remove_file(&temp_setup);
        return Err(format!(
            "حجم الملف المحمّل ({}) لا يطابق الحجم الرسمي ({}). أعد المحاولة.",
            dl.bytes_written, meta.size
        ));
    }

    if !dl.sha256_hex.eq_ignore_ascii_case(meta.sha256.trim()) {
        let _ = std::fs::remove_file(&temp_setup);
        return Err("فشل التحقق من بصمة SHA-256! تم حذف الملف لحماية جهازك.".to_string());
    }

    verify::verify_launcher_signature(&ver, &dl.sha256_hex, dl.bytes_written, &meta.signature)?;

    if verify_only {
        let _ = std::fs::remove_file(&temp_setup);
        return Ok(());
    }

    // Stage 4: One-Click Silent NSIS Install
    set_ui(hwnd, |s| {
        s.stage_title = format!("جاري تثبيت APEXrealms Launcher v{ver}...");
        s.detail_line = "تثبيت تلقائي سريع وإنشاء اختصار سطح المكتب...".to_string();
        s.progress = 0.92;
        s.metrics_line = "92%".to_string();
    });

    let status = Command::new(&temp_setup)
        .arg("/S")
        .status()
        .map_err(|e| format!("تعذر تشغيل المثبّت الداخلي: {e}"))?;

    let _ = std::fs::remove_file(&temp_setup);

    if !status.success() {
        return Err(format!(
            "توقف التثبيت برمز خطأ ({}). تأكد من إغلاق أي نسخة مفتوحة من اللانشر.",
            status.code().unwrap_or(-1)
        ));
    }

    // Stage 5: Launch Installed Launcher Automatically
    set_ui(hwnd, |s| {
        s.stage_title = "تم التثبيت بنجاح!".to_string();
        s.detail_line = "جاري تشغيل APEXrealms Launcher الآن...".to_string();
        s.progress = 1.0;
        s.is_done = true;
        s.metrics_line = "100%".to_string();
    });

    if let Some(launcher_exe) = find_installed_launcher_exe() {
        let _ = Command::new(&launcher_exe).spawn();
    }

    thread::sleep(Duration::from_millis(1300));
    unsafe {
        PostMessageW(hwnd, WM_APP_CLOSE, 0, 0);
    }
    Ok(())
}

fn draw_window(hwnd: HWND) {
    let state = GLOBAL_STATE
        .get()
        .and_then(|s| s.lock().ok())
        .map(|g| g.clone())
        .unwrap_or_default();

    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_null() {
            return;
        }

        // Double-buffered GDI drawing for flicker-free rendering
        let mem_dc = CreateCompatibleDC(hdc);
        let mem_bmp = CreateCompatibleBitmap(hdc, WIN_W, WIN_H);
        let old_bmp = SelectObject(mem_dc, mem_bmp as _);

        let full_rc = RECT {
            left: 0,
            top: 0,
            right: WIN_W,
            bottom: WIN_H,
        };

        // Deep slate-950 background (#090f1e)
        let bg_brush = CreateSolidBrush(rgb(9, 15, 30));
        FillRect(mem_dc, &full_rc, bg_brush);
        DeleteObject(bg_brush as _);

        // Top subtle glow header band (#0f172a)
        let hdr_rc = RECT {
            left: 1,
            top: 1,
            right: WIN_W - 1,
            bottom: 72,
        };
        let hdr_brush = CreateSolidBrush(rgb(15, 23, 42));
        FillRect(mem_dc, &hdr_rc, hdr_brush);
        DeleteObject(hdr_brush as _);

        // Top 3px cyan accent line (#06b6d4)
        let top_bar = RECT {
            left: 0,
            top: 0,
            right: WIN_W,
            bottom: 3,
        };
        let accent_col = if state.is_error {
            rgb(239, 68, 68)
        } else if state.is_done {
            rgb(16, 185, 129)
        } else {
            rgb(6, 182, 212)
        };
        let accent_brush = CreateSolidBrush(accent_col);
        FillRect(mem_dc, &top_bar, accent_brush);
        DeleteObject(accent_brush as _);

        // Outer crisp 1px border (#1e293b)
        let border_brush = CreateSolidBrush(rgb(30, 41, 59));
        FrameRect(mem_dc, &full_rc, border_brush);
        DeleteObject(border_brush as _);

        // Header bottom divider
        let div_rc = RECT {
            left: 1,
            top: 72,
            right: WIN_W - 1,
            bottom: 73,
        };
        let div_brush = CreateSolidBrush(rgb(30, 41, 59));
        FillRect(mem_dc, &div_rc, div_brush);
        DeleteObject(div_brush as _);

        // Draw embedded APEXrealms icon on left of header
        if let Some(&icon_ptr) = GLOBAL_ICON.get() {
            if icon_ptr != 0 {
                DrawIconEx(
                    mem_dc,
                    22,
                    18,
                    icon_ptr as _,
                    38,
                    38,
                    0,
                    ptr::null_mut(),
                    DI_NORMAL,
                );
            }
        }

        SetBkMode(mem_dc, TRANSPARENT as i32);

        let font_family = to_wide("Segoe UI");
        let f_brand = CreateFontW(
            -22, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
            CLEARTYPE_QUALITY as u32, 0, font_family.as_ptr(),
        );
        let f_sub = CreateFontW(
            -13, 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
            CLEARTYPE_QUALITY as u32, 0, font_family.as_ptr(),
        );
        let f_stage = CreateFontW(
            -17, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
            CLEARTYPE_QUALITY as u32, 0, font_family.as_ptr(),
        );
        let f_body = CreateFontW(
            -13, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
            CLEARTYPE_QUALITY as u32, 0, font_family.as_ptr(),
        );

        // Brand title "APEXrealms"
        SelectObject(mem_dc, f_brand as _);
        SetTextColor(mem_dc, rgb(248, 250, 252));
        let mut rc_brand = RECT {
            left: 72,
            top: 15,
            right: 360,
            bottom: 43,
        };
        let brand_w = to_wide("APEXrealms");
        DrawTextW(mem_dc, brand_w.as_ptr(), -1, &mut rc_brand, DT_LEFT | DT_SINGLELINE);

        // Subtitle + Version Tag
        SelectObject(mem_dc, f_sub as _);
        SetTextColor(mem_dc, rgb(56, 189, 248));
        let mut rc_sub = RECT {
            left: 72,
            top: 42,
            right: 430,
            bottom: 62,
        };
        let sub_w = to_wide(&format!("Official Launcher Installer  •  {}", state.version_tag));
        DrawTextW(mem_dc, sub_w.as_ptr(), -1, &mut rc_sub, DT_LEFT | DT_SINGLELINE);

        // Close button "✕" top-right (474..506, 18..50)
        SelectObject(mem_dc, f_stage as _);
        SetTextColor(mem_dc, rgb(148, 163, 184));
        let mut rc_close = RECT {
            left: WIN_W - 46,
            top: 16,
            right: WIN_W - 14,
            bottom: 48,
        };
        let close_w = to_wide("✕");
        DrawTextW(
            mem_dc,
            close_w.as_ptr(),
            -1,
            &mut rc_close,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Stage Title (Arabic RTL)
        SelectObject(mem_dc, f_stage as _);
        SetTextColor(
            mem_dc,
            if state.is_error {
                rgb(248, 113, 113)
            } else if state.is_done {
                rgb(52, 211, 153)
            } else {
                rgb(241, 245, 249)
            },
        );
        let mut rc_stage = RECT {
            left: 26,
            top: 96,
            right: WIN_W - 26,
            bottom: 126,
        };
        let stage_w = to_wide(&state.stage_title);
        DrawTextW(
            mem_dc,
            stage_w.as_ptr(),
            -1,
            &mut rc_stage,
            DT_RIGHT | DT_RTLREADING | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Detail line (Arabic RTL, wrapped for error details)
        SelectObject(mem_dc, f_body as _);
        SetTextColor(
            mem_dc,
            if state.is_error {
                rgb(252, 165, 165)
            } else {
                rgb(148, 163, 184)
            },
        );
        let mut rc_det = RECT {
            left: 26,
            top: 130,
            right: WIN_W - 26,
            bottom: 186,
        };
        let det_w = to_wide(&state.detail_line);
        DrawTextW(
            mem_dc,
            det_w.as_ptr(),
            -1,
            &mut rc_det,
            DT_RIGHT | DT_RTLREADING | DT_WORDBREAK,
        );

        // Progress Bar Track
        let bar_l = 26;
        let bar_r = WIN_W - 26;
        let bar_t = 198;
        let bar_b = 216;
        let track_pen = CreatePen(PS_SOLID as i32, 1, rgb(30, 41, 59));
        let track_brush = CreateSolidBrush(rgb(15, 23, 42));
        let old_pen = SelectObject(mem_dc, track_pen as _);
        let old_brush = SelectObject(mem_dc, track_brush as _);
        RoundRect(mem_dc, bar_l, bar_t, bar_r, bar_b, 10, 10);

        // Progress Bar Fill
        let fill_w = (((bar_r - bar_l - 2) as f32) * state.progress.clamp(0.0, 1.0)) as i32;
        if fill_w > 6 {
            let fill_pen = CreatePen(PS_SOLID as i32, 1, accent_col);
            let fill_brush = CreateSolidBrush(accent_col);
            SelectObject(mem_dc, fill_pen as _);
            SelectObject(mem_dc, fill_brush as _);
            RoundRect(mem_dc, bar_l + 1, bar_t + 1, bar_l + 1 + fill_w, bar_b - 1, 9, 9);
            SelectObject(mem_dc, track_pen as _);
            SelectObject(mem_dc, track_brush as _);
            DeleteObject(fill_pen as _);
            DeleteObject(fill_brush as _);
        }

        SelectObject(mem_dc, old_pen);
        SelectObject(mem_dc, old_brush);
        DeleteObject(track_pen as _);
        DeleteObject(track_brush as _);

        // Metrics Footer Line (LTR speed/MB + RTL security badge)
        SelectObject(mem_dc, f_sub as _);
        SetTextColor(mem_dc, rgb(148, 163, 184));
        let mut rc_metrics = RECT {
            left: 26,
            top: 230,
            right: 330,
            bottom: 256,
        };
        let metrics_w = to_wide(&state.metrics_line);
        DrawTextW(mem_dc, metrics_w.as_ptr(), -1, &mut rc_metrics, DT_LEFT | DT_SINGLELINE);

        SetTextColor(mem_dc, rgb(52, 211, 153));
        let mut rc_sec = RECT {
            left: 310,
            top: 230,
            right: WIN_W - 26,
            bottom: 256,
        };
        let sec_w = to_wide("Ed25519 + SHA-256 Verified");
        DrawTextW(mem_dc, sec_w.as_ptr(), -1, &mut rc_sec, DT_RIGHT | DT_SINGLELINE);

        // Cleanup fonts
        DeleteObject(f_brand as _);
        DeleteObject(f_sub as _);
        DeleteObject(f_stage as _);
        DeleteObject(f_body as _);

        BitBlt(hdc, 0, 0, WIN_W, WIN_H, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(mem_bmp as _);
        DeleteDC(mem_dc);

        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            draw_window(hwnd);
            0
        }
        WM_APP_UPDATE => {
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_APP_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = ((lparam >> 16) & 0xffff) as i16 as i32;
            if x >= WIN_W - 48 && y <= 52 {
                DestroyWindow(hwnd);
                return 0;
            }
            // Allow dragging the frameless window by clicking anywhere in the header
            if y <= 72 {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--verify-only") {
        let state = Arc::new(Mutex::new(UiState::default()));
        let _ = GLOBAL_STATE.set(state);
        match run_install_pipeline(ptr::null_mut(), true) {
            Ok(()) => std::process::exit(0),
            Err(_) => std::process::exit(1),
        }
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(ptr::null());

        // Load embedded icon resource ID 1 (generated by winresource)
        let hicon = LoadImageW(
            hinst,
            1usize as *const u16,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE,
        );
        let _ = GLOBAL_ICON.set(hicon as usize);

        let state = Arc::new(Mutex::new(UiState::default()));
        let _ = GLOBAL_STATE.set(state);

        let class_name = to_wide("APEXrealmsWebInstallerWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: hicon as _,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: hicon as _,
        };
        RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = (screen_w - WIN_W) / 2;
        let pos_y = (screen_h - WIN_H) / 2;

        let title = to_wide("APEXrealms Installer");
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            pos_x,
            pos_y,
            WIN_W,
            WIN_H,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let hwnd_raw = hwnd as usize;
        thread::spawn(move || {
            let h = hwnd_raw as HWND;
            if let Err(err) = run_install_pipeline(h, false) {
                set_ui(h, |s| {
                    s.is_error = true;
                    s.stage_title = "تعذر إكمال التثبيت".to_string();
                    s.detail_line = err;
                    s.metrics_line = "اضغط ✕ للإغلاق وإعادة المحاولة".to_string();
                });
            }
        });

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
