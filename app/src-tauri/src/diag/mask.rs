//! What must not be in a log or in the report. tauri-kit's `diag-log` masks by key names (`auth_key`, `password`,
//! `secret`, ...) and by known token formats (`tskey-`, `privkey:`, Tailscale's sign-in links). This adds what only
//! Pinohub knows: the secrets themselves (an auth key of another control server has no known format), the tailnet's
//! other keys, and what is under another control server's URL (its sign-in links, in whatever form).

use tauri_plugin_diag::diag_log::REDACTED;

/// Shorter values are not masked by value: they would blank unrelated text.
const MIN_SECRET_BYTES: usize = 4;

const KEY_PREFIXES: [&str; 6] = [
    "nodekey:",
    "privkey:",
    "mkey:",
    "discokey:",
    "nlpub:",
    "chalpub:",
];

/// `text` with `secrets`, keys and sign-in links replaced, and what follows any of `control_urls` + `/`. For whole
/// lines: a cut secret does not match.
pub fn mask(text: &str, secrets: &[String], control_urls: &[String]) -> String {
    let mut known: Vec<&str> = secrets
        .iter()
        .map(|s| s.trim())
        .filter(|s| s.len() >= MIN_SECRET_BYTES)
        .collect();
    // The longer first: a secret that holds another is replaced whole
    known.sort_unstable_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_owned();
    for secret in known {
        out = out.replace(secret, REDACTED);
    }
    for prefix in KEY_PREFIXES {
        out = after(&out, prefix, |c| {
            c.is_ascii_alphanumeric() || "+/=_-".contains(c)
        });
    }
    for url in control_urls {
        let url = url.trim().trim_end_matches('/');
        if url.contains("://") {
            out = after(&out, &format!("{url}/"), |c| {
                !c.is_whitespace() && !"\"'<>\\".contains(c)
            });
        }
    }
    // headscale's sign-in link: `<control url>/register/<key>`, also when its URL is not the one set here
    after(&out, "/register/", |c| {
        !c.is_whitespace() && !"\"'<>?#\\".contains(c)
    })
}

/// Replaces what follows each `marker`, as far as `part` says it belongs to the value.
fn after(text: &str, marker: &str, part: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let start = at + marker.len();
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        if end > 0 && !rest.starts_with(REDACTED) {
            out.push_str(REDACTED);
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_secrets_are_masked_wherever_they_are() {
        let secrets = vec!["0123456789abcdef".into(), "s3cr3t-of-the-api".into()];
        let text = "up with 0123456789abcdef, again: [0123456789abcdef]\nBearer s3cr3t-of-the-api";
        let masked = mask(text, &secrets, &[]);
        assert!(!masked.contains("0123456789abcdef"), "{masked}");
        assert!(!masked.contains("s3cr3t"), "{masked}");
        assert!(masked.contains("up with [REDACTED], again: [[REDACTED]]"));
    }

    #[test]
    fn a_short_or_empty_value_blanks_nothing() {
        let text = "port 1081 of a PC";
        assert_eq!(
            mask(
                text,
                &[String::new(), "a".into(), "108".into()],
                &[String::new(), "https://".into()]
            ),
            text
        );
    }

    #[test]
    fn the_tailnets_keys_and_sign_in_links_are_masked() {
        let text = "peer nodekey:0a1b2c3d privkey:ffff mkey:abcd discokey:ee11\n\
                    visit https://hs.example/register/nodekey:0a1b2c3d or https://hs.example/register/Xy_12-ab now";
        let masked = mask(text, &[], &[]);
        for secret in ["0a1b2c3d", "ffff", "abcd", "ee11", "Xy_12-ab"] {
            assert!(!masked.contains(secret), "{secret} in {masked}");
        }
        assert!(masked.contains("nodekey:[REDACTED] privkey:[REDACTED]"));
        assert!(masked.contains("https://hs.example/register/[REDACTED] now"));
        // Twice is the same as once
        assert_eq!(mask(&masked, &[], &[]), masked);
    }

    #[test]
    fn what_is_under_the_control_server_set_here_is_masked() {
        let servers = vec!["https://hs.example:8443/".to_owned()];
        let text = "control: https://hs.example:8443/oidc/start?state=Zq93kd, https://hs.example:8443/a1b2c3\n\
                    Get \"https://hs.example:8443/key?v=115\": timeout; https://hs.example:8443 and https://other.example/docs";
        let masked = mask(text, &[], &servers);
        for secret in ["Zq93kd", "a1b2c3", "key?v=115", "oidc"] {
            assert!(!masked.contains(secret), "{secret} in {masked}");
        }
        // The server's own address stays: it tells what was asked
        assert!(masked.contains("Get \"https://hs.example:8443/[REDACTED]\": timeout"));
        assert!(masked.contains("https://hs.example:8443 and https://other.example/docs"));
        assert_eq!(mask(&masked, &[], &servers), masked);
    }
}
