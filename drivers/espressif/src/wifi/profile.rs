use alloc::{string::String, vec::Vec};

use device::wifi::{WifiAuthentication, WifiClientConfiguration, WifiSsid};
use io_error::{Kind, Result};
use miniserde::{Deserialize, Serialize, json};
use shared::json::has_supported_nesting;

/// The longest document that [`encode`] writes is below 400 bytes: each byte
/// of the network name can take six bytes in JSON.
pub(super) const MAXIMUM_SIZE: usize = 512;

/// A change that a reader must not ignore increases the version. A reader
/// ignores an unknown field.
const VERSION: u32 = 1;

const OPEN: &str = "open";
const WPA2_PERSONAL: &str = "wpa2_personal";

/// `/configuration/system/wifi.json`.
#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    ssid: String,
    authentication: String,
    credential: String,
}

impl Drop for Document {
    fn drop(&mut self) {
        drop(Secret(core::mem::take(&mut self.credential).into_bytes()));
    }
}

/// Bytes that hold the credential. This buffer is erased when dropped. The
/// copies that the JSON code made while it grew a buffer are not.
pub(super) struct Secret(pub Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            // SAFETY: each byte is exclusively borrowed and remains live for the write.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }
}

pub(super) fn parse(contents: &[u8]) -> Result<WifiClientConfiguration> {
    if contents.len() > MAXIMUM_SIZE {
        return Err(Kind::InvalidData);
    }
    let text = core::str::from_utf8(contents).map_err(|_| Kind::InvalidData)?;
    if !has_supported_nesting(text) {
        return Err(Kind::InvalidData);
    }
    let document: Document = json::from_str(text).map_err(|_| Kind::InvalidData)?;
    if document.version != VERSION {
        return Err(Kind::InvalidData);
    }
    let authentication = match document.authentication.as_str() {
        OPEN => WifiAuthentication::OPEN,
        WPA2_PERSONAL => WifiAuthentication::WPA2_PERSONAL,
        _ => return Err(Kind::Unsupported),
    };
    let station = WifiClientConfiguration::new(
        document.ssid.as_bytes(),
        authentication,
        document.credential.as_bytes(),
    )?;
    validate_station(&station)?;
    Ok(station)
}

pub(super) fn encode(station: &WifiClientConfiguration) -> Result<Secret> {
    validate_station(station)?;
    let text = |bytes: &[u8]| {
        core::str::from_utf8(bytes)
            .map(String::from)
            .map_err(|_| Kind::InvalidArgument)
    };
    let authentication = if station.authentication == WifiAuthentication::OPEN {
        OPEN
    } else {
        WPA2_PERSONAL
    };
    let document = Document {
        version: VERSION,
        ssid: text(station.ssid.as_bytes()?)?,
        authentication: authentication.into(),
        credential: text(station.credential.as_bytes()?)?,
    };
    Ok(Secret(json::to_string(&document).into_bytes()))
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

    fn station(name: &[u8]) -> WifiClientConfiguration {
        WifiClientConfiguration::new(name, WifiAuthentication::WPA2_PERSONAL, b"password").unwrap()
    }

    #[test]
    fn dhcp_restarts_when_the_network_can_differ() {
        let home = station(b"home").ssid;
        let mut padded = home;
        padded.bytes[31] = 1;
        let hotspot = station(b"hotspot").ssid;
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
        let mut station = station(b"home");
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

pub(super) fn validate_station(station: &WifiClientConfiguration) -> Result<()> {
    station.validate()?;
    // The profile file is JSON text, so the name must be UTF-8.
    let name = core::str::from_utf8(station.ssid.as_bytes()?).map_err(|_| Kind::InvalidArgument)?;
    if station.channel > 14 || name.contains(['\0', '\r', '\n']) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_open_network_and_ignores_an_unknown_field() {
        let station = parse(
            br#"{"version":1,"ssid":"X","authentication":"open","credential":"","hidden":true}"#,
        )
        .unwrap();
        assert_eq!(station.authentication, WifiAuthentication::OPEN);
    }

    #[test]
    fn round_trips_the_longest_values() {
        let name = [1; 32];
        let mut secret = [b'"'; 63];
        secret[0] = b'\\';
        let station =
            WifiClientConfiguration::new(&name, WifiAuthentication::WPA2_PERSONAL, &secret)
                .unwrap();
        let text = encode(&station).unwrap();
        let read = parse(&text.0).unwrap();
        assert!(read.ssid.as_bytes().unwrap() == name);
        assert!(read.credential.as_bytes().unwrap() == secret);
    }

    #[test]
    fn rejects_a_name_that_is_not_utf8() {
        let station = WifiClientConfiguration::new(&[0xff], WifiAuthentication::OPEN, b"").unwrap();
        assert!(encode(&station).is_err());
        assert!(
            parse(b"{\"version\":1,\"ssid\":\"\xff\",\"authentication\":\"open\",\"credential\":\"\"}")
                .is_err()
        );
    }

    #[test]
    fn rejects_other_versions_and_invalid_profiles() {
        for fixture in [
            b"".as_slice(),
            b"X\n\n",
            br#"{"version":2,"ssid":"X","authentication":"open","credential":""}"#,
            br#"{"ssid":"X","authentication":"open","credential":""}"#,
            br#"{"version":1,"ssid":"X","authentication":"wpa3_personal","credential":""}"#,
            br#"{"version":1,"ssid":"X","authentication":"open","credential":"password"}"#,
            br#"{"version":1,"ssid":"X","authentication":"wpa2_personal","credential":""}"#,
            &[b' '; MAXIMUM_SIZE + 1],
        ] {
            assert!(parse(fixture).is_err());
        }
    }
}
