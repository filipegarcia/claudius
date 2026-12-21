//! A failed browser sign-in's error and how it's drawn (CC 2.1.330): the
//! `POST /api/accounts/oauth` `complete` refusal with the on-hold notice's
//! vetted `appealUrl` ([`OAuthError`]), and `SignInErrorText`
//! (`components/accounts/SignInErrorText.tsx`), which links that URL where
//! it appears in the message ([`sign_in_error_parts`]).
//!
//! Shared by the Account page's Add form (page.tsx:776-777, :1343) and the
//! welcome page's sign-in (claudius-workspaces-ui, `WelcomeSplash.tsx`).

/// A failed `POST /api/accounts/oauth` `complete` answer: the error message,
/// plus the vetted `appealUrl` when the account is on hold (CC 2.1.330).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthError {
    pub message: String,
    pub appeal_url: Option<String>,
}

impl OAuthError {
    pub fn new(message: impl Into<String>) -> Self {
        OAuthError {
            message: message.into(),
            appeal_url: None,
        }
    }

    pub fn with_appeal(message: impl Into<String>, appeal_url: impl Into<String>) -> Self {
        OAuthError {
            message: message.into(),
            appeal_url: Some(appeal_url.into()),
        }
    }
}

impl From<String> for OAuthError {
    fn from(message: String) -> Self {
        OAuthError::new(message)
    }
}

impl From<&str> for OAuthError {
    fn from(message: &str) -> Self {
        OAuthError::new(message)
    }
}

/// How `SignInErrorText` (`components/accounts/SignInErrorText.tsx`) splits a
/// sign-in error message: when `appeal_url` passes
/// [`claudius_core::account_oauth::account_on_hold_appeal_url`] and appears in
/// `message`, the URL is linked in place; otherwise the whole message renders
/// as plain text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInErrorParts<'a> {
    Plain(&'a str),
    WithAppeal {
        prefix: &'a str,
        appeal_url: &'a str,
        suffix: &'a str,
    },
}

pub fn sign_in_error_parts<'a>(
    message: &'a str,
    appeal_url: Option<&'a str>,
) -> SignInErrorParts<'a> {
    if let Some(url) = appeal_url
        && !url.is_empty()
        && claudius_core::account_oauth::account_on_hold_appeal_url(Some(url)) == url
        && let Some(at) = message.find(url)
    {
        return SignInErrorParts::WithAppeal {
            prefix: &message[..at],
            appeal_url: url,
            suffix: &message[at + url.len()..],
        };
    }
    SignInErrorParts::Plain(message)
}
