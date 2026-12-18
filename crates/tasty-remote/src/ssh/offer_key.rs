//! Automatic offers are eligible only when the local SSH profile already
//! restricts verification to a single pinned host key. Never infer the key
//! from a remote message, a discovery response, or a probe of another socket.
use super::AttachRoute;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OfferKey {
    pub destination: String,
    pub port: Option<u16>,
    pub fingerprint: String,
}

pub(super) fn pinned_identity(
    route: &AttachRoute,
) -> Option<(AttachRoute, OfferKey, tempfile::NamedTempFile)> {
    if route.verify {
        return None;
    }
    let target = &route.target;
    let (user, host) = target.destination.split_once('@')?;
    if user.is_empty()
        || host.is_empty()
        || target
            .destination
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let path = pin_path(&target.extra_options)?;
    use std::io::{Read, Write};
    let source = std::fs::File::open(path).ok()?;
    if !source.metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = String::new();
    source.take(16385).read_to_string(&mut raw).ok()?;
    if raw.len() > 16384 {
        return None;
    }
    let identity = OfferKey {
        destination: target.destination.clone(),
        port: target.ssh_port,
        fingerprint: fingerprint(&raw)?,
    };
    // SSH must actually read the same bytes that were fingerprinted. A change
    // to the profile's file during discovery cannot change this connection.
    let mut copy = tempfile::NamedTempFile::new().ok()?;
    copy.write_all(raw.as_bytes()).ok()?;
    let mut fixed = route.clone();
    let option = fixed.target.extra_options.iter_mut().find(|o| {
        o.split_once('=')
            .is_some_and(|(k, _)| k.eq_ignore_ascii_case("UserKnownHostsFile"))
    })?;
    *option = format!("UserKnownHostsFile={}", copy.path().to_str()?);
    pin_path(&fixed.target.extra_options)?;
    Some((fixed, identity, copy))
}

/// Reject ambiguous settings. OpenSSH's first-value rule means a later
/// strict option cannot repair an earlier permissive option.
fn pin_path(options: &[String]) -> Option<&std::path::Path> {
    let mut map = std::collections::HashMap::new();
    for opt in options {
        let (k, v) = opt.split_once('=')?;
        if !k.bytes().all(|b| b.is_ascii_alphabetic())
            || map.insert(k.to_ascii_lowercase(), v).is_some()
        {
            return None;
        }
    }
    for (k, v) in [
        ("stricthostkeychecking", "yes"),
        ("globalknownhostsfile", "none"),
        ("knownhostscommand", "none"),
        ("verifyhostkeydns", "no"),
        ("controlpath", "none"),
        ("updatehostkeys", "no"),
        ("hostkeyalgorithms", "ssh-ed25519"),
    ] {
        if *map.get(k)? != v {
            return None;
        }
    }
    let raw = *map.get("userknownhostsfile")?;
    if raw
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "%$\"'".contains(c))
    {
        return None;
    }
    let path = std::path::Path::new(raw);
    path.is_absolute().then_some(path)
}

fn fingerprint(raw: &str) -> Option<String> {
    let mut lines = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    let mut fields = lines.next()?.split_ascii_whitespace();
    if lines.next().is_some() || fields.next()?.starts_with('@') || fields.next()? != "ssh-ed25519"
    {
        return None;
    }
    let blob = STANDARD.decode(fields.next()?).ok()?;
    if blob.len() != 51 || !blob.starts_with(b"\0\0\0\x0bssh-ed25519\0\0\0\x20") {
        return None;
    }
    Some(format!(
        "SHA256:{}",
        STANDARD_NO_PAD.encode(Sha256::digest(blob))
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_one_plain_host_key_is_a_pin() {
        let mut bytes = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
        bytes.extend([3; 32]);
        let line = format!("host ssh-ed25519 {}", STANDARD.encode(&bytes));
        let key = fingerprint(&line).unwrap();
        assert!(key.starts_with("SHA256:"));
        assert!(fingerprint(&format!("{line}\n{line}")).is_none());
        assert!(fingerprint(&format!("@revoked {line}")).is_none());
        assert!(fingerprint("host ssh-ed25519 AA==").is_none());
    }
}
