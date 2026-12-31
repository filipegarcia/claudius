//! The certificate-failure hints: port of `lib/shared/tls-cert-hint.ts`
//! (CC 2.1.309's hint, split by cause in CC 2.1.316).
//!
//! A chain-of-trust failure has a [`CertFailureCause`]: an incomplete chain,
//! an untrusted authority, or a broken local CA (one Claudius trusts that is
//! missing its own issuer). [`cert_failure_cause`] reads it off the error,
//! or off the error on its `cause` (two levels down at most): first by one
//! of OpenSSL's codes ([`cause_of_code`]), then by a `message` in Node's /
//! OpenSSL's words for them ([`cause_of_message`], an ordered list: "unable
//! to get local issuer certificate" is tried before the bare "issuer"
//! form). An expired certificate or a hostname mismatch is not one: a CA
//! bundle can't fix those, so they keep the raw message.
//!
//! Errors are taken as the JS values the TS reads (`{code, message, cause}`
//! objects): a value that isn't an object (or array) ends the walk, and a
//! `code` or `message` that isn't a string is skipped. The message tests
//! are the TS's case-insensitive regexes; their patterns are ASCII, so JS's
//! non-Unicode `i` flag is ASCII case folding (`(?i-u)`).
//!
//! Each cause has its texts: [`tls_cert_failure_hint`] (the dictation
//! composer's one-liner), [`tls_cert_failure_log_hint`] (its server-log
//! form) and [`own_request_cert_failure_hint`] (sign-in and the profile
//! lookup). An incomplete chain to Anthropic's hosts is the proxy /
//! private-CA case for the user, so the one-liner is the untrusted-CA one
//! word for word; only the log and own-request forms add the
//! missing-intermediate (gateway) case, last.
//!
//! Two readers, because the two backends learn different things about a
//! failed handshake:
//!
//! - [`cert_failure_cause`] is the TS function over a Node-shaped error,
//!   which is what the dictation socket ([`crate::voice_tls`]) builds and
//!   what the account goldens record.
//! - [`cert_failure_cause_native`] is what [`crate::fetch::HttpsClient`]
//!   uses (account sign-in and profile lookup, R08): it walks the `reqwest`
//!   error's source chain for the certificate verifier's verdict
//!   (rustls-platform-verifier), which names no OpenSSL code, so the cause
//!   is mapped from the verdict:
//!   - `UnknownIssuer` → [`CertFailureCause::IncompleteChain`]. On macOS
//!     it is Security.framework's `errSecCreateChainFailed`: no issuer
//!     found for the last certificate (a lone leaf, or leaf + intermediate
//!     without their root), which node 22 calls
//!     `UNABLE_TO_VERIFY_LEAF_SIGNATURE` / `UNABLE_TO_GET_ISSUER_CERT_LOCALLY`
//!     for the same server. On Linux (webpki) it is every chain that leads
//!     to no trusted root, a self-signed one included (node 22:
//!     `DEPTH_ZERO_SELF_SIGNED_CERT` / `SELF_SIGNED_CERT_IN_CHAIN`, an
//!     untrusted CA); the incomplete-chain hint is the untrusted-CA text
//!     plus one sentence on a gateway's missing intermediate, so it gives
//!     the fix for either.
//!   - macOS's `errSecNotTrusted` (rustls has no variant for it: it
//!     arrives as `CertificateError::Other("“host” certificate is not
//!     trusted: -67843")`) → [`CertFailureCause::UntrustedCa`]: the chain
//!     reached a self-signed root no store trusts (a self-signed leaf, a
//!     TLS-inspecting proxy that sends its root), node 22's
//!     `DEPTH_ZERO_SELF_SIGNED_CERT` / `SELF_SIGNED_CERT_IN_CHAIN`. Another
//!     platform verdict whose message the TS message list matches takes
//!     that cause.
//!   - [`CertFailureCause::BrokenLocalCa`] never: the platform verifier
//!     takes a `NODE_EXTRA_CA_CERTS` CA that isn't self-signed as a trust
//!     anchor and connects, where node 22 fails with
//!     `UNABLE_TO_GET_ISSUER_CERT` (it wants the CA's own issuer too).
//!
//!   An expired certificate, a hostname mismatch, a bad signature or
//!   Apple's "not standards compliant" is no cause and keeps the raw
//!   message, as in TS. [`crate::fetch::FetchError::ca_trust`] carries the
//!   cause, and [`own_request_hint_for`] turns it into the hint.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// `CertFailureCause`: which chain-of-trust failure an error is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CertFailureCause {
    /// `"incomplete-chain"`: the chain stops short of a root, typically a
    /// TLS-inspecting proxy's chain or a server that leaves out an
    /// intermediate certificate.
    IncompleteChain,
    /// `"untrusted-ca"`: the chain leads to a root nothing trusts.
    UntrustedCa,
    /// `"broken-local-ca"`: a CA Claudius trusts is missing its own issuer.
    BrokenLocalCa,
}

impl CertFailureCause {
    /// The TS string.
    pub fn as_str(self) -> &'static str {
        match self {
            CertFailureCause::IncompleteChain => "incomplete-chain",
            CertFailureCause::UntrustedCa => "untrusted-ca",
            CertFailureCause::BrokenLocalCa => "broken-local-ca",
        }
    }
}

/// `CAUSE_BY_CODE`: OpenSSL / Node error codes for "the chain doesn't lead
/// to a trusted root", by cause, in the TS's order.
pub const CAUSE_BY_CODE: [(&str, CertFailureCause); 6] = [
    (
        "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
        CertFailureCause::IncompleteChain,
    ),
    (
        "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
        CertFailureCause::IncompleteChain,
    ),
    ("SELF_SIGNED_CERT_IN_CHAIN", CertFailureCause::UntrustedCa),
    ("DEPTH_ZERO_SELF_SIGNED_CERT", CertFailureCause::UntrustedCa),
    ("CERT_UNTRUSTED", CertFailureCause::UntrustedCa),
    ("UNABLE_TO_GET_ISSUER_CERT", CertFailureCause::BrokenLocalCa),
];

/// `CAUSE_BY_MESSAGE` (fixed patterns, never built from input), tried in
/// order: "unable to get local issuer certificate" before the bare
/// "issuer" form.
static CAUSE_BY_MESSAGE: LazyLock<[(Regex, CertFailureCause); 4]> = LazyLock::new(|| {
    let re = |p: &str| Regex::new(&format!("(?i-u){p}")).expect("fixed pattern");
    [
        (
            re("unable to get local issuer certificate"),
            CertFailureCause::IncompleteChain,
        ),
        (
            re("unable to verify the first certificate|unable to verify leaf signature"),
            CertFailureCause::IncompleteChain,
        ),
        (
            re("unable to get issuer certificate"),
            CertFailureCause::BrokenLocalCa,
        ),
        (
            re("self[- ]signed certificate|certificate (?:is )?(?:not )?(?:un)?trusted"),
            CertFailureCause::UntrustedCa,
        ),
    ]
});

/// The dictation hint for an incomplete chain or an untrusted CA when an
/// extra CA bundle was already in effect.
pub const HINT_EXTRA_CA_CONFIGURED: &str = "Dictation couldn't connect — certificate not trusted even with NODE_EXTRA_CA_CERTS. Check it has your proxy's CA.";
/// The same when none was.
pub const HINT_NO_EXTRA_CA: &str = "Dictation couldn't connect — certificate not trusted. Set NODE_EXTRA_CA_CERTS to your proxy's CA bundle and try again.";
/// The dictation hint for a broken local CA when an extra CA bundle was
/// already in effect.
pub const HINT_BROKEN_LOCAL_CA_CONFIGURED: &str = "Dictation couldn't connect — a CA in your NODE_EXTRA_CA_CERTS file is missing its issuer. Remove it or add its issuer.";
/// The same when none was.
pub const HINT_BROKEN_LOCAL_CA: &str = "Dictation couldn't connect — a trusted CA is missing its issuer. To fix, add its issuer to a NODE_EXTRA_CA_CERTS file.";
/// `WHERE_TO_SET`: where `NODE_EXTRA_CA_CERTS` can live for the dictation
/// socket.
pub const WHERE_TO_SET: &str =
    "It can be set in the environment or in the env block of ~/.claude/settings.json.";
/// `GATEWAY_INTERMEDIATE`: the engine's missing-intermediate cause, as the
/// gateway case.
pub const GATEWAY_INTERMEDIATE: &str = "If you point Claudius at a gateway, that server may be leaving out an intermediate certificate — it must send its full chain.";
/// `BROKEN_LOCAL_CA`: what a CA "missing its issuer" means and where to fix
/// it.
pub const BROKEN_LOCAL_CA: &str = "A CA certificate Claudius trusts (its bundled roots plus the NODE_EXTRA_CA_CERTS file) is missing its own issuer, often a leftover from a renewal: remove it from the NODE_EXTRA_CA_CERTS file or add its issuer there.";
/// `ownRequestCertFailureHint`'s proxy text: an untrusted CA's hint.
pub const OWN_REQUEST_HINT: &str = "The server's certificate isn't trusted, usually because a TLS-inspecting proxy is in the way. Start Claudius with NODE_EXTRA_CA_CERTS set to the proxy's CA bundle.";
/// `ownRequestCertFailureHint` for an incomplete chain: the proxy text plus
/// the gateway sentence.
pub const OWN_REQUEST_HINT_INCOMPLETE_CHAIN: &str = "The server's certificate isn't trusted, usually because a TLS-inspecting proxy is in the way. Start Claudius with NODE_EXTRA_CA_CERTS set to the proxy's CA bundle. Behind a gateway, it must send its full chain, intermediate certificate included.";
/// `ownRequestCertFailureHint` for a broken local CA.
pub const OWN_REQUEST_HINT_BROKEN_LOCAL_CA: &str = "A CA certificate Claudius trusts is missing its own issuer, often a leftover from a renewal. Remove it from the NODE_EXTRA_CA_CERTS file or add its issuer there, then restart Claudius.";

/// `CAUSE_BY_CODE.get(code)`.
pub fn cause_of_code(code: &str) -> Option<CertFailureCause> {
    CAUSE_BY_CODE
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, cause)| *cause)
}

/// The first of `CAUSE_BY_MESSAGE` whose pattern `message` matches.
pub fn cause_of_message(message: &str) -> Option<CertFailureCause> {
    CAUSE_BY_MESSAGE
        .iter()
        .find(|(re, _)| re.is_match(message))
        .map(|(_, cause)| *cause)
}

/// `certFailureCause(err)`: which chain-of-trust failure `err` is, `None`
/// when it isn't one. Each level's `code` goes before its `message`, and
/// both before the next level.
pub fn cert_failure_cause(err: &Value) -> Option<CertFailureCause> {
    let mut cur = Some(err);
    for _ in 0..3 {
        let v @ (Value::Object(_) | Value::Array(_)) = cur? else {
            return None;
        };
        if let Some(Value::String(code)) = v.get("code")
            && let Some(cause) = cause_of_code(code)
        {
            return Some(cause);
        }
        if let Some(Value::String(message)) = v.get("message")
            && let Some(cause) = cause_of_message(message)
        {
            return Some(cause);
        }
        cur = v.get("cause");
    }
    None
}

/// `isCaTrustFailure(err)`.
pub fn is_ca_trust_failure(err: &Value) -> bool {
    cert_failure_cause(err).is_some()
}

/// `tlsCertFailureHint(err, { extraCaConfigured })`: the composer's one-line
/// hint for a chain-of-trust failure, `None` for any other error.
pub fn tls_cert_failure_hint(err: &Value, extra_ca_configured: bool) -> Option<&'static str> {
    Some(dictation_hint_for(
        cert_failure_cause(err)?,
        extra_ca_configured,
    ))
}

/// [`tls_cert_failure_hint`] once the failure is classified.
pub fn dictation_hint_for(cause: CertFailureCause, extra_ca_configured: bool) -> &'static str {
    match (cause, extra_ca_configured) {
        (CertFailureCause::IncompleteChain | CertFailureCause::UntrustedCa, true) => {
            HINT_EXTRA_CA_CONFIGURED
        }
        (CertFailureCause::IncompleteChain | CertFailureCause::UntrustedCa, false) => {
            HINT_NO_EXTRA_CA
        }
        (CertFailureCause::BrokenLocalCa, true) => HINT_BROKEN_LOCAL_CA_CONFIGURED,
        (CertFailureCause::BrokenLocalCa, false) => HINT_BROKEN_LOCAL_CA,
    }
}

/// `tlsCertFailureLogHint(err, { extraCaConfigured })`: the server-log form,
/// the composer hint plus, when no bundle is set, where it can be, and by
/// cause the fuller explanation: the gateway case last for an incomplete
/// chain, the broken CA's before the where-to-set sentence.
pub fn tls_cert_failure_log_hint(err: &Value, extra_ca_configured: bool) -> Option<String> {
    let cause = cert_failure_cause(err)?;
    let hint = dictation_hint_for(cause, extra_ca_configured);
    let where_to_set: &[&str] = if extra_ca_configured {
        &[]
    } else {
        &[WHERE_TO_SET]
    };
    let parts: Vec<&str> = match cause {
        CertFailureCause::IncompleteChain => {
            [&[hint], where_to_set, &[GATEWAY_INTERMEDIATE]].concat()
        }
        CertFailureCause::BrokenLocalCa => [&[hint, BROKEN_LOCAL_CA], where_to_set].concat(),
        CertFailureCause::UntrustedCa => [&[hint], where_to_set].concat(),
    };
    Some(parts.join(" "))
}

/// `ownRequestCertFailureHint(err)`: for Claudius's own HTTPS requests to
/// Anthropic, which only see a `NODE_EXTRA_CA_CERTS` set in the environment.
pub fn own_request_cert_failure_hint(err: &Value) -> Option<&'static str> {
    own_request_hint_for(cert_failure_cause(err))
}

/// `ownRequestCertFailureHint` once the failure is classified, e.g. by
/// [`cert_failure_cause_native`] ([`crate::fetch::FetchError::ca_trust`]).
pub fn own_request_hint_for(cause: Option<CertFailureCause>) -> Option<&'static str> {
    Some(match cause? {
        CertFailureCause::IncompleteChain => OWN_REQUEST_HINT_INCOMPLETE_CHAIN,
        CertFailureCause::UntrustedCa => OWN_REQUEST_HINT,
        CertFailureCause::BrokenLocalCa => OWN_REQUEST_HINT_BROKEN_LOCAL_CA,
    })
}

/// The tail rustls-platform-verifier gives a macOS verdict it has no
/// variant for (`"{description}: {status}"`): `errSecNotTrusted`.
const APPLE_NOT_TRUSTED: &str = ": -67843";

/// The verifier's verdict behind a `reqwest` failure, as a cause (see the
/// module docs for the mapping). The error is wrapped several times
/// (reqwest → hyper → `io::Error` → `rustls::Error`), so the source chain
/// is walked, unwrapping `io::Error`s on the way.
pub fn cert_failure_cause_native(
    err: &(dyn std::error::Error + 'static),
) -> Option<CertFailureCause> {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    // One hop per wrapper; a handshake error is 3-5 deep.
    for _ in 0..10 {
        let e = cur?;
        if let Some(tls) = e.downcast_ref::<rustls::Error>()
            && let Some(cause) = verdict_cause(tls)
        {
            return Some(cause);
        }
        // An `io::Error`'s payload isn't its `source()` (that skips it).
        cur = match e
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
        {
            Some(inner) => Some(inner),
            None => e.source(),
        };
    }
    None
}

/// The OpenSSL / Node code for a verifier verdict, which names none itself:
/// for a chain without a trusted root the usual one of its cause (which of
/// two similar codes node 22 would give isn't known), else the one matching
/// the verdict. `None` for an error that isn't about the certificate.
pub fn cert_error_code(e: &rustls::Error) -> Option<&'static str> {
    use rustls::CertificateError as C;
    if let Some(cause) = verdict_cause(e) {
        return Some(match cause {
            CertFailureCause::IncompleteChain => "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
            CertFailureCause::UntrustedCa => "SELF_SIGNED_CERT_IN_CHAIN",
            CertFailureCause::BrokenLocalCa => "UNABLE_TO_GET_ISSUER_CERT",
        });
    }
    let rustls::Error::InvalidCertificate(verdict) = e else {
        return None;
    };
    match verdict {
        C::Expired | C::ExpiredContext { .. } => Some("CERT_HAS_EXPIRED"),
        C::NotValidYet | C::NotValidYetContext { .. } => Some("CERT_NOT_YET_VALID"),
        C::NotValidForName | C::NotValidForNameContext { .. } => {
            Some("ERR_TLS_CERT_ALTNAME_INVALID")
        }
        C::Revoked => Some("CERT_REVOKED"),
        C::BadSignature => Some("CERT_SIGNATURE_FAILURE"),
        _ => None,
    }
}

/// The cause of a verifier verdict that refused the chain for want of a
/// trusted root.
fn verdict_cause(e: &rustls::Error) -> Option<CertFailureCause> {
    match e {
        rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer) => {
            Some(CertFailureCause::IncompleteChain)
        }
        // A platform verdict rustls has no variant for, in the OS's words
        // (macOS: `errSecNotTrusted`, "certificate is not trusted"): the TS
        // message list decides, as it does for a Node message. The
        // verifier appends Apple's status code, which also holds where
        // Security.framework's wording is localized.
        rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other)) => {
            let message = other.to_string();
            cause_of_message(&message).or_else(|| {
                message
                    .ends_with(APPLE_NOT_TRUSTED)
                    .then_some(CertFailureCause::UntrustedCa)
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use CertFailureCause::{BrokenLocalCa, IncompleteChain, UntrustedCa};

    #[test]
    fn each_code_has_its_cause() {
        for (code, want) in [
            ("UNABLE_TO_VERIFY_LEAF_SIGNATURE", IncompleteChain),
            ("UNABLE_TO_GET_ISSUER_CERT_LOCALLY", IncompleteChain),
            ("SELF_SIGNED_CERT_IN_CHAIN", UntrustedCa),
            ("DEPTH_ZERO_SELF_SIGNED_CERT", UntrustedCa),
            ("CERT_UNTRUSTED", UntrustedCa),
            ("UNABLE_TO_GET_ISSUER_CERT", BrokenLocalCa),
        ] {
            assert_eq!(cert_failure_cause(&json!({"code": code})), Some(want));
        }
        for code in ["CERT_HAS_EXPIRED", "unable_to_verify_leaf_signature", ""] {
            assert_eq!(cause_of_code(code), None, "{code}");
        }
        assert_eq!(IncompleteChain.as_str(), "incomplete-chain");
        assert_eq!(UntrustedCa.as_str(), "untrusted-ca");
        assert_eq!(BrokenLocalCa.as_str(), "broken-local-ca");
    }

    /// The message list is tried in order: the "local issuer" form before
    /// the bare "issuer" one, and a message matching two patterns takes
    /// the earlier one's cause.
    #[test]
    fn the_message_list_is_ordered() {
        let cause = |m: &str| cert_failure_cause(&json!({ "message": m }));
        assert_eq!(
            cause("unable to get local issuer certificate"),
            Some(IncompleteChain)
        );
        assert_eq!(
            cause("unable to get issuer certificate"),
            Some(BrokenLocalCa)
        );
        assert_eq!(
            cause("unable to verify the first certificate"),
            Some(IncompleteChain)
        );
        assert_eq!(
            cause("Unable To Verify Leaf Signature"),
            Some(IncompleteChain)
        );
        assert_eq!(cause("self signed certificate"), Some(UntrustedCa));
        assert_eq!(cause("certificate not trusted"), Some(UntrustedCa));
        assert_eq!(
            cause("self-signed certificate; unable to get issuer certificate"),
            Some(BrokenLocalCa)
        );
        assert_eq!(
            cause("unable to get issuer certificate; unable to verify the first certificate"),
            Some(IncompleteChain)
        );
        assert_eq!(
            cause("unable to get issuer certificate; unable to get local issuer certificate"),
            Some(IncompleteChain)
        );
        assert_eq!(cause("certificate has expired"), None);
    }

    /// Per level, a known code beats the message, and both beat the next
    /// level; an unknown code doesn't stop the message test.
    #[test]
    fn code_before_message_before_cause() {
        assert_eq!(
            cert_failure_cause(&json!({
                "code": "UNABLE_TO_GET_ISSUER_CERT",
                "message": "self signed certificate",
                "cause": {"code": "UNABLE_TO_VERIFY_LEAF_SIGNATURE"},
            })),
            Some(BrokenLocalCa)
        );
        assert_eq!(
            cert_failure_cause(&json!({
                "code": "CERT_HAS_EXPIRED",
                "message": "self signed certificate",
                "cause": {"code": "UNABLE_TO_GET_ISSUER_CERT"},
            })),
            Some(UntrustedCa)
        );
        assert_eq!(
            cert_failure_cause(&json!({
                "message": "fetch failed",
                "cause": {"message": "x", "cause": {"code": "UNABLE_TO_GET_ISSUER_CERT"}},
            })),
            Some(BrokenLocalCa)
        );
    }

    #[test]
    fn the_walk_stops_after_three_levels_and_at_a_non_object() {
        assert_eq!(
            cert_failure_cause(&json!({"cause": {"cause": {"code": "CERT_UNTRUSTED"}}})),
            Some(UntrustedCa)
        );
        assert_eq!(
            cert_failure_cause(
                &json!({"cause": {"cause": {"message": "self signed certificate"}}})
            ),
            Some(UntrustedCa)
        );
        assert_eq!(
            cert_failure_cause(&json!({"cause": {"cause": {"cause": {"code": "CERT_UNTRUSTED"}}}})),
            None
        );
        assert!(!is_ca_trust_failure(&json!("self-signed certificate")));
        assert!(!is_ca_trust_failure(&json!({"code": 1, "message": null})));
        assert!(!is_ca_trust_failure(
            &json!({"cause": "UNABLE_TO_GET_ISSUER_CERT"})
        ));
        assert!(!is_ca_trust_failure(&json!(null)));
        // ASCII case folding only, as JS's non-Unicode `i`.
        assert!(!is_ca_trust_failure(
            &json!({"message": "\u{17f}elf-signed certificate"})
        ));
        assert!(!is_ca_trust_failure(
            &json!({"message": "certificate is not trus\u{0131}ed"})
        ));
        assert!(is_ca_trust_failure(
            &json!({"message": "CERTIFICATE IS NOT TRUSTED"})
        ));
    }

    /// Every text, by cause, exactly.
    #[test]
    fn the_texts_by_cause() {
        let err = |code: &str| json!({"message": "fetch failed", "cause": {"code": code}});
        let (incomplete, untrusted, broken) = (
            err("UNABLE_TO_GET_ISSUER_CERT_LOCALLY"),
            err("DEPTH_ZERO_SELF_SIGNED_CERT"),
            err("UNABLE_TO_GET_ISSUER_CERT"),
        );
        let hint = |e: &Value, c: bool| tls_cert_failure_hint(e, c);
        // The composer: an incomplete chain's is the untrusted-CA one.
        for e in [&incomplete, &untrusted] {
            assert_eq!(hint(e, false), Some(HINT_NO_EXTRA_CA));
            assert_eq!(hint(e, true), Some(HINT_EXTRA_CA_CONFIGURED));
        }
        assert_eq!(hint(&broken, false), Some(HINT_BROKEN_LOCAL_CA));
        assert_eq!(hint(&broken, true), Some(HINT_BROKEN_LOCAL_CA_CONFIGURED));
        assert_eq!(hint(&json!({"code": "CERT_HAS_EXPIRED"}), true), None);
        // Each composer text fits the one-line footer.
        for h in [
            HINT_NO_EXTRA_CA,
            HINT_EXTRA_CA_CONFIGURED,
            HINT_BROKEN_LOCAL_CA,
            HINT_BROKEN_LOCAL_CA_CONFIGURED,
        ] {
            assert!(h.encode_utf16().count() <= 120, "{h}");
        }
        // The log form.
        let log = |e: &Value, c: bool| tls_cert_failure_log_hint(e, c);
        assert_eq!(
            log(&incomplete, false).as_deref(),
            Some(format!("{HINT_NO_EXTRA_CA} {WHERE_TO_SET} {GATEWAY_INTERMEDIATE}").as_str())
        );
        assert_eq!(
            log(&incomplete, true).as_deref(),
            Some(format!("{HINT_EXTRA_CA_CONFIGURED} {GATEWAY_INTERMEDIATE}").as_str())
        );
        assert_eq!(
            log(&untrusted, false).as_deref(),
            Some(format!("{HINT_NO_EXTRA_CA} {WHERE_TO_SET}").as_str())
        );
        assert_eq!(
            log(&untrusted, true).as_deref(),
            Some(HINT_EXTRA_CA_CONFIGURED)
        );
        assert_eq!(
            log(&broken, false).as_deref(),
            Some(format!("{HINT_BROKEN_LOCAL_CA} {BROKEN_LOCAL_CA} {WHERE_TO_SET}").as_str())
        );
        assert_eq!(
            log(&broken, true).as_deref(),
            Some(format!("{HINT_BROKEN_LOCAL_CA_CONFIGURED} {BROKEN_LOCAL_CA}").as_str())
        );
        assert_eq!(log(&json!({"message": "socket hang up"}), false), None);
        // The own-request form.
        assert_eq!(
            own_request_cert_failure_hint(&incomplete),
            Some(OWN_REQUEST_HINT_INCOMPLETE_CHAIN)
        );
        assert_eq!(
            OWN_REQUEST_HINT_INCOMPLETE_CHAIN,
            format!(
                "{OWN_REQUEST_HINT} Behind a gateway, it must send its full chain, intermediate certificate included."
            )
        );
        assert_eq!(
            own_request_cert_failure_hint(&untrusted),
            Some(OWN_REQUEST_HINT)
        );
        assert_eq!(
            own_request_cert_failure_hint(&broken),
            Some(OWN_REQUEST_HINT_BROKEN_LOCAL_CA)
        );
        assert_eq!(
            own_request_cert_failure_hint(&json!({"code": "ECONNRESET"})),
            None
        );
        // The texts themselves, as the TS writes them.
        assert_eq!(
            HINT_BROKEN_LOCAL_CA,
            "Dictation couldn't connect \u{2014} a trusted CA is missing its issuer. To fix, add its issuer to a NODE_EXTRA_CA_CERTS file."
        );
        assert_eq!(
            HINT_BROKEN_LOCAL_CA_CONFIGURED,
            "Dictation couldn't connect \u{2014} a CA in your NODE_EXTRA_CA_CERTS file is missing its issuer. Remove it or add its issuer."
        );
        assert_eq!(
            GATEWAY_INTERMEDIATE,
            "If you point Claudius at a gateway, that server may be leaving out an intermediate certificate \u{2014} it must send its full chain."
        );
        assert_eq!(
            BROKEN_LOCAL_CA,
            "A CA certificate Claudius trusts (its bundled roots plus the NODE_EXTRA_CA_CERTS file) is missing its own issuer, often a leftover from a renewal: remove it from the NODE_EXTRA_CA_CERTS file or add its issuer there."
        );
        assert_eq!(
            OWN_REQUEST_HINT_BROKEN_LOCAL_CA,
            "A CA certificate Claudius trusts is missing its own issuer, often a leftover from a renewal. Remove it from the NODE_EXTRA_CA_CERTS file or add its issuer there, then restart Claudius."
        );
        assert_eq!(
            HINT_NO_EXTRA_CA,
            "Dictation couldn't connect \u{2014} certificate not trusted. Set NODE_EXTRA_CA_CERTS to your proxy's CA bundle and try again."
        );
        assert_eq!(
            HINT_EXTRA_CA_CONFIGURED,
            "Dictation couldn't connect \u{2014} certificate not trusted even with NODE_EXTRA_CA_CERTS. Check it has your proxy's CA."
        );
        assert_eq!(
            WHERE_TO_SET,
            "It can be set in the environment or in the env block of ~/.claude/settings.json."
        );
        assert_eq!(
            OWN_REQUEST_HINT,
            "The server's certificate isn't trusted, usually because a TLS-inspecting proxy is in the way. Start Claudius with NODE_EXTRA_CA_CERTS set to the proxy's CA bundle."
        );
    }

    #[test]
    fn the_classified_hint_is_the_own_request_one() {
        assert_eq!(
            own_request_hint_for(Some(IncompleteChain)),
            Some(OWN_REQUEST_HINT_INCOMPLETE_CHAIN)
        );
        assert_eq!(
            own_request_hint_for(Some(UntrustedCa)),
            Some(OWN_REQUEST_HINT)
        );
        assert_eq!(
            own_request_hint_for(Some(BrokenLocalCa)),
            Some(OWN_REQUEST_HINT_BROKEN_LOCAL_CA)
        );
        assert_eq!(own_request_hint_for(None), None);
    }

    /// The native reader finds the verifier's verdict through the wrappers.
    #[test]
    fn the_native_walk_unwraps_io_errors() {
        let tls = rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        let io = std::io::Error::other(tls);
        let outer = std::io::Error::new(std::io::ErrorKind::ConnectionAborted, io);
        assert_eq!(cert_failure_cause_native(&outer), Some(IncompleteChain));
        let expired = std::io::Error::other(rustls::Error::InvalidCertificate(
            rustls::CertificateError::Expired,
        ));
        assert_eq!(cert_failure_cause_native(&expired), None);
        let bad_signature = std::io::Error::other(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadSignature,
        ));
        assert_eq!(cert_failure_cause_native(&bad_signature), None);
        assert_eq!(
            cert_failure_cause_native(&std::io::Error::other("nope")),
            None
        );
    }

    /// macOS's verdicts arrive as `Other`, in Security.framework's words
    /// (these are the ones `tests/fetch_client.rs` gets from a self-signed
    /// certificate): only "not trusted" is a missing trust anchor, and it
    /// is the untrusted-CA one.
    #[test]
    fn the_native_walk_reads_platform_verdicts_by_their_wording() {
        let other = |m: &str| {
            std::io::Error::other(rustls::Error::InvalidCertificate(
                rustls::CertificateError::Other(rustls::OtherError(std::sync::Arc::new(
                    std::io::Error::other(m.to_owned()),
                ))),
            ))
        };
        let cause = |m: &str| cert_failure_cause_native(&other(m));
        assert_eq!(
            cause("\u{201c}localhost\u{201d} certificate is not trusted: -67843"),
            Some(UntrustedCa)
        );
        // Localized wording still carries the status code.
        assert_eq!(
            cause("O certificado \u{201c}localhost\u{201d} n\u{e3}o \u{e9} fidedigno: -67843"),
            Some(UntrustedCa)
        );
        // Another verdict in words the TS list knows takes their cause.
        assert_eq!(
            cause("unable to get local issuer certificate"),
            Some(IncompleteChain)
        );
        assert_eq!(
            cause("unable to get issuer certificate: -67843"),
            Some(BrokenLocalCa)
        );
        assert_eq!(
            cause("\u{201c}localhost\u{201d} certificate is not standards compliant: -67901"),
            None
        );
        assert_eq!(
            cause("\u{201c}localhost\u{201d} certificate has expired: -67818"),
            None
        );
        assert_eq!(cause("-67843"), None);
        let mismatch = std::io::Error::other(rustls::Error::InvalidCertificate(
            rustls::CertificateError::NotValidForName,
        ));
        assert_eq!(cert_failure_cause_native(&mismatch), None);
    }
}
