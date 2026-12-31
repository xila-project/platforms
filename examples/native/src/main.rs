//! The desktop product: Xila in a window or a terminal of a computer.
//!
//! This file declares what the product has. [`hardware`] holds the drivers, and the
//! crate `xila-system` the order of the start.

// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]

mod cli;
mod hardware;
mod host;
mod native_executables;
mod power;
mod storage;

use cli::{Config, InterfaceMode};
#[cfg(feature = "notifications")]
use system::Start;
use system::{Clients, Device, Program, Service, Session, Stage, Step, System};
#[cfg(feature = "notifications")]
use xila::log;
use xila::{executable, executable::ExecutableContext, task};

static TASK_MANAGER: task::Manager = task::Manager::new();

/// The date of the build, in seconds since the Unix epoch.
#[cfg(feature = "transport_layer_security")]
const BUILD_EPOCH: &str = env!("XILA_BUILD_EPOCH");

/// Maximum model size of the neural network loader (4 MiB).
#[cfg(feature = "neural-network")]
const MAXIMUM_MODEL_SIZE: usize = 4 * 1024 * 1024;

const GRAPHICAL_SHELL: &str = "/applications/executables/graphical_shell";
const COMMAND_LINE_SHELL: &str = "/applications/executables/command_line_shell";
const DEBUG: &str = "/applications/executables/debug";

fn product(config: Config) -> System {
    // Only Linux has the network interface (platforms#34).
    let networking = config.networking && cfg!(target_os = "linux");
    let graphical = config.interface == InterfaceMode::Graphical;
    let interface = networking.then(|| config.interface_name.clone());
    let trust = trust();
    let has_trust = trust.is_some();
    #[cfg(feature = "crash")]
    let (pending_crash, disk_size) = (config.pending_crash(), config.disk_size);

    let system = System::new("Xila desktop", hardware::base(&config))
        .devices([
            Device::power(drivers_std::power::ProcessPower),
            Device::new(
                "/devices/compute/informations",
                &drivers_std::devices::CpuInformationsDevice,
            ),
            #[cfg(feature = "log-ring")]
            Device::log(),
            #[cfg(feature = "audio")]
            Device::optional("/devices/audio/playback", hardware::sound::open),
            #[cfg(feature = "human-interface")]
            Device::optional(
                "/devices/human_interface/emulation",
                hardware::human_interface,
            )
            .for_administrators(),
        ])
        .devices(hardware::serial_ports(&config))
        .accounts()
        .network(move |start| hardware::network(start, interface, config.mock_wifi))
        .network_clients(network_clients(trust))
        .executable_formats(native_executables::FORMATS)
        .programs([
            Program::device("/applications/executables/wasm", host::wasm_runtime()),
            Program::new(GRAPHICAL_SHELL, graphical_shell::ShellExecutable),
            Program::new(COMMAND_LINE_SHELL, command_line_shell::ShellExecutable),
            Program::new(
                "/applications/executables/file_manager",
                file_manager::FileManagerExecutable,
            ),
            Program::new(
                "/applications/executables/terminal",
                terminal::TerminalExecutable,
            ),
            Program::new(
                "/applications/executables/settings",
                settings::SettingsExecutable,
            ),
            Program::new(
                "/applications/executables/activity",
                activity::ActivityExecutable,
            ),
            Program::new(
                "/applications/executables/package",
                package::PackageExecutable,
            ),
            // The stack switch of the C sample exists only on Linux.
            #[cfg(target_os = "linux")]
            Program::new("/applications/executables/c_demo", c_demo::CDemoExecutable),
            #[cfg(feature = "console_management")]
            Program::new(
                "/applications/executables/transfer",
                transfer_application::TransferExecutable,
            ),
            #[cfg(feature = "secure-shell-server")]
            Program::new(
                "/applications/executables/secure_shell",
                secure_shell_server::SecureShellExecutable,
            ),
            Program::new(DEBUG, debug_application::DebugExecutable),
        ])
        .time_zone()
        .services(
            [
                (networking && has_trust).then(|| Service::network_time(build_epoch())),
                networking.then(Service::multicast_dns),
                (graphical && config.debug_transport).then(debug_transport),
                Some(Service::packaged()),
                // A task of root: it gives each session the identity of its user.
                #[cfg(feature = "secure-shell-server")]
                networking.then(|| Service::task("Secure shell server", secure_shell_server::run)),
            ]
            .into_iter()
            .flatten(),
        )
        .steps([
            #[cfg(feature = "neural-network")]
            Step::new(Stage::Devices, "neural network", |start| {
                drivers_shared::devices::neural_network::mount_processor_devices(
                    start.virtual_file_system,
                    start.task,
                    MAXIMUM_MODEL_SIZE,
                )
            }),
            #[cfg(feature = "virtual-gpio")]
            Step::new(Stage::Devices, "virtual GPIO lines", hardware::virtual_gpio),
            #[cfg(feature = "crash")]
            Step::new(Stage::Accounts, "crash report", move |start| {
                hardware::import_crash(start, pending_crash, disk_size)
            }),
        ]);

    match config.interface {
        InterfaceMode::Graphical => system
            .devices([Device::new(
                "/devices/graphics/debug/transport",
                &drivers_native::window_screen::DebugTransportDevice,
            )])
            .graphics(move |start| {
                hardware::graphics(start, config.display_driver, config.resolution)
            })
            .steps([
                #[cfg(feature = "notifications")]
                Step::new(Stage::Programs, "notifications", mount_notifications),
            ])
            .startup_file()
            .sessions([Session::graphical(GRAPHICAL_SHELL).power_off_at_end()]),
        InterfaceMode::Terminal => system
            .steps([Step::new(Stage::Programs, "quiet console", async |_| {
                cli::quiet_console()
            })])
            .sessions([Session::console(COMMAND_LINE_SHELL).power_off_at_end()]),
    }
}

#[xila::task::run(
    executor = drivers_std::executor::instantiate_static_executor!(),
    manager = &TASK_MANAGER
)]
async fn main(task_manager: &'static task::Manager) {
    drivers_std::memory::instantiate_global_allocator!();
    let config = cli::initialize(task_manager);

    let running = system::boxed(|| product(config).start(task_manager)).await;
    running
        .wait(|| {
            #[cfg(feature = "audio")]
            hardware::sound::check();
        })
        .await;
    power::shut_down(&running).await;
}

/// The key that verifies the list of trusted authorities. HTTPS needs it.
fn trust() -> Option<String> {
    std::env::var("XILA_TLS_ANCHOR_PUBLIC_KEY")
        .ok()
        .filter(|_| cfg!(feature = "transport_layer_security"))
}

/// HTTP, and HTTPS with the key.
fn network_clients(trust: Option<String>) -> Clients {
    match trust {
        #[cfg(feature = "transport_layer_security")]
        Some(key) => {
            let connections = core::num::NonZeroUsize::new(4).unwrap();
            Clients::verified(key, build_epoch() as u64, connections)
        }
        _ => Clients::plain(),
    }
}

fn build_epoch() -> i64 {
    #[cfg(feature = "transport_layer_security")]
    return BUILD_EPOCH
        .parse()
        .expect("the build script emits Unix seconds");
    #[cfg(not(feature = "transport_layer_security"))]
    0
}

#[cfg(feature = "notifications")]
async fn mount_notifications(start: Start) {
    let files = start.virtual_file_system;
    if let Err(error) = graphical_shell::mount_notifications(files, start.task).await {
        log::error!("Failed to mount the notifications: {error}");
    }
}

/// Lets a program of the host see and control the screen. It must run before the
/// shell, because a headless screen has no input that can open the application.
fn debug_transport() -> Service {
    Service::new(
        "Debug",
        async |context: &'static ExecutableContext, task| {
            let null = &startup_application::NULL_DEVICE;
            let files = context.virtual_file_system;
            let standard = executable::Standard::open(null, null, null, task, files, context)
                .await
                .map_err(|error| format!("{error:?}"))?;
            executable::execute(context, DEBUG, vec!["--background".into()], standard, None)
                .await
                .map(drop)
                .map_err(|error| format!("{error:?}"))
        },
    )
    .during_shutdown()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(arguments: &[&str]) -> system::Plan {
        product(cli::parse(arguments.iter().copied()).unwrap()).plan()
    }

    #[test]
    fn each_interface_has_a_correct_plan() {
        for arguments in [&[][..], &["--terminal"], &["--display-driver", "headless"]] {
            let plan = plan(arguments);
            println!("{plan}");
            assert_eq!(plan.errors, [""; 0]);
        }
    }

    #[test]
    fn the_product_has_each_device_and_program() {
        let expected = [
            ("/devices/compute/informations", true),
            ("/devices/log", cfg!(feature = "log-ring")),
            ("/devices/power", true),
            ("/devices/audio/playback", cfg!(feature = "audio")),
            (
                "/devices/human_interface/emulation",
                cfg!(feature = "human-interface"),
            ),
            ("/devices/uart/port", cfg!(target_os = "linux")),
            ("/devices/graphics/debug/transport", true),
            ("/devices/network/http_client", true),
            ("/devices/network/mqtt_client", true),
            ("/devices/network/tcp_client", true),
            ("/applications/executables/activity", true),
            (
                "/applications/executables/c_demo",
                cfg!(target_os = "linux"),
            ),
            ("/applications/executables/command_line_shell", true),
            ("/applications/executables/debug", true),
            ("/applications/executables/file_manager", true),
            ("/applications/executables/graphical_shell", true),
            ("/applications/executables/package", true),
            (
                "/applications/executables/secure_shell",
                cfg!(feature = "secure-shell-server"),
            ),
            ("/applications/executables/settings", true),
            ("/applications/executables/terminal", true),
            (
                "/applications/executables/transfer",
                cfg!(feature = "console_management"),
            ),
            ("/applications/executables/wasm", true),
        ];
        let mut expected: Vec<_> = expected
            .into_iter()
            .filter_map(|(path, enabled)| enabled.then_some(path))
            .collect();
        expected.sort();
        // The port does not exist: the declaration opens nothing.
        let arguments: &[&str] = if cfg!(target_os = "linux") {
            &["--uart", "port=/missing"]
        } else {
            &[]
        };
        assert_eq!(plan(arguments).declared_paths(), expected);
    }

    #[test]
    fn a_device_and_a_program_cannot_have_the_same_path() {
        let system = product(cli::parse([]).unwrap()).programs([Program::new(
            "/devices/time/clock",
            command_line_shell::ShellExecutable,
        )]);
        assert_eq!(
            system.plan().errors,
            ["/devices/time/clock is used two times"]
        );
    }
}
