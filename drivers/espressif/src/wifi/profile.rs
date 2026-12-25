use core::{fmt::Write, net::Ipv4Addr};

use device::wifi::{WifiAuthentication, WifiClientConfiguration, WifiSsid};
use io_error::{Kind, Result};

pub(super) const MAXIMUM_SIZE: usize = 160;

pub(super) struct Profile {
    pub station: WifiClientConfiguration,
    pub address: Option<StaticAddress>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StaticAddress {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Ipv4Addr,
    pub name_server: Ipv4Addr,
}

pub(super) fn address_for_station(
    preferred: Option<&WifiClientConfiguration>,
    address: Option<StaticAddress>,
    station: &WifiClientConfiguration,
) -> Option<StaticAddress> {
    address.filter(|_| preferred.is_some_and(|preferred| preferred.ssid == station.ssid))
}

/// The network name and the access point address of an association.
pub(super) type Association = (WifiSsid, [u8; 6]);

/// Whether the lease of the `previous` association can be wrong for the next
/// one. Two networks can share a name, so another access point also restarts
/// DHCP. A reconnection to the same access point keeps the lease, and with it
/// the open connections. The first association has no lease to drop.
pub(super) fn needs_dhcp_restart(
    previous: Option<&Association>,
    ssid: &WifiSsid,
    bssid: [u8; 6],
) -> bool {
    previous.is_some_and(|(previous_ssid, previous_bssid)| {
        *previous_bssid != bssid || previous_ssid.as_bytes() != ssid.as_bytes()
    })
}

/// Returns whether DHCP must be restarted for the byte returned by
/// `GET_DHCP_STATE`. An unknown byte is an error.
pub(super) fn should_restart_dhcp(dhcp_state: u8) -> Result<bool> {
    bool::try_from(dhcp_state).map_err(|_| Kind::InvalidArgument)
}

/// Makes the next association restart DHCP, for a radio that was off: the
/// board can be in another place. No access point has the address zero.
pub(super) fn forget_access_point(previous: &mut Option<Association>) {
    if let Some((_, bssid)) = previous {
        *bssid = [0; 6];
    }
}

pub(super) fn retry_station(station: &WifiClientConfiguration) -> WifiClientConfiguration {
    let mut station = station.clone();
    station.use_bssid = 0;
    station.bssid = [0; 6];
    station.channel = 0;
    station
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn static_address_belongs_to_the_saved_network() {
        let profile =
            Profile::parse(b"home\npassword\n192.0.2.2/24\n192.0.2.1\n192.0.2.1").unwrap();
        let other = Profile::parse(b"hotspot\npassword").unwrap();
        assert_eq!(
            address_for_station(Some(&profile.station), profile.address, &profile.station),
            profile.address
        );
        assert_eq!(
            address_for_station(Some(&profile.station), profile.address, &other.station),
            None
        );
    }

    #[test]
    fn dhcp_restarts_when_the_network_can_differ() {
        let home = Profile::parse(b"home\npassword").unwrap().station.ssid;
        let mut padded = home;
        padded.bytes[31] = 1;
        let hotspot = Profile::parse(b"hotspot\npassword").unwrap().station.ssid;
        let first = [1; 6];
        let second = [2; 6];
        let mut previous = None;

        assert!(!needs_dhcp_restart(previous.as_ref(), &home, first));
        forget_access_point(&mut previous);
        assert!(!needs_dhcp_restart(previous.as_ref(), &home, first));

        previous = Some((home, first));
        assert!(!needs_dhcp_restart(previous.as_ref(), &padded, first));
        // The same name on another access point.
        assert!(needs_dhcp_restart(previous.as_ref(), &home, second));
        assert!(needs_dhcp_restart(previous.as_ref(), &hotspot, first));
        // The radio was off.
        forget_access_point(&mut previous);
        assert!(needs_dhcp_restart(previous.as_ref(), &home, first));
    }

    #[test]
    fn dhcp_restarts_only_when_dhcp_is_on() {
        assert_eq!(should_restart_dhcp(0), Ok(false));
        assert_eq!(should_restart_dhcp(1), Ok(true));
        assert_eq!(should_restart_dhcp(2), Err(Kind::InvalidArgument));
        assert_eq!(should_restart_dhcp(u8::MAX), Err(Kind::InvalidArgument));
    }

    #[test]
    fn retry_uses_network_credentials_without_scan_pin() {
        let mut station = Profile::parse(b"home\npassword").unwrap().station;
        station.use_bssid = 1;
        station.bssid = [1, 2, 3, 4, 5, 6];
        station.channel = 6;
        let retry = retry_station(&station);
        assert_eq!(retry.use_bssid, 0);
        assert_eq!(retry.bssid, [0; 6]);
        assert_eq!(retry.channel, 0);
        assert!(retry.ssid == station.ssid);
        assert_eq!(retry.credential.as_bytes(), station.credential.as_bytes());
        assert_eq!(station.channel, 6);
    }
}

impl Profile {
    pub fn parse(contents: &[u8]) -> Result<Self> {
        if contents.len() > MAXIMUM_SIZE {
            return Err(Kind::InvalidData);
        }
        let mut lines = contents
            .strip_suffix(b"\n")
            .unwrap_or(contents)
            .split(|byte| *byte == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
        let ssid = lines.next().ok_or(Kind::InvalidData)?;
        let password = lines.next().ok_or(Kind::InvalidData)?;
        let authentication = if password.is_empty() {
            WifiAuthentication::OPEN
        } else {
            WifiAuthentication::WPA2_PERSONAL
        };
        let station = WifiClientConfiguration::new(ssid, authentication, password)?;
        validate_station(&station)?;
        let address = if let Some(address) = lines.next() {
            let address = core::str::from_utf8(address).map_err(|_| Kind::InvalidData)?;
            let (address, prefix) = address.split_once('/').ok_or(Kind::InvalidData)?;
            let prefix = prefix.parse::<u8>().map_err(|_| Kind::InvalidData)?;
            if prefix > 32 {
                return Err(Kind::InvalidData);
            }
            let address = StaticAddress {
                address: parse_address(Some(address.as_bytes()))?,
                prefix,
                gateway: parse_address(lines.next())?,
                name_server: parse_address(lines.next())?,
            };
            if lines.next().is_some() {
                return Err(Kind::InvalidData);
            }
            Some(address)
        } else {
            None
        };
        Ok(Self { station, address })
    }

    pub fn encode(
        station: &WifiClientConfiguration,
        address: Option<StaticAddress>,
        buffer: &mut [u8; MAXIMUM_SIZE],
    ) -> Result<usize> {
        validate_station(station)?;
        let ssid = station.ssid.as_bytes()?;
        let password = station.credential.as_bytes()?;
        let mut writer = BufferWriter { buffer, length: 0 };
        writer.append(ssid)?;
        writer.append(b"\n")?;
        writer.append(password)?;
        writer.append(b"\n")?;
        if let Some(address) = address {
            writeln!(
                writer,
                "{}/{}\n{}\n{}",
                address.address, address.prefix, address.gateway, address.name_server,
            )
            .map_err(|_| Kind::InvalidData)?;
        }
        Ok(writer.length)
    }
}

pub(super) fn validate_station(station: &WifiClientConfiguration) -> Result<()> {
    station.validate()?;
    if station.channel > 14
        || station
            .ssid
            .as_bytes()?
            .iter()
            .any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
    {
        return Err(Kind::InvalidArgument);
    }
    if !matches!(
        station.authentication,
        WifiAuthentication::OPEN | WifiAuthentication::WPA2_PERSONAL
    ) {
        return Err(Kind::Unsupported);
    }
    Ok(())
}

fn parse_address(line: Option<&[u8]>) -> Result<Ipv4Addr> {
    let line =
        core::str::from_utf8(line.ok_or(Kind::InvalidData)?).map_err(|_| Kind::InvalidData)?;
    let address = line.parse::<Ipv4Addr>().map_err(|_| Kind::InvalidData)?;
    if address.is_unspecified() || address.is_multicast() || address.is_broadcast() {
        return Err(Kind::InvalidData);
    }
    Ok(address)
}

struct BufferWriter<'a> {
    buffer: &'a mut [u8],
    length: usize,
}

impl BufferWriter<'_> {
    fn append(&mut self, bytes: &[u8]) -> Result<()> {
        let end = self.length + bytes.len();
        self.buffer
            .get_mut(self.length..end)
            .ok_or(Kind::InvalidData)?
            .copy_from_slice(bytes);
        self.length = end;
        Ok(())
    }
}

impl Write for BufferWriter<'_> {
    fn write_str(&mut self, value: &str) -> core::fmt::Result {
        self.append(value.as_bytes()).map_err(|_| core::fmt::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_network_with_crlf() {
        let profile = Profile::parse(b"X\r\n\r\n").unwrap();
        assert_eq!(profile.station.authentication, WifiAuthentication::OPEN);
        assert!(profile.address.is_none());
    }

    #[test]
    fn round_trips_maximum_credentials_and_static_ipv4() {
        let name = [b'X'; 32];
        let secret = [b'0'; 64];
        let station =
            WifiClientConfiguration::new(&name, WifiAuthentication::WPA2_PERSONAL, &secret)
                .unwrap();
        let address = StaticAddress {
            address: Ipv4Addr::new(192, 0, 2, 10),
            prefix: 24,
            gateway: Ipv4Addr::new(192, 0, 2, 1),
            name_server: Ipv4Addr::new(192, 0, 2, 2),
        };
        let mut buffer = [0; MAXIMUM_SIZE];
        let length = Profile::encode(&station, Some(address), &mut buffer).unwrap();
        let profile = Profile::parse(&buffer[..length]).unwrap();
        assert!(profile.station.ssid.as_bytes().unwrap() == name);
        assert!(profile.station.credential.as_bytes().unwrap() == secret);
        assert_eq!(profile.address, Some(address));
    }

    #[test]
    fn rejects_truncated_oversized_and_invalid_profiles() {
        for fixture in [
            b"".as_slice(),
            b"X\n\n192.0.2.10/24\n",
            b"X\n\n192.0.2.10/33\n192.0.2.1\n192.0.2.2\n",
            b"X\n\n192.0.2.10/24\n0.0.0.0\n192.0.2.2\n",
            &[b'X'; MAXIMUM_SIZE + 1],
        ] {
            assert!(Profile::parse(fixture).is_err());
        }
    }
}
