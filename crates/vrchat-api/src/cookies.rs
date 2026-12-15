//! Reading VRChat's persisted cookie jar.
//!
//! The VRChat client (a Unity app using the BestHTTP library) writes its cookies to
//! `%LOCALAPPDATA%Low\VRChat\VRChat\Cookies\Library`, a small custom-serialized file. Both the
//! session cookie (`auth`) and the two-factor cookie (`twoFactorAuth`), scoped to
//! `api.vrchat.cloud`, are stored there in plaintext. Reading them lets a user sign in to the
//! API with the session they already have in the VRChat app, instead of re-entering a password
//! and a 2FA code.
//!
//! These values are credentials: never log, print, or persist them anywhere else.
//!
//! # Format
//!
//! Little-endian. `BinaryWriter`-style strings: a 7-bit-encoded length prefix, then UTF-8.
//!
//! ```text
//! u32   format version
//! u32   cookie count
//! per cookie:
//!   u32   record version
//!   str   name
//!   str   value
//!   i64   creation date    (DateTime.ToBinary)
//!   i64   last access
//!   i64   expires
//!   i64   (registration order / url hash)
//!   u8    is-session
//!   str   domain
//!   str   path
//!   u8    is-secure
//!   u8    is-http-only
//! ```
//!
//! Verified byte-for-byte against a real jar (two cookies, `auth` and `twoFactorAuth`).

use std::path::PathBuf;

/// A VRChat API session read from the cookie jar.
#[derive(Clone)]
pub struct Cookies {
    /// The `auth` cookie (`authcookie_…`).
    pub auth: String,
    /// The `twoFactorAuth` cookie, if present (a JWT). Needed once an account has 2FA on.
    pub two_factor: Option<String>,
}

impl Cookies {
    /// The `Cookie:` header value for an API request.
    pub fn header(&self) -> String {
        let mut s = format!("auth={}", self.auth);
        if let Some(t) = &self.two_factor {
            s.push_str("; twoFactorAuth=");
            s.push_str(t);
        }
        s
    }

    /// The `macAddress` claim of the `twoFactorAuth` JWT (a 40-char hex sha1), sent as the
    /// `X-MacAddress` header.
    ///
    /// The server classifies the `auth` cookie as a client-derived token and rejects it
    /// ("Using a client-derived token outside of client") unless the request also carries the
    /// identity the token was minted for — chiefly this `X-MacAddress`, which must equal the
    /// value bound into the 2FA JWT. Confirmed against a live request.
    pub fn mac_address(&self) -> Option<String> {
        let jwt = self.two_factor.as_ref()?;
        let payload = jwt.split('.').nth(1)?;
        let json = base64url_decode(payload)?;
        let v: serde_json::Value = serde_json::from_slice(&json).ok()?;
        v.get("macAddress")?.as_str().map(str::to_owned)
    }
}

/// Decodes unpadded base64url (as used in JWT segments).
fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in s.as_bytes() {
        let v = val(c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

impl std::fmt::Debug for Cookies {
    /// Redacted: the values are credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookies")
            .field("auth", &"<redacted>")
            .field(
                "two_factor",
                &self.two_factor.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// The default jar path: `%LOCALAPPDATA%Low\VRChat\VRChat\Cookies\Library`.
///
/// `LocalLow` has no environment variable; it sits beside `%LOCALAPPDATA%` (`…\AppData\Local`)
/// as `…\AppData\LocalLow`.
pub fn default_path() -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let locallow = local.parent()?.join("LocalLow");
    Some(
        locallow
            .join("VRChat")
            .join("VRChat")
            .join("Cookies")
            .join("Library"),
    )
}

/// Reads the `auth` (and `twoFactorAuth`) cookies from the jar at `path`.
pub fn read(path: &std::path::Path) -> Result<Cookies, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&bytes)
}

/// Reads the cookies from the default jar location.
pub fn read_default() -> Result<Cookies, String> {
    let path =
        default_path().ok_or("cannot find %LOCALAPPDATA% to locate the VRChat cookie jar")?;
    if !path.exists() {
        return Err(format!(
            "no VRChat cookie jar at {} — open and sign in to the VRChat app first",
            path.display()
        ));
    }
    read(&path)
}

/// Parses the jar bytes into the `auth` and `twoFactorAuth` cookies.
pub fn parse(bytes: &[u8]) -> Result<Cookies, String> {
    let mut auth = None;
    let mut two_factor = None;
    // Primary: the structured format. A changed format should still yield the cookies via the
    // scan fallback, so a structured error is not fatal on its own.
    if let Ok(pairs) = structured(bytes) {
        for (name, value, domain) in pairs {
            take(&mut auth, &mut two_factor, &name, value, &domain);
        }
    }
    if auth.is_none() {
        for (name, value) in scan(bytes) {
            take(&mut auth, &mut two_factor, &name, value, "api.vrchat.cloud");
        }
    }
    match auth {
        Some(auth) => Ok(Cookies { auth, two_factor }),
        None => Err("no VRChat `auth` cookie in the jar — sign in to the VRChat app first".into()),
    }
}

fn take(
    auth: &mut Option<String>,
    two_factor: &mut Option<String>,
    name: &str,
    value: String,
    domain: &str,
) {
    if !domain.is_empty() && !domain.contains("vrchat") {
        return;
    }
    match name {
        "auth" if value.starts_with("authcookie_") => *auth = Some(value),
        "twoFactorAuth" if !value.is_empty() => *two_factor = Some(value),
        _ => {}
    }
}

/// The structured parse: `(name, value, domain)` per cookie.
fn structured(bytes: &[u8]) -> Result<Vec<(String, String, String)>, String> {
    let mut r = Reader { b: bytes, pos: 0 };
    let _version = r.u32()?;
    let count = r.u32()?;
    if count > 4096 {
        return Err(format!("implausible cookie count {count}"));
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let _record_version = r.u32()?;
        let name = r.string()?;
        let value = r.string()?;
        // Three DateTimes, an i64, and the is-session bool (33 bytes).
        r.skip(33)?;
        let domain = r.string()?;
        let _path = r.string()?;
        r.skip(2)?; // is-secure, is-http-only
        out.push((name, value, domain));
    }
    Ok(out)
}

/// A resilient fallback: every length-prefixed printable string in file order, so a cookie's
/// value (which immediately follows its name) can be recovered even if the record layout around
/// it changes. Pairs each recognised cookie name with the next string.
fn scan(bytes: &[u8]) -> Vec<(String, String)> {
    let mut strings: Vec<String> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let mut r = Reader { b: bytes, pos: i };
        match r.string() {
            Ok(s)
                if !s.is_empty()
                    && s.len() <= 4096
                    && s.bytes().all(|c| (0x20..0x7f).contains(&c)) =>
            {
                strings.push(s);
                i = r.pos;
            }
            _ => i += 1,
        }
    }
    let mut out = Vec::new();
    for (k, s) in strings.iter().enumerate() {
        if (s == "auth" || s == "twoFactorAuth")
            && let Some(v) = strings.get(k + 1)
        {
            out.push((s.clone(), v.clone()));
        }
    }
    out
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32, String> {
        let end = self.pos.checked_add(4).ok_or("overflow")?;
        let b = self.b.get(self.pos..end).ok_or("truncated u32")?;
        self.pos = end;
        Ok(u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn skip(&mut self, n: usize) -> Result<(), String> {
        let end = self.pos.checked_add(n).ok_or("overflow")?;
        if end > self.b.len() {
            return Err("truncated".into());
        }
        self.pos = end;
        Ok(())
    }

    /// A .NET `BinaryReader` 7-bit-encoded length, then that many UTF-8 bytes.
    fn string(&mut self) -> Result<String, String> {
        let mut len = 0usize;
        let mut shift = 0;
        loop {
            let byte = *self.b.get(self.pos).ok_or("truncated length")?;
            self.pos += 1;
            if shift >= 35 {
                return Err("length too long".into());
            }
            len |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        let end = self.pos.checked_add(len).ok_or("overflow")?;
        let b = self.b.get(self.pos..end).ok_or("truncated string")?;
        self.pos = end;
        String::from_utf8(b.to_vec()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a jar the way the client writes one, to parse back.
    fn jar(cookies: &[(&str, &str, &str)]) -> Vec<u8> {
        fn write_str(out: &mut Vec<u8>, s: &str) {
            let mut len = s.len();
            loop {
                let mut byte = (len & 0x7f) as u8;
                len >>= 7;
                if len != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if len == 0 {
                    break;
                }
            }
            out.extend_from_slice(s.as_bytes());
        }
        let mut out = Vec::new();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(cookies.len() as u32).to_le_bytes());
        for (name, value, domain) in cookies {
            out.extend_from_slice(&1u32.to_le_bytes());
            write_str(&mut out, name);
            write_str(&mut out, value);
            out.extend_from_slice(&[0u8; 33]); // dates + is-session
            write_str(&mut out, domain);
            write_str(&mut out, "/");
            out.extend_from_slice(&[0u8, 1u8]); // secure, http-only
        }
        out
    }

    #[test]
    fn reads_both_cookies() {
        let bytes = jar(&[
            ("auth", "authcookie_abc-123", "api.vrchat.cloud"),
            ("twoFactorAuth", "eyJhbGci.payload.sig", "api.vrchat.cloud"),
        ]);
        let c = parse(&bytes).unwrap();
        assert_eq!(c.auth, "authcookie_abc-123");
        assert_eq!(c.two_factor.as_deref(), Some("eyJhbGci.payload.sig"));
        assert_eq!(
            c.header(),
            "auth=authcookie_abc-123; twoFactorAuth=eyJhbGci.payload.sig"
        );
    }

    #[test]
    fn long_value_uses_two_byte_length() {
        let jwt = "e".repeat(380);
        let bytes = jar(&[
            ("auth", "authcookie_x", "api.vrchat.cloud"),
            ("twoFactorAuth", &jwt, "api.vrchat.cloud"),
        ]);
        let c = parse(&bytes).unwrap();
        assert_eq!(c.two_factor.as_deref(), Some(jwt.as_str()));
    }

    #[test]
    fn scan_recovers_from_a_changed_middle() {
        // A jar whose record layout we do not recognise: structured parse desyncs, but the
        // name→value scan still finds the cookies.
        let mut bytes = jar(&[("auth", "authcookie_scan", "api.vrchat.cloud")]);
        // Corrupt the count so the structured parse yields nothing usable.
        bytes[4] = 9;
        let c = parse(&bytes).unwrap();
        assert_eq!(c.auth, "authcookie_scan");
    }

    #[test]
    fn missing_auth_is_an_error() {
        let bytes = jar(&[("twoFactorAuth", "eyJ.a.b", "api.vrchat.cloud")]);
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn mac_address_from_jwt_claim() {
        // header.payload.sig with payload = {"macAddress":"abc123","userId":"usr_x"}.
        fn b64url(bytes: &[u8]) -> String {
            const T: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut out = String::new();
            for c in bytes.chunks(3) {
                let n = (u32::from(c[0]) << 16)
                    | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                    | u32::from(*c.get(2).unwrap_or(&0));
                for i in 0..=c.len() {
                    out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                }
            }
            out
        }
        let payload = b64url(br#"{"macAddress":"deadbeef0123","userId":"usr_x"}"#);
        let jwt = format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig");
        let c = Cookies {
            auth: "authcookie_x".into(),
            two_factor: Some(jwt),
        };
        assert_eq!(c.mac_address().as_deref(), Some("deadbeef0123"));
    }

    #[test]
    fn mac_address_none_without_two_factor() {
        let c = Cookies {
            auth: "authcookie_x".into(),
            two_factor: None,
        };
        assert_eq!(c.mac_address(), None);
    }

    #[test]
    fn debug_redacts() {
        let c = Cookies {
            auth: "authcookie_secret".into(),
            two_factor: Some("jwt".into()),
        };
        let s = format!("{c:?}");
        assert!(!s.contains("secret") && !s.contains("jwt"), "{s}");
    }
}
