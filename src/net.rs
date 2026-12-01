use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr;
use std::time::Instant;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

struct WinHttpHandle(*mut core::ffi::c_void);
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    let (https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported URL scheme: {trimmed}"));
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            let port_num: u16 = p.parse().map_err(|_| "Invalid port")?;
            (h.to_string(), port_num)
        }
        _ => (authority.to_string(), if https { 443 } else { 80 }),
    };

    if host.is_empty() {
        return Err("Empty host in URL".to_string());
    }

    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_request(
    parsed: &ParsedUrl,
    connect_timeout_ms: i32,
    recv_timeout_ms: i32,
) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u32, u64), String> {
    unsafe {
        let ua = to_wide("APEXrealms-WebInstaller/1.0");
        let h_session = WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let session = WinHttpHandle(h_session);

        WinHttpSetTimeouts(
            session.0,
            connect_timeout_ms,
            connect_timeout_ms,
            15_000,
            recv_timeout_ms,
        );

        let host_w = to_wide(&parsed.host);
        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
        if h_connect.is_null() {
            return Err(format!("تعذر الاتصال بـ {}", parsed.host));
        }
        let connect = WinHttpHandle(h_connect);

        let verb_w = to_wide("GET");
        let path_w = to_wide(&parsed.path);
        let flags = if parsed.https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            flags,
        );
        if h_req.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let request = WinHttpHandle(h_req);

        let ok_send = WinHttpSendRequest(
            request.0,
            ptr::null(),
            0,
            ptr::null(),
            0,
            0,
            0,
        );
        if ok_send == 0 {
            return Err(format!("فشل الاتصال بالسيرفر {}", parsed.host));
        }

        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return Err(format!("لم يرد السيرفر {}", parsed.host));
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status_code as *mut u32 as *mut core::ffi::c_void,
            &mut status_len,
            ptr::null_mut(),
        );

        // Query Content-Length as string (handles >4GB cleanly)
        let mut cl_buf = [0u16; 64];
        let mut cl_bytes = (cl_buf.len() * 2) as u32;
        let content_length = if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            ptr::null(),
            cl_buf.as_mut_ptr() as *mut core::ffi::c_void,
            &mut cl_bytes,
            ptr::null_mut(),
        ) != 0
        {
            let chars = (cl_bytes as usize) / 2;
            String::from_utf16_lossy(&cl_buf[..chars])
                .trim()
                .parse::<u64>()
                .unwrap_or(0)
        } else {
            0
        };

        Ok((session, connect, request, status_code, content_length))
    }
}

pub fn http_get_text(url: &str, timeout_ms: i32) -> Result<String, String> {
    let parsed = parse_url(url)?;
    let (_s, _c, req, status, _cl) = open_request(&parsed, timeout_ms, timeout_ms)?;
    if status != 200 {
        return Err(format!("HTTP {status} from {url}"));
    }

    let mut out = Vec::with_capacity(8192);
    let mut buf = [0u8; 8192];
    loop {
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return Err("فشل قراءة رد السيرفر".to_string());
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > 2 * 1024 * 1024 {
            return Err("حجم ملف الإعدادات كبير بشكل غير طبيعي".to_string());
        }
    }

    let text = String::from_utf8(out).map_err(|_| "ترميز UTF-8 غير صالح".to_string())?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

pub struct DownloadResult {
    pub bytes_written: u64,
    pub sha256_hex: String,
}

pub fn download_file_with_sha256<F>(
    url: &str,
    dest_path: &Path,
    expected_size: u64,
    mut on_progress: F,
) -> Result<DownloadResult, String>
where
    F: FnMut(u64, u64, f64),
{
    let parsed = parse_url(url)?;
    let (_s, _c, req, status, content_length) = open_request(&parsed, 8_000, 60_000)?;
    if status != 200 {
        return Err(format!("السيرفر أعاد خطأ HTTP {status} أثناء التنزيل"));
    }

    let total = if content_length > 0 {
        content_length
    } else {
        expected_size
    };

    let mut file = File::create(dest_path)
        .map_err(|e| format!("تعذر إنشاء الملف المؤقت للتنزيل: {e}"))?;

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    loop {
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return Err("انقطع الاتصال أثناء تنزيل اللانشر".to_string());
        }
        if read == 0 {
            break;
        }
        let slice = &buf[..read as usize];
        file.write_all(slice)
            .map_err(|e| format!("فشل كتابة الملف على القرص: {e}"))?;
        hasher.update(slice);
        downloaded += read as u64;

        if last_emit.elapsed().as_millis() >= 80 || (total > 0 && downloaded >= total) {
            let elapsed = started.elapsed().as_secs_f64().max(0.05);
            let mbps = (downloaded as f64 / (1024.0 * 1024.0)) / elapsed;
            on_progress(downloaded, total, mbps);
            last_emit = Instant::now();
        }
    }

    file.flush()
        .map_err(|e| format!("فشل إنهاء حفظ الملف: {e}"))?;

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", b);
    }

    Ok(DownloadResult {
        bytes_written: downloaded,
        sha256_hex: hex,
    })
}
