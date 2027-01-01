//! A small VRChat API client: sign in with the session the VRChat app already stored (see
//! [`cookies`]), read who you are and your avatars, and (behind the `upload` feature) push an
//! avatar bundle. No third-party HTTP stack — requests go through WinHTTP ([`http`]).
//!
//! The upload flow is reverse-engineered from the VRChat SDK (PLAN.md §6 D1, Phase 7); it
//! touches the user's real account, so it is gated behind `upload` and performed only on an
//! explicit action.

pub mod cookies;
pub mod digest;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
#[cfg(windows)]
pub mod http;
pub mod signature;
pub mod upload;
pub mod uploader;

pub use cookies::Cookies;

/// The API base.
pub const API: &str = "https://api.vrchat.cloud/api/1";

/// The User-Agent the VRChat client uses. The `auth` cookie from the app's jar is a
/// client-derived token and is accepted only when the request also presents as the client — the
/// generic User-Agent the API otherwise asks third parties to send yields a 400 here (confirmed
/// against a live request). It carries no personal data. This is the same value the user's
/// `openvrc` project uses for the same reason.
pub const CLIENT_USER_AGENT: &str = "VRC.Core.BestHTTP";

/// The VRChat client's build-identity headers, sent verbatim on every request.
///
/// The `auth` cookie from the app's jar is a *client-derived* token: the API rejects it
/// ("Using a client-derived token outside of client") unless the request also looks like it
/// came from the client. That means these build-identity headers plus `X-MacAddress` (the
/// `macAddress` claim of the 2FA JWT, added per-session) — without them the same cookie is a
/// 400, with them it is accepted. Values confirmed against the retail client and a live request;
/// `X-Client-Version` and `X-Unity-Version` in particular must match the shipped build (the
/// server version-gates on them), so they need updating when VRChat ships a new client.
const CLIENT_HEADERS: &[(&str, &str)] = &[
    ("X-Platform", "standalonewindows"),
    ("X-Client-Version", "2026.4.2p1-1954--Release"),
    ("X-GameServer-Version", "Release_1936"),
    ("X-Unity-Version", "6000.0.67f1-DWR"),
    ("X-Store", "steam"),
    ("X-VRC-Client-Framework", "unity"),
];

/// A signed-in user.
#[derive(Debug, Clone)]
pub struct User {
    pub id: String,
    pub display_name: String,
}

/// One of the user's avatars.
#[derive(Debug, Clone)]
pub struct Avatar {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Anyone can use it.
    pub public: bool,
    /// The bundle URL of the current build, if any (`…/file/file_xxx/<ver>/…`).
    pub asset_url: Option<String>,
}

/// An authenticated session.
#[cfg(windows)]
pub struct Session {
    cookies: Cookies,
    user_agent: String,
}

#[cfg(windows)]
impl Session {
    /// A session from the VRChat app's stored cookies.
    ///
    /// `user_agent` identifies this app to the API (VRChat rejects requests without one). Use a
    /// generic application name and version; never put the user's personal details in it.
    pub fn new(cookies: Cookies, user_agent: impl Into<String>) -> Self {
        Session {
            cookies,
            user_agent: user_agent.into(),
        }
    }

    /// Signs in from the default cookie jar, presenting as the VRChat client
    /// ([`CLIENT_USER_AGENT`]), which the client-derived `auth` cookie requires.
    pub fn from_vrchat_app() -> Result<Self, String> {
        Ok(Session::new(cookies::read_default()?, CLIENT_USER_AGENT))
    }

    fn get(&self, path: &str) -> Result<http::Response, String> {
        self.send("GET", path, None)
    }

    /// One API request with the session's cookies and the client headers.
    fn send(
        &self,
        method: &str,
        path: &str,
        json: Option<&serde_json::Value>,
    ) -> Result<http::Response, String> {
        let mut headers = vec![http::Header {
            name: "Cookie",
            value: self.cookies.header(),
        }];
        for (name, value) in CLIENT_HEADERS {
            headers.push(http::Header {
                name,
                value: (*value).to_string(),
            });
        }
        // Binds the client-derived `auth` cookie to this install; the API rejects the cookie
        // without it. See [`CLIENT_HEADERS`].
        if let Some(mac) = self.cookies.mac_address() {
            headers.push(http::Header {
                name: "X-MacAddress",
                value: mac,
            });
        }
        headers.push(http::Header {
            name: "Accept",
            value: "application/json".into(),
        });
        let body = match json {
            Some(v) => {
                headers.push(http::Header {
                    name: "Content-Type",
                    value: "application/json".into(),
                });
                serde_json::to_vec(v).map_err(|e| e.to_string())?
            }
            None => Vec::new(),
        };
        http::request(
            &self.user_agent,
            method,
            &format!("{API}{path}"),
            &headers,
            &body,
        )
    }

    /// `GET /auth/user`: who the session belongs to. This both validates the login and returns
    /// the display name.
    pub fn current_user(&self) -> Result<User, String> {
        let r = self.get("/auth/user")?;
        if r.status == 401 {
            return Err("not signed in (the VRChat session has expired; open the VRChat app and sign in again)".into());
        }
        if !r.ok() {
            return Err(api_error(&r));
        }
        let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
        // A 2FA-pending response has `requiresTwoFactorAuth` instead of a user.
        if v.get("requiresTwoFactorAuth").is_some() {
            return Err("the VRChat session needs two-factor authentication; open the VRChat app and sign in again".into());
        }
        let id = v.get("id").and_then(|x| x.as_str());
        let name = v.get("displayName").and_then(|x| x.as_str());
        match (id, name) {
            (Some(id), Some(name)) => Ok(User {
                id: id.to_string(),
                display_name: name.to_string(),
            }),
            _ => Err("unexpected /auth/user response".into()),
        }
    }

    /// The user's own avatars, newest first.
    pub fn my_avatars(&self) -> Result<Vec<Avatar>, String> {
        let r =
            self.get("/avatars?releaseStatus=all&user=me&n=100&sort=updated&order=descending")?;
        if !r.ok() {
            return Err(api_error(&r));
        }
        let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
        let arr = v.as_array().ok_or("expected an array of avatars")?;
        Ok(arr
            .iter()
            .filter_map(|a| {
                Some(Avatar {
                    id: a.get("id")?.as_str()?.to_string(),
                    name: a.get("name")?.as_str().unwrap_or("").to_string(),
                    description: a["description"].as_str().unwrap_or("").to_string(),
                    public: a["releaseStatus"] == "public",
                    asset_url: a.get("assetUrl").and_then(|x| x.as_str()).map(String::from),
                })
            })
            .collect())
    }
}

/// A readable message from an error response, without leaking request details.
#[cfg(windows)]
fn api_error(r: &http::Response) -> String {
    // VRChat errors are `{"error":{"message":"\"…\"","status_code":400}}`.
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&r.body)
        && let Some(m) = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
    {
        return format!("VRChat API error {}: {}", r.status, m.trim_matches('"'));
    }
    format!("VRChat API error {}", r.status)
}

/// The live uploader transport: real requests on the user's account.
#[cfg(all(windows, feature = "upload"))]
impl uploader::Transport for Session {
    fn api(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let r = self.send(method, path, body)?;
        if !r.ok() {
            return Err(format!("{method} {}: {}", redact_path(path), api_error(&r)));
        }
        if r.body.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&r.body)
            .map_err(|e| format!("{method} {}: bad JSON: {e}", redact_path(path)))
    }

    fn put_presigned(
        &mut self,
        url: &str,
        body: &[u8],
        content_type: Option<&str>,
        content_md5: Option<&str>,
    ) -> Result<Option<String>, String> {
        // No VRChat cookies or client headers: the URL carries its own authorization.
        let mut headers = Vec::new();
        if let Some(t) = content_type {
            headers.push(http::Header {
                name: "Content-Type",
                value: t.to_string(),
            });
        }
        if let Some(m) = content_md5 {
            headers.push(http::Header {
                name: "Content-MD5",
                value: m.to_string(),
            });
        }
        let r = http::request(&self.user_agent, "PUT", url, &headers, body)?;
        if !r.ok() {
            // The URL is a signed credential: never echo it.
            return Err(format!("storage upload failed with HTTP {}", r.status));
        }
        Ok(r.etag)
    }

    fn sleep(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// An API path for error messages, without its query (which can hold part numbers only, but
/// keep messages short).
#[cfg(all(windows, feature = "upload"))]
fn redact_path(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}
