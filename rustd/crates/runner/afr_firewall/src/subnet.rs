//! The host-side `/16` IPv4 subnet whose `/30` slices address sandbox veth links.

use std::fmt;
use std::net::Ipv4Addr;

/// The `/16` IPv4 subnet under which each egress slot takes a `/30` (`a.b.<slot>.0/30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSubnet([u8; 2]);

impl HostSubnet {
    /// Default host-side veth subnet (`10.69.0.0/16`).
    pub const DEFAULT: Self = Self([10, 69]);
    /// Default host-side veth subnet in CIDR form.
    pub const DEFAULT_CIDR: &str = "10.69.0.0/16";

    /// Builds a host subnet from its first two IPv4 octets.
    #[must_use]
    pub const fn from_octets(octets: [u8; 2]) -> Self {
        Self(octets)
    }

    /// Parses a canonical `/16` IPv4 CIDR whose third and fourth octets are zero.
    ///
    /// # Errors
    /// The text is not a valid usable IPv4 `/16` network address.
    pub fn parse_cidr(raw: &str) -> Result<Self, &'static str> {
        let Some((addr, prefix)) = raw.trim().split_once('/') else {
            return Err("host_subnet_cidr must be an IPv4 /16 CIDR such as 10.69.0.0/16");
        };
        if prefix != "16" {
            return Err("host_subnet_cidr must have a /16 prefix");
        }
        let ip: Ipv4Addr = addr
            .parse()
            .map_err(|_parse| "host_subnet_cidr must contain a valid IPv4 address")?;
        let [a, b, c, d] = ip.octets();
        if c != 0 || d != 0 {
            return Err("host_subnet_cidr host octets must be .0.0");
        }
        if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
            return Err("host_subnet_cidr must not be loopback, unspecified, or multicast");
        }
        Ok(Self([a, b]))
    }

    /// First two octets of the `/16` subnet.
    #[must_use]
    pub const fn octets(self) -> [u8; 2] {
        self.0
    }
}

impl Default for HostSubnet {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl fmt::Display for HostSubnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.0.0/16", self.0[0], self.0[1])
    }
}

#[cfg(test)]
mod tests {
    use super::HostSubnet;

    #[test]
    fn parses_canonical_sixteen_subnets_and_refuses_others() {
        assert_eq!(HostSubnet::default(), HostSubnet::DEFAULT);
        assert_eq!(HostSubnet::DEFAULT.to_string(), HostSubnet::DEFAULT_CIDR);
        assert_eq!(
            HostSubnet::parse_cidr("10.69.0.0/16"),
            Ok(HostSubnet::DEFAULT)
        );
        assert_eq!(
            HostSubnet::parse_cidr("100.64.0.0/16").map(HostSubnet::octets),
            Ok([100, 64])
        );
        for bad in [
            "10.69.0.0",
            "10.69.0.0/24",
            "10.69.1.0/16",
            "127.0.0.0/16",
            "0.0.0.0/16",
            "224.0.0.0/16",
            "not-an-ip/16",
        ] {
            assert!(HostSubnet::parse_cidr(bad).is_err(), "{bad}");
        }
    }
}
