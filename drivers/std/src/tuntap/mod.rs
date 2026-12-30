mod controller;

pub use controller::*;

use network::{IpCidr, Route};
use smoltcp::{
    phy::{Medium, TunTapInterface},
    wire::IpAddress,
};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    process::Command,
};

pub const IP_ADDRESSES: &[IpCidr] = &[
    IpCidr::new(IpAddress::v4(192, 168, 69, 1), 24),
    IpCidr::new(IpAddress::v6(0xfdaa, 0, 0, 0, 0, 0, 0, 1), 64),
    IpCidr::new(IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1), 64),
];

pub const ROUTES: &[Route] = &[
    Route::new_default_ipv4([192, 168, 69, 100]),
    Route::new_default_ipv6([0xfe80, 0, 0, 0, 0, 0, 0, 100]),
];

pub const DEFAULT_DNS_SERVERS: &[IpAddr] = &[
    IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
    IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1)),
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001)),
];

/// Return true if the network namespace of this process has the interface
/// `name`. `/sys/class/net` shows the namespace that mounted it, which can be
/// a different one.
fn interface_exists(name: &str) -> bool {
    std::fs::read_to_string("/proc/self/net/dev")
        .is_ok_and(|interfaces| lists_interface(&interfaces, name))
}

/// Search `name` in the content of `/proc/self/net/dev`.
fn lists_interface(interfaces: &str, name: &str) -> bool {
    interfaces.lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(interface, _)| interface.trim() == name)
    })
}

/// Describe a command for the log without the name of the host user it may carry.
fn describe_command(arguments: &[&str]) -> String {
    let mut description = String::new();
    let mut previous = "";

    for argument in arguments {
        if !description.is_empty() {
            description.push(' ');
        }
        description.push_str(if previous == "user" {
            "<user>"
        } else {
            argument
        });
        previous = argument;
    }

    description
}

/// Return what the host lacks to connect the existing interface `name`, from the
/// content of `ip_forward` and the output of `ip address show`. The firewall
/// rules need root to read, so this does not check them.
fn missing_host_setup(ip_forward: &str, addresses: &str) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !addresses.contains("inet 192.168.69.100/") {
        missing.push("the host address 192.168.69.100");
    }
    if ip_forward.trim() == "0" {
        missing.push("IPv4 forwarding");
    }
    missing
}

fn warn_about_host_setup(name: &str) {
    // Both reads need no privilege. A host where they fail gets no warning.
    let (Ok(ip_forward), Ok(output)) = (
        std::fs::read_to_string("/proc/sys/net/ipv4/ip_forward"),
        Command::new("ip")
            .args(["-4", "address", "show", "dev", name])
            .output(),
    ) else {
        return;
    };
    let missing = missing_host_setup(&ip_forward, &String::from_utf8_lossy(&output.stdout));
    if !missing.is_empty() {
        log::warning!(
            "TAP interface {name}: the host lacks {}. Run `mise run network:setup`.",
            missing.join(" and ")
        );
    }
}

fn setup_tap_interface(name: &str) -> Result<(), String> {
    // Get the user from SUDO_USER environment variable
    log::information!(
        "Setting up TAP interface: {} (sudo permissions required)",
        name
    );

    let user = std::env::var("SUDO_USER")
        .unwrap_or_else(|_| std::env::var("USER").unwrap_or_else(|_| "root".to_string()));

    let commands: &[&[&str]] = &[
        &[
            "ip", "tuntap", "add", "name", name, "mode", "tap", "user", &user,
        ],
        &["ip", "link", "set", name, "up"],
        &["ip", "addr", "add", "192.168.69.100/24", "dev", name],
        &["ip", "-6", "addr", "add", "fe80::100/64", "dev", name],
        &["ip", "-6", "addr", "add", "fdaa::100/64", "dev", name],
        &[
            "iptables",
            "-t",
            "nat",
            "-I", // Change -A to -I
            "POSTROUTING",
            "1", // Insert at position 1
            "-s",
            "192.168.69.0/24",
            "-j",
            "MASQUERADE",
        ],
        &[
            "iptables",
            "-I", // Change -A to -I
            "FORWARD",
            "1", // Insert at position 1
            "-i",
            name,
            "-s",
            "192.168.69.0/24",
            "-j",
            "ACCEPT",
        ],
        &[
            "iptables",
            "-I", // Change -A to -I
            "FORWARD",
            "1", // Insert at position 1
            "-o",
            name,
            "-d",
            "192.168.69.0/24",
            "-j",
            "ACCEPT",
        ],
        &["sysctl", "-w", "net.ipv4.ip_forward=1"],
    ];

    // Commands that can fail if already exist (routes)
    let optional_commands: &[&[&str]] = &[
        &["ip", "-6", "route", "add", "fe80::/64", "dev", name],
        &["ip", "-6", "route", "add", "fdaa::/64", "dev", name],
    ];

    for &cmd_args in commands {
        let output = Command::new("sudo")
            .args(cmd_args)
            .output()
            .map_err(|e| format!("Failed to execute command: {}", e))?;

        if !output.status.success() {
            return Err(format!(
                "Command 'sudo {}' failed with {}",
                describe_command(cmd_args),
                output.status
            ));
        }
    }

    // Execute optional commands (ignore "File exists" errors)
    for &cmd_args in optional_commands {
        let output = Command::new("sudo")
            .args(cmd_args)
            .output()
            .map_err(|e| format!("Failed to execute command: {}", e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            // Ignore "File exists" errors for routes
            if !stderr.contains("File exists") {
                log::warning!(
                    "Command 'sudo {}' failed with {}",
                    describe_command(cmd_args),
                    output.status
                );
            }
        }
    }

    Ok(())
}

pub fn new(name: &str, tun: bool, tap: bool) -> Option<(TunTapInterface, TunTapControllerDevice)> {
    let medium = if tun {
        Medium::Ip
    } else if tap {
        Medium::Ethernet
    } else {
        log::error!("Either TUN or TAP mode must be specified.");
        return None;
    };

    if !interface_exists(name) {
        if let Err(e) = setup_tap_interface(name) {
            log::error!("Failed to setup TAP interface: {}", e);
            return None;
        }
    } else {
        log::information!("TAP interface {} already exists.", name);
        warn_about_host_setup(name);
    }

    let tuntap_device = TunTapInterface::new(name, medium)
        .map_err(|e| log::error!("Failed to create TUN/TAP device: {}", e))
        .ok()?;

    let controller = TunTapControllerDevice {};

    Some((tuntap_device, controller))
}

#[cfg(test)]
mod tests {
    use super::{describe_command, lists_interface, missing_host_setup};

    #[test]
    fn an_interface_is_found_by_its_complete_name() {
        let interfaces = "Inter-|   Receive                |  Transmit\n \
             face |bytes    packets errs drop|bytes    packets errs drop\n    \
             lo:       0       0    0    0        0       0    0    0\n \
             xila0:    1306      17    0    0     1306      17    0    0\n";
        assert!(lists_interface(interfaces, "xila0"));
        assert!(lists_interface(interfaces, "lo"));
        assert!(!lists_interface(interfaces, "xila"));
        assert!(!lists_interface(interfaces, "xila01"));
    }

    #[test]
    fn an_interface_without_host_setup_is_reported() {
        let ready = "    inet 192.168.69.100/24 scope global xila0\n";
        assert!(missing_host_setup("1\n", ready).is_empty());
        assert_eq!(missing_host_setup("0\n", ready), ["IPv4 forwarding"]);
        assert_eq!(
            missing_host_setup("0\n", ""),
            ["the host address 192.168.69.100", "IPv4 forwarding"]
        );
    }

    #[test]
    fn command_description_hides_the_host_user() {
        let description = describe_command(&[
            "ip", "tuntap", "add", "name", "tap0", "mode", "tap", "user", "alice",
        ]);

        assert_eq!(description, "ip tuntap add name tap0 mode tap user <user>");
        assert!(!description.contains("alice"));
    }

    #[test]
    fn command_description_keeps_commands_without_a_user() {
        assert_eq!(
            describe_command(&["ip", "link", "set", "tap0", "up"]),
            "ip link set tap0 up"
        );
    }
}
