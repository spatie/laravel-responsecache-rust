//! Built-in dynamic response replacements.

use laravel::session::Session;

use crate::extensions::{CachedResponse, Replacer};

/// Replace every occurrence of the session's CSRF token before storage and on replay.
/// Uses the current request's native session, not the session that populated the cache.
#[derive(Debug)]
pub struct CsrfTokenReplacer;

const PLACEHOLDER: &[u8] = b"<laravel-responsecache-csrf-token-here>";

impl Replacer for CsrfTokenReplacer {
    fn prepare(
        &self,
        response: &mut CachedResponse,
        session: Option<&Session>,
    ) -> laravel::Result<()> {
        if let Some(session) = session {
            replace_all(&mut response.body, session.token().as_bytes(), PLACEHOLDER);
        }
        Ok(())
    }

    fn replace(
        &self,
        response: &mut CachedResponse,
        session: Option<&Session>,
    ) -> laravel::Result<()> {
        if let Some(session) = session {
            replace_all(&mut response.body, PLACEHOLDER, session.token().as_bytes());
        }
        Ok(())
    }
}

fn replace_all(body: &mut Vec<u8>, needle: &[u8], replacement: &[u8]) {
    if needle.is_empty()
        || replacement.is_empty()
        || !body.windows(needle.len()).any(|part| part == needle)
    {
        return;
    }
    let mut replaced = Vec::with_capacity(body.len());
    let mut remaining = body.as_slice();
    while let Some(index) = remaining
        .windows(needle.len())
        .position(|part| part == needle)
    {
        replaced.extend_from_slice(&remaining[..index]);
        replaced.extend_from_slice(replacement);
        remaining = &remaining[index + needle.len()..];
    }
    replaced.extend_from_slice(remaining);
    *body = replaced;
}
