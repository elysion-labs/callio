//! Links that carry everything needed to join a server.

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::Fingerprint;

const SCHEME: &str = "callio://";

/// An invite: `callio://HOST:PORT/CODE#FINGERPRINT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Host and port.
    pub server: String,
    /// The certificate to trust.
    pub fingerprint: Fingerprint,
    /// The invite or the setup code. Empty in a link that only shows the way.
    pub code: String,
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            server,
            fingerprint,
            code,
        } = self;
        write!(f, "{SCHEME}{server}/{code}#{fingerprint}")
    }
}

/// The text is not a whole Callio link.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("not a whole Callio link")]
pub struct ParseLinkError;

impl FromStr for Link {
    type Err = ParseLinkError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // Messengers may break a long link into lines.
        let text: String = text.split_whitespace().collect();
        let rest = text.strip_prefix(SCHEME).ok_or(ParseLinkError)?;
        let (rest, fingerprint) = rest.split_once('#').ok_or(ParseLinkError)?;
        let (server, code) = rest.split_once('/').ok_or(ParseLinkError)?;
        if server.is_empty() {
            return Err(ParseLinkError);
        }
        Ok(Self {
            server: server.to_owned(),
            fingerprint: fingerprint.parse().map_err(|_| ParseLinkError)?,
            code: code.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip_also_when_broken_into_lines() {
        let link = Link {
            server: "[::1]:7340".into(),
            fingerprint: "ab".repeat(32).parse().unwrap(),
            code: "7KQ2-XM9P-4TRD".into(),
        };
        let text = link.to_string();
        assert_eq!(text.parse(), Ok(link.clone()));
        let (start, end) = text.split_at(30);
        assert_eq!(format!(" {start}\n{end} ").parse(), Ok(link.clone()));
        let bare = Link {
            code: String::new(),
            ..link
        };
        assert_eq!(bare.to_string().parse(), Ok(bare));
    }

    #[test]
    fn rejects_incomplete_links() {
        let fingerprint = "ab".repeat(32);
        for text in [
            String::new(),
            format!("https://host/code#{fingerprint}"),
            format!("callio://host#{fingerprint}"),
            format!("callio:///code#{fingerprint}"),
            "callio://host/code#abab".to_owned(),
        ] {
            assert_eq!(text.parse::<Link>(), Err(ParseLinkError), "{text}");
        }
    }
}
