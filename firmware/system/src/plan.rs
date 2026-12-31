//! What a declaration gives, without a start.
//!
//! A host test prints the plan of a product and refuses its errors. The image of a board
//! does not have this module.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use core::fmt;

use crate::{System, entry::Order};

/// The text of a declaration, and its errors.
#[derive(Debug)]
pub struct Plan {
    lines: Vec<String>,
    paths: BTreeSet<String>,
    /// What cannot work, for example a path that is used two times.
    pub errors: Vec<String>,
}

impl fmt::Display for Plan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for line in &self.lines {
            writeln!(formatter, "{line}")?;
        }
        for error in &self.errors {
            writeln!(formatter, "error: {error}")?;
        }
        Ok(())
    }
}

/// The devices of [`crate::Base`].
const STANDARD_DEVICES: [&str; 7] = [
    "/devices/standard_io/input",
    "/devices/standard_io/output",
    "/devices/standard_io/error",
    "/devices/standard_io/null",
    "/devices/time/clock",
    "/devices/random/source",
    "/devices/compute/hasher",
];

impl Plan {
    /// The paths of the devices and the programs that the product adds to the standard ones.
    /// A step can mount others. A test compares them with a list, so that no entry is lost.
    pub fn declared_paths(&self) -> Vec<&str> {
        let paths = self.paths.iter().map(String::as_str);
        paths
            .filter(|path| !STANDARD_DEVICES.contains(path))
            .collect()
    }

    fn add_path(&mut self, path: &str, description: String) {
        if !self.paths.insert(path.into()) {
            self.errors.push(format!("{path} is used two times"));
        }
        self.lines.push(description);
    }

    fn check(&mut self, correct: bool, error: impl FnOnce() -> String) {
        if !correct {
            self.errors.push(error());
        }
    }
}

impl System {
    /// Describes the product. Starts and opens nothing.
    pub fn plan(&self) -> Plan {
        let system = &*self.0;
        let count = |order: Order| {
            let entries = system.entries.iter();
            entries.filter(|entry| entry.order == order).count()
        };
        let mut plan = Plan {
            lines: Vec::from([format!("product {}", system.name)]),
            paths: BTreeSet::new(),
            errors: Vec::new(),
        };

        for path in STANDARD_DEVICES {
            plan.add_path(path, format!("device {path} (standard)"));
        }
        for device in &system.devices {
            let path = format!("{}/{}", device.directory, device.name);
            let group = device.group.map_or(0, |group| group.as_u16());
            let access = format!("device {path} {} group {group}", device.permissions);
            plan.add_path(&path, access);
        }
        #[cfg(feature = "network")]
        for path in &system.client_paths {
            plan.add_path(path, format!("device {path} (network client)"));
        }
        for program in &system.programs {
            plan.add_path(program.path, format!("program {}", program.path));
        }
        plan.lines
            .push(format!("environment PATH={}", system.search_path));

        let subsystems = [
            ("accounts", Order::Accounts),
            #[cfg(feature = "graphics")]
            ("graphics", Order::Graphics),
            #[cfg(feature = "network")]
            ("network", Order::Network),
        ];
        let declared = |name| {
            let mut subsystems = subsystems.iter();
            subsystems.any(|&(subsystem, order)| subsystem == name && count(order) > 0)
        };
        let (has_graphics, has_network) = (declared("graphics"), declared("network"));
        for (name, order) in subsystems {
            let count = count(order);
            if count == 0 {
                plan.lines.push(format!("no {name}"));
            }
            plan.check(count < 2, || {
                format!("the {name} is declared {count} times")
            });
        }

        let mut entries: Vec<_> = system.entries.iter().collect();
        entries.sort_by_key(|entry| entry.order);
        for entry in entries {
            let name = entry.name;
            plan.lines.push(format!("start {name} ({:?})", entry.order));
            #[cfg(feature = "network")]
            let needs_network = entry.needs_network || entry.order == Order::NetworkClients;
            #[cfg(not(feature = "network"))]
            let needs_network = entry.needs_network;
            plan.check(has_network || !needs_network, || {
                format!("{name}: there is no network")
            });
            let runs = entry.order == Order::StartupProgram;
            plan.check(!runs || plan.paths.contains(name), || {
                format!("{name}: no such program")
            });
        }
        for session in &system.sessions {
            let program = session.program;
            plan.lines.push(format!("run {program} ({})", session.name));
            plan.check(!session.graphical || has_graphics, || {
                format!("{program}: there are no graphics for the session")
            });
            plan.check(plan.paths.contains(program), || {
                format!("{program}: no such program")
            });
        }

        let runs = !system.sessions.is_empty()
            || [
                Order::StartupFile,
                Order::StartupProgram,
                Order::SystemServices,
                Order::Services,
            ]
            .iter()
            .any(|&order| count(order) > 0);
        plan.check(runs, || {
            "nothing runs: declare a program or a session".into()
        });
        let power = plan.paths.contains(xila::lifecycle::POWER_DEVICE_PATH);
        plan.check(!runs || power, || {
            "a shutdown cannot end: there is no power device".into()
        });
        plan
    }
}
