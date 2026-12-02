//! Keeps plugin requests off the server's own network: loopback, private ranges, link-local
//! addresses such as cloud metadata services, and the like.
//!
//! Names are checked as they are resolved for the connection itself, so the addresses checked are
//! the ones connected to and a second lookup can't swap in another.

use std::error::Error;
use std::net::{IpAddr, SocketAddr};

use laravel::http::client::reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// Whether `ip` belongs to a network a plugin shouldn't reach from the server.
pub(crate) fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || first == 0
                // Shared address space for carrier-grade NAT, 100.64.0.0/10.
                || (first == 100 && second & 0b1100_0000 == 64)
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                // Unique local, fc00::/7, and link-local, fe80::/10.
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80
                || ip.to_ipv4_mapped().is_some_and(|ip| is_internal(IpAddr::V4(ip)))
        }
    }
}

/// Resolves names like the system does, refusing any whose addresses include an internal one.
pub(crate) struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if addresses.is_empty() {
                return Err(format!("`{host}` has no address.").into());
            }
            if addresses.iter().any(|address| is_internal(address.ip())) {
                let error: Box<dyn Error + Send + Sync> =
                    format!("`{host}` points into a private network, which plugins can't reach.").into();
                return Err(error);
            }

            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use laravel::http::client::reqwest::dns::{Name, Resolve};

    use super::{PublicOnly, is_internal};

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn internal_addresses_are_recognised() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_internal(ip(address)), "{address} is internal");
        }
        for address in ["93.184.215.14", "1.1.1.1", "100.128.0.1", "2606:4700::1111"] {
            assert!(!is_internal(ip(address)), "{address} is public");
        }
    }

    #[tokio::test]
    async fn names_that_point_inward_are_refused() {
        let error = PublicOnly
            .resolve("localhost".parse::<Name>().unwrap())
            .await
            .err()
            .expect("localhost is refused");
        assert!(error.to_string().contains("private network"));
    }
}
