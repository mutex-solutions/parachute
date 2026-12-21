// SPDX-License-Identifier: MIT
// Adapted from agent-sh/computer-use-linux 7767c18, src/atspi_tree.rs
// (EditableTextSetOutcome, readback_within, text_readback_matches,
// unicode_scalar_/utf16_text_readback_matches, verify_editable_text_contents),
// Copyright (c) 2026 Avi Fenesh. Rewritten onto raw zbus proxies.
// See NOTICE at the repository root.

//! After `SetTextContents`, read the text back to see whether it took.
//!
//! A backend-side fast check that goes into the action log; the runtime's
//! fresh read stays the evidence. Toolkits disagree on what an offset
//! counts (GTK: Unicode scalars, Qt and Chromium: UTF-16 units), so the
//! comparison is by scalars when the character count matches the scalar
//! count, otherwise by UTF-16 units.
use std::future::Future;
use std::time::Duration;
use tokio::time::{Instant, sleep_until, timeout_at};
use zbus::Proxy;

const READ_CHUNK_UNITS: usize = 4096;
pub const VERIFY_TIMEOUT: Duration = Duration::from_secs(1);
const VERIFY_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Verified,
    /// A password field: never read back.
    PasswordUnverifiable,
    ReadbackFailed,
    ReadbackTimedOut,
    /// Still different when the deadline passed.
    MismatchAfterDeadline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadError {
    Failed,
    TimedOut,
}

impl From<ReadError> for Outcome {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Failed => Outcome::ReadbackFailed,
            ReadError::TimedOut => Outcome::ReadbackTimedOut,
        }
    }
}

async fn within<T, E>(deadline: Instant, read: impl Future<Output = Result<T, E>>) -> Result<T, ReadError> {
    timeout_at(deadline, read)
        .await
        .map_err(|_| ReadError::TimedOut)?
        .map_err(|_| ReadError::Failed)
}

async fn get_text(
    text: &Proxy<'_>,
    start: usize,
    end: usize,
    deadline: Instant,
) -> Result<String, ReadError> {
    within(
        deadline,
        text.call::<_, _, String>("GetText", &(start as i32, end as i32)),
    )
    .await
}

async fn matches(text: &Proxy<'_>, requested: &str, deadline: Instant) -> Result<bool, ReadError> {
    let count: i32 = within(deadline, text.get_property::<i32>("CharacterCount")).await?;
    if count < 0 {
        return Err(ReadError::Failed);
    }
    if count as usize == requested.chars().count() {
        return scalars_match(text, requested, deadline).await;
    }
    let units: Vec<u16> = requested.encode_utf16().collect();
    if count as usize != units.len() {
        return Ok(false);
    }
    utf16_matches(text, &units, deadline).await
}

/// Offsets counted in Unicode scalars.
async fn scalars_match(text: &Proxy<'_>, requested: &str, deadline: Instant) -> Result<bool, ReadError> {
    let chars: Vec<char> = requested.chars().collect();
    let mut offset = 0;
    while offset < chars.len() {
        let end = (offset + READ_CHUNK_UNITS).min(chars.len());
        let chunk = get_text(text, offset, end, deadline).await?;
        if !chunk.chars().eq(chars[offset..end].iter().copied()) {
            return Ok(false);
        }
        offset = end;
    }
    Ok(true)
}

/// Offsets counted in UTF-16 units; a chunk never splits a surrogate pair.
async fn utf16_matches(text: &Proxy<'_>, units: &[u16], deadline: Instant) -> Result<bool, ReadError> {
    let mut offset = 0;
    while offset < units.len() {
        let mut end = (offset + READ_CHUNK_UNITS).min(units.len());
        if end < units.len() && (0xD800..=0xDBFF).contains(&units[end - 1]) {
            end -= 1;
        }
        let chunk = get_text(text, offset, end, deadline).await?;
        if !chunk.encode_utf16().eq(units[offset..end].iter().copied()) {
            return Ok(false);
        }
        offset = end;
    }
    Ok(true)
}

/// Poll the `org.a11y.atspi.Text` proxy every 50 ms for up to 1 s until it
/// reads `requested`.
pub async fn verify(text: &Proxy<'_>, is_password: bool, requested: &str) -> Outcome {
    if is_password {
        return Outcome::PasswordUnverifiable;
    }
    let deadline = Instant::now() + VERIFY_TIMEOUT;
    loop {
        match matches(text, requested, deadline).await {
            Ok(true) => return Outcome::Verified,
            Ok(false) => {}
            Err(e) => return e.into(),
        }
        let now = Instant::now();
        if now >= deadline {
            return Outcome::MismatchAfterDeadline;
        }
        sleep_until((now + VERIFY_INTERVAL).min(deadline)).await;
        if Instant::now() >= deadline {
            return Outcome::MismatchAfterDeadline;
        }
    }
}
