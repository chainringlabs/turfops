//! Reading a response no further than a cap (WX-SRC-REQ-008).

/// Why a body was not returned.
#[derive(Debug)]
pub enum Unread {
    /// Declared or found to be over `cap` bytes; `seen` is the declared length, or how
    /// much had arrived when reading stopped.
    TooLarge {
        cap: usize,
        seen: u64,
    },
    Transport(reqwest::Error),
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unread::TooLarge { cap, seen } => {
                write!(
                    f,
                    "the response is over its {cap}-byte cap ({seen} bytes seen)"
                )
            }
            Unread::Transport(error) => write!(f, "{error}"),
        }
    }
}

/// The body of `response`, unless it is over `cap` bytes: a declared length over the cap
/// is refused unread, and an undeclared body stops being read once it passes the cap.
// @spec WX-SRC-REQ-008
pub async fn read_capped(mut response: reqwest::Response, cap: usize) -> Result<Vec<u8>, Unread> {
    if let Some(declared) = response.content_length() {
        if declared > cap as u64 {
            return Err(Unread::TooLarge {
                cap,
                seen: declared,
            });
        }
    }
    let mut body = Vec::new();
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|error| Unread::Transport(error.without_url()))?;
        let Some(chunk) = chunk else {
            return Ok(body);
        };
        if body.len() + chunk.len() > cap {
            let seen = (body.len() + chunk.len()) as u64;
            return Err(Unread::TooLarge { cap, seen });
        }
        body.extend_from_slice(&chunk);
    }
}

/// Follows a redirect only within the scheme, host and port first asked, and only so many
/// in a row; any other redirect is handed back as the response it is.
// @spec WX-SRC-REQ-007
pub fn same_origin_redirects(limit: usize) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        let within = attempt
            .previous()
            .first()
            .is_some_and(|asked| asked.origin() == attempt.url().origin());
        if within && attempt.previous().len() <= limit {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

#[cfg(test)]
mod tests;
