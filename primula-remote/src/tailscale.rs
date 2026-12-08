use axum::http::{HeaderMap, header, uri::Authority};
use std::{error::Error, net::IpAddr};
use url::Url;

/// Whether an address is one Tailscale assigns to devices in a tailnet.
pub(crate) fn is_tailnet_address(address: IpAddr) -> bool {
    match address {
        // 100.64.0.0/10
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            first == 100 && second & 0xc0 == 64
        }
        // fd7a:115c:a1e0::/48
        IpAddr::V6(address) => address.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// The HTTPS origin that Tailscale Serve exposes for the loopback remote server.
pub(crate) struct TailscaleOrigin {
    origin: String,
    host: String,
    port: u16,
}

impl TailscaleOrigin {
    pub(crate) fn parse(origin: &str) -> Result<Self, Box<dyn Error>> {
        let url = Url::parse(origin)?;
        let host = url.host_str().ok_or("HTTPS origin needs a hostname")?;
        if url.scheme() != "https"
            || !host.ends_with(".ts.net")
            || host == ".ts.net"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port() == Some(0)
        {
            return Err("Expected a Tailscale HTTPS origin without a path".into());
        }
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            host: host.to_owned(),
            port: url.port_or_known_default().ok_or("Missing HTTPS port")?,
        })
    }

    pub(crate) fn websocket_origin(&self) -> String {
        self.origin.replacen("https://", "wss://", 1)
    }

    /// Checks that a request arrived through Tailscale Serve for this origin.
    pub(crate) fn accepts_headers(&self, headers: &HeaderMap, require_origin: bool) -> bool {
        // These checks do not authenticate the proxy; only Serve should expose this loopback service.
        fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
            let mut values = headers.get_all(name).iter();
            let value = values.next()?.to_str().ok()?;
            if values.next().is_some() {
                return None;
            }
            Some(value)
        }
        let Some(host) = single(headers, "host")
            .filter(|value| !value.contains('@'))
            .and_then(|value| value.parse::<Authority>().ok())
        else {
            return false;
        };
        let port = match host.port() {
            Some(_) => match host.port_u16() {
                Some(port) => port,
                None => return false,
            },
            None => 443,
        };
        let origin = single(headers, "origin");
        let valid_origin = if require_origin {
            origin == Some(self.origin.as_str())
        } else {
            !headers.contains_key(header::ORIGIN) || origin == Some(self.origin.as_str())
        };
        host.host().eq_ignore_ascii_case(&self.host)
            && port == self.port
            && valid_origin
            && single(headers, "x-forwarded-proto") == Some("https")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn tailnet_addresses_are_only_tailscale_ranges() {
        for address in [
            "100.64.0.1",
            "100.127.255.254",
            "fd7a:115c:a1e0::1",
            "fd7a:115c:a1e0:ffff::1",
        ] {
            assert!(is_tailnet_address(address.parse().unwrap()), "{address}");
        }
        for address in [
            "100.63.255.255",
            "100.128.0.1",
            "192.0.2.1",
            "127.0.0.1",
            "fd7a:115c:a1e1::1",
            "2001:db8::1",
        ] {
            assert!(!is_tailnet_address(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn origin_must_be_https_and_have_no_extra_components() {
        for origin in [
            "http://host.example.ts.net",
            "https://example.com",
            "https://host.example.ts.net/path",
            "https://host.example.ts.net/?query=1",
            "https://name@host.example.ts.net",
            "https://host.example.ts.net:0",
        ] {
            assert!(TailscaleOrigin::parse(origin).is_err(), "{origin}");
        }
        let origin = TailscaleOrigin::parse("https://host.example.ts.net:8443").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::HOST,
            HeaderValue::from_static("host.example.ts.net:8443"),
        );
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://host.example.ts.net:8443"),
        );
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(origin.accepts_headers(&headers, true));
        headers.insert(
            header::HOST,
            HeaderValue::from_static("name@host.example.ts.net:8443"),
        );
        assert!(!origin.accepts_headers(&headers, true));
        headers.insert(
            header::HOST,
            HeaderValue::from_static("host.example.ts.net:999999"),
        );
        assert!(!origin.accepts_headers(&headers, true));
    }
}
