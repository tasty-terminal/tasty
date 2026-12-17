//! 설정에 적힌 hub 주소의 검사.

use std::net::IpAddr;

use reqwest::Url;
use thiserror::Error;

/// 검사를 통과한 hub 주소. 경로 없는 출처(`https://host[:port]`)다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubAddress(Url);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AddressError {
    #[error("not a web address")]
    NotUrl,
    /// 암호화하지 않은 주소는 이 컴퓨터일 때만 받는다.
    #[error("only https is allowed, except for this computer")]
    NotSecure,
    #[error("the address must be only a scheme, a host and an optional port")]
    NotOrigin,
}

impl HubAddress {
    /// 빈 값은 hub를 쓰지 않는다는 뜻이라 `None`이다.
    pub fn parse(text: &str) -> Result<Option<Self>, AddressError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let url = Url::parse(text).map_err(|_| AddressError::NotUrl)?;
        match url.scheme() {
            "https" if url.host().is_some() => {}
            "http" if is_this_computer(&url) => {}
            "http" => return Err(AddressError::NotSecure),
            _ => return Err(AddressError::NotUrl),
        }
        let bare = url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if !bare {
            return Err(AddressError::NotOrigin);
        }
        Ok(Some(Self(url)))
    }

    /// 설치 기록에 적는 값. 끝에 `/`가 없다.
    pub fn origin(&self) -> String {
        self.0.origin().ascii_serialization()
    }

    /// `segments`를 경로 조각으로 이은 주소. 조각 안의 `/` 같은 글자는 인코딩된다.
    pub(crate) fn join(&self, segments: &[&str]) -> Url {
        let mut url = self.0.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.clear().extend(segments);
        }
        url
    }
}

fn is_this_computer(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_and_this_computer() {
        for (text, origin) in [
            ("https://hub.example.test", "https://hub.example.test"),
            (" https://hub.example.test/ ", "https://hub.example.test"),
            ("http://localhost:4321", "http://localhost:4321"),
            ("http://127.0.0.1:8080/", "http://127.0.0.1:8080"),
            ("http://[::1]:8080", "http://[::1]:8080"),
        ] {
            let address = HubAddress::parse(text).expect(text).expect(text);
            assert_eq!(address.origin(), origin);
        }
    }

    #[test]
    fn an_empty_value_turns_the_hub_off() {
        assert_eq!(HubAddress::parse(""), Ok(None));
        assert_eq!(HubAddress::parse("  "), Ok(None));
    }

    #[test]
    fn refuses_other_addresses() {
        for (text, error) in [
            ("hub.example.test", AddressError::NotUrl),
            ("file:///etc/passwd", AddressError::NotUrl),
            ("http://hub.example.test", AddressError::NotSecure),
            ("http://localhost.example.test", AddressError::NotSecure),
            ("https://hub.example.test/path", AddressError::NotOrigin),
            ("https://hub.example.test/?a=b", AddressError::NotOrigin),
            ("https://user@hub.example.test", AddressError::NotOrigin),
        ] {
            assert_eq!(HubAddress::parse(text), Err(error), "{text}");
        }
    }

    #[test]
    fn a_segment_cannot_leave_its_place() {
        let address = HubAddress::parse("https://hub.example.test")
            .expect("valid")
            .expect("not empty");
        assert_eq!(
            address.join(&["api", "a/../b?c"]).as_str(),
            "https://hub.example.test/api/a%2F..%2Fb%3Fc"
        );
    }
}
