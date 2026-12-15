//! Signing in to VRChat with the session the VRChat app already stored, off the UI thread.
//!
//! The actual request uses the [`vrchat_api`] crate and only exists on Windows (it reads the
//! app's cookie jar and talks to the API over WinHTTP); elsewhere [`sign_in`] reports that.
//! Cookie values never reach this module — only the display name, id and avatar count do.

use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Who the session belongs to, for display.
pub struct SignedIn {
    pub name: String,
    pub avatars: usize,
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
    let avatars = session.my_avatars().map(|a| a.len()).unwrap_or(0);
    Ok(SignedIn {
        name: user.display_name,
        avatars,
    })
}

#[cfg(not(windows))]
fn sign_in() -> Result<SignedIn, String> {
    Err("signing in to VRChat is only available on Windows".into())
}
