//! The access token: 128 random bits, base64url, checked in constant time.

use data_encoding::BASE64URL_NOPAD;
use subtle::ConstantTimeEq;

use crate::RemoteError;

/// The length of a generated token: 16 bytes in unpadded base64url.
pub const TOKEN_LEN: usize = 22;
/// A token given in the config must be at least this long (128 bits).
pub const MIN_TOKEN_LEN: usize = TOKEN_LEN;
const MAX_TOKEN_LEN: usize = 128;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

impl Token {
    /// 16 bytes from the OS's random source.
    pub fn generate() -> Result<Self, RemoteError> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| RemoteError::Random(e.to_string()))?;
        Ok(Self(BASE64URL_NOPAD.encode(&bytes)))
    }

    /// A token from the config: base64url characters only (so it never needs
    /// escaping in a URL or the page), and at least 128 bits' worth.
    pub fn parse(s: &str) -> Result<Self, RemoteError> {
        let ok_chars = s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !ok_chars || s.len() < MIN_TOKEN_LEN || s.len() > MAX_TOKEN_LEN {
            return Err(RemoteError::BadToken);
        }
        Ok(Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `candidate` is this token. The time taken depends only on the
    /// lengths, which are not secret (a generated token is always 22 bytes).
    pub fn matches(&self, candidate: &[u8]) -> bool {
        let ours = self.0.as_bytes();
        if candidate.len() != ours.len() {
            return false;
        }
        ours.ct_eq(candidate).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_22_url_safe_chars_and_differ() {
        let a = Token::generate().unwrap();
        let b = Token::generate().unwrap();
        assert_eq!(a.as_str().len(), TOKEN_LEN);
        assert_ne!(a, b);
        assert!(Token::parse(a.as_str()).is_ok());
        let raw = BASE64URL_NOPAD.decode(a.as_str().as_bytes()).unwrap();
        assert_eq!(raw.len(), 16);
    }

    #[test]
    fn matches_only_the_exact_token() {
        let t = Token::parse("abcdefghijklmnopqrstuv").unwrap();
        assert!(t.matches(b"abcdefghijklmnopqrstuv"));
        assert!(!t.matches(b"abcdefghijklmnopqrstuw"));
        assert!(!t.matches(b"Abcdefghijklmnopqrstuv"));
        assert!(!t.matches(b"abcdefghijklmnopqrstu"));
        assert!(!t.matches(b"abcdefghijklmnopqrstuvw"));
        assert!(!t.matches(b""));
    }

    #[test]
    fn weak_or_unsafe_tokens_are_refused() {
        for bad in [
            "",
            "short",
            "abcdefghijklmnopqrstu",   // 21 chars: under 128 bits
            "abcdefghijklmnopqrstu+",  // '+' needs escaping in a query
            "abcdefghijklmnopqrstu\"", // would break out of an attribute
            "abcdefghijklmnopqrstu<",  // or into markup
            "abcdefghijklmnopqrstu v",
            &"a".repeat(129),
        ] {
            assert!(Token::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn debug_never_prints_the_token() {
        let t = Token::parse("abcdefghijklmnopqrstuv").unwrap();
        assert!(!format!("{t:?}").contains("abcdef"));
    }
}
