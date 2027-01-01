//! Signing in to VRChat with the session the VRChat app already stored, off the UI thread.
//!
//! The actual request uses the [`vrchat_api`] crate and only exists on Windows (it reads the
//! app's cookie jar and talks to the API over WinHTTP); elsewhere [`sign_in`] reports that.
//! Cookie values never reach this module — only the display name and the avatars do.

use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Who the session belongs to, for display.
pub struct SignedIn {
    pub name: String,
    /// Their avatars, the latest first.
    pub avatars: Vec<Own>,
}

/// One of the user's avatars on VRChat.
#[derive(Clone, Default)]
pub struct Own {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Anyone can use it.
    pub public: bool,
}

impl Own {
    /// From VRChat's record of it.
    pub fn from_record(a: &serde_json::Value) -> Own {
        let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
        Own {
            id: text("id"),
            name: text("name"),
            description: text("description"),
            public: a["releaseStatus"] == "public",
        }
    }
}

/// The login state shown in Settings.
#[derive(Default)]
pub enum Account {
    #[default]
    SignedOut,
    /// A background sign-in is running.
    Working(Receiver<Result<SignedIn, String>>),
    SignedIn(SignedIn),
    Failed(String),
}

impl Account {
    /// Starts a sign-in on a background thread. The UI polls with [`Account::poll`]; the thread
    /// requests a repaint when it finishes so the result is shown promptly.
    pub fn start(&mut self, ctx: &egui::Context) {
        if matches!(self, Account::Working(_)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(sign_in());
            ctx.request_repaint();
        });
        *self = Account::Working(rx);
    }

    /// Moves a finished background sign-in into [`Account::SignedIn`] or [`Account::Failed`].
    pub fn poll(&mut self) {
        if let Account::Working(rx) = self {
            match rx.try_recv() {
                Ok(Ok(who)) => *self = Account::SignedIn(who),
                Ok(Err(e)) => *self = Account::Failed(e),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    *self = Account::Failed("the sign-in thread stopped unexpectedly".into());
                }
            }
        }
    }
}

/// Reads the VRChat app's session and returns who it belongs to. Windows only.
#[cfg(windows)]
fn sign_in() -> Result<SignedIn, String> {
    let session = vrchat_api::Session::from_vrchat_app()?;
    let user = session.current_user()?;
    // The avatar list is a nicety; a failure there should not fail the sign-in.
    let avatars = session.my_avatars().unwrap_or_default();
    let own = avatars.into_iter().map(|a| Own {
        id: a.id,
        name: a.name,
        description: a.description,
        public: a.public,
    });
    Ok(SignedIn {
        name: user.display_name,
        avatars: own.collect(),
    })
}

#[cfg(not(windows))]
fn sign_in() -> Result<SignedIn, String> {
    Err("signing in to VRChat is only available on Windows".into())
}
