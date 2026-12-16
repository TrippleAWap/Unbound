//! A small blocking HTTPS client over WinHTTP (no third-party HTTP/TLS crate; the `windows`
//! crate is already in the tree through wgpu's D3D12 backend). Enough for the VRChat REST API
//! and presigned S3 uploads: one request per call, the whole body held in memory.

use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

/// An HTTP response.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// The `ETag` header without its quotes (S3 returns one per uploaded part).
    pub etag: Option<String>,
}

impl Response {
    pub fn body_str(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// One header line.
pub struct Header {
    pub name: &'static str,
    pub value: String,
}

/// Owns a WinHTTP handle and closes it on drop.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Url {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

/// Splits a URL into host, port and path with WinHTTP's own parser.
fn crack(url: &str) -> Result<Url, String> {
    let w = wide(url);
    let mut c = URL_COMPONENTS {
        dwStructSize: size_of::<URL_COMPONENTS>() as u32,
        dwSchemeLength: u32::MAX,
        dwHostNameLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        dwExtraInfoLength: u32::MAX,
        ..Default::default()
    };
    // `w` includes the trailing NUL; crack only the URL characters.
    unsafe { WinHttpCrackUrl(&w[..w.len() - 1], 0, &mut c) }
        .map_err(|e| format!("bad URL {url}: {e}"))?;
    let read = |p: windows::core::PWSTR, len: u32| -> String {
        if p.is_null() || len == 0 {
            return String::new();
        }
        let slice = unsafe { std::slice::from_raw_parts(p.0, len as usize) };
        String::from_utf16_lossy(slice)
    };
    let host = read(c.lpszHostName, c.dwHostNameLength);
    let mut path = read(c.lpszUrlPath, c.dwUrlPathLength);
    path.push_str(&read(c.lpszExtraInfo, c.dwExtraInfoLength));
    if path.is_empty() {
        path.push('/');
    }
    Ok(Url {
        secure: c.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS,
        host,
        port: c.nPort,
        path,
    })
}

/// Sends one request and reads the whole response.
///
/// `user_agent` must be non-empty: the VRChat API rejects requests without one.
pub fn request(
    user_agent: &str,
    method: &str,
    url: &str,
    headers: &[Header],
    body: &[u8],
) -> Result<Response, String> {
    let u = crack(url)?;
    unsafe {
        let session = Handle(WinHttpOpen(
            PCWSTR(wide(user_agent).as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(format!("WinHttpOpen failed: {}", last_error()));
        }
        // Resolve and connect within a minute; sending and receiving an upload part may take
        // up to an hour, as the SDK allows (its 100 MB parts on a slow uplink).
        WinHttpSetTimeouts(session.0, 60_000, 60_000, 3_600_000, 3_600_000)
            .map_err(|e| format!("WinHttpSetTimeouts: {e}"))?;
        let connect = Handle(WinHttpConnect(
            session.0,
            PCWSTR(wide(&u.host).as_ptr()),
            u.port,
            0,
        ));
        if connect.0.is_null() {
            return Err(format!("WinHttpConnect failed: {}", last_error()));
        }
        let flags = if u.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(wide(method).as_ptr()),
            PCWSTR(wide(&u.path).as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err(format!("WinHttpOpenRequest failed: {}", last_error()));
        }

        if !headers.is_empty() {
            let joined: String = headers
                .iter()
                .map(|h| format!("{}: {}\r\n", h.name, h.value))
                .collect();
            let w = wide(&joined);
            WinHttpAddRequestHeaders(request.0, &w[..w.len() - 1], WINHTTP_ADDREQ_FLAG_ADD)
                .map_err(|e| format!("adding headers: {e}"))?;
        }

        let len = u32::try_from(body.len()).map_err(|_| "body too large")?;
        WinHttpSendRequest(
            request.0,
            None,
            (!body.is_empty()).then_some(body.as_ptr() as *const _),
            len,
            len,
            0,
        )
        .map_err(|e| format!("WinHttpSendRequest: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse: {e}"))?;

        let status = query_status(request.0)?;
        let etag = query_text(request.0, WINHTTP_QUERY_ETAG)
            .map(|t| t.trim_matches(|c| c == '"' || c == '\'').to_string());
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable: {e}"))?;
            if avail == 0 {
                break;
            }
            let base = out.len();
            out.resize(base + avail as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                out[base..].as_mut_ptr() as *mut _,
                avail,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData: {e}"))?;
            out.truncate(base + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok(Response {
            status,
            body: out,
            etag,
        })
    }
}

/// The numeric status line code.
unsafe fn query_status(request: *mut core::ffi::c_void) -> Result<u16, String> {
    let mut code = 0u32;
    let mut len = size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| format!("reading status code: {e}"))?;
    Ok(code as u16)
}

/// A response header as text, if present.
unsafe fn query_text(request: *mut core::ffi::c_void, info: u32) -> Option<String> {
    let mut buf = vec![0u16; 256];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            info,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    buf.truncate(len as usize / 2);
    Some(String::from_utf16_lossy(&buf))
}

fn last_error() -> String {
    windows::core::Error::from_thread().to_string()
}
