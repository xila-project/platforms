// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use xila::task;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod cli;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod native_executables;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod power;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod startup;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod storage;

static TASK_MANAGER: xila::task::Manager = xila::task::Manager::new();

/// Maximum model size accepted by the dynamic CPU neural network loader (4 MiB).
#[cfg(feature = "neural-network")]
const CPU_NN_LOADER_MAXIMUM_MODEL_SIZE: usize = 4 * 1024 * 1024;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[xila::task::run(
    executor = drivers_std::executor::instantiate_static_executor!(),
    manager = &TASK_MANAGER
)]
async fn main(task_manager: &'static xila::task::Manager) {
    drivers_std::memory::instantiate_global_allocator!();
    #[cfg(all(feature = "profiling", target_os = "linux"))]
    drivers_std::profiling::start_from_environment().expect("Failed to start profiling snapshots");

    extern crate alloc;

    use alloc::vec;
    use core::time::Duration;
    use xila::authentication;
    use xila::bootsplash::Bootsplash;
    use xila::executable;
    use xila::executable::Standard;
    use xila::executable::mount_executables;
    use xila::graphics::{self, screenshot::SCREEN_SNAPSHOT_MAX_PIXELS};
    use xila::log;
    use xila::network;
    use xila::users;
    use xila::virtual_file_system;

    #[cfg(feature = "terminal-interrupt")]
    drivers_std::console::INTERRUPT.initialize(task_manager);
    drivers_std::console::install_terminal_restore_hook();
    power::install_signal_handlers();
    drivers_std::console::enable_escape_sequences();

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let config = match cli::parse(arguments.iter().map(String::as_str)) {
        Ok(config) => config,
        Err(error) if error.is_help() || error.is_version() => {
            println!("{error}");
            // Returning from this task does not stop the native executor.
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("Invalid command-line arguments: {error}\nTry --help for usage.");
            std::process::exit(2);
        }
    };
    if config.interface == cli::InterfaceMode::Graphical
        && config.display_driver == cli::DisplayDriver::Headless
        && (config.resolution.0 as usize)
            .checked_mul(config.resolution.1 as usize)
            .is_none_or(|area| area > SCREEN_SNAPSHOT_MAX_PIXELS)
    {
        eprintln!(
            "Invalid headless display resolution: area exceeds the {SCREEN_SNAPSHOT_MAX_PIXELS} pixel limit."
        );
        std::process::exit(2);
    }

    #[cfg(feature = "crash")]
    let pending_crash = drivers_std::crash::pending_path(
        std::path::Path::new(&config.disk_path),
        config.crash_file.as_deref().map(std::path::Path::new),
    );
    #[cfg(feature = "crash")]
    let paths_match = |path: &str| {
        let path = std::path::Path::new(path);
        match (pending_crash.canonicalize(), path.canonicalize()) {
            (Ok(pending), Ok(path)) => pending == path,
            _ => std::path::absolute(&pending_crash).ok() == std::path::absolute(path).ok(),
        }
    };
    #[cfg(feature = "crash")]
    if paths_match(&config.disk_path) || paths_match(&config.seed_image) {
        eprintln!("The crash file must differ from the disk and seed image paths.");
        std::process::exit(2);
    }
    #[cfg(feature = "crash")]
    let _crash_registration = drivers_std::crash::install(&pending_crash).unwrap_or_else(|error| {
        eprintln!("Failed to install crash reporting: {error}");
        None
    });

    // - Initialize the system
    #[cfg(feature = "log-ring")]
    startup::install_log_ring();
    log::initialize(&drivers_std::log::Logger).unwrap();

    // The network needs a TAP interface, which only Linux has (platforms#34).
    let networking = config.networking && cfg!(target_os = "linux");
    if config.networking && !networking {
        log::information!(
            "The network is available only on Linux for now. Xila starts without a network."
        );
    }

    let (users_manager, time_manager) = startup::initialize_users_and_time().unwrap();

    let task = task_manager.get_current_task_identifier().await;
    // - Initialize graphics only when using the graphical interface.
    let (graphics_manager, bootsplash): (Option<&'static graphics::Manager>, Option<Bootsplash>) =
        if config.interface == cli::InterfaceMode::Graphical {
            let resolution = device::screen::Point::new(config.resolution.0, config.resolution.1);
            let (graphics_manager, event_runner) = match config.display_driver {
                cli::DisplayDriver::Native => {
                    let (screen_device, pointer_device, keyboard_device, runner) =
                        drivers_native::window_screen::new(resolution)
                            .await
                            .unwrap();
                    let (screen_device, pointer_device, keyboard_device) = (
                        Box::leak(Box::new(screen_device)),
                        Box::leak(Box::new(pointer_device)),
                        Box::leak(Box::new(keyboard_device)),
                    );
                    let pointer_device: &'static dyn xila::file_system::DirectCharacterDevice =
                        pointer_device;
                    let keyboard_device: &'static dyn xila::file_system::DirectCharacterDevice =
                        keyboard_device;
                    let input_devices = [
                        (pointer_device, graphics::input::InputKind::Pointer),
                        (keyboard_device, graphics::input::InputKind::Keypad),
                    ];
                    let manager = graphics::initialize_with_input_devices(
                        time_manager,
                        screen_device,
                        &input_devices,
                        graphics::get_minimal_buffer_size(&resolution),
                        true,
                    )
                    .await;
                    (manager, Some(runner))
                }
                cli::DisplayDriver::Headless => {
                    let screen_device = Box::leak(Box::new(
                        drivers_headless::HeadlessScreenDevice::new(resolution).unwrap_or_else(
                            |error| {
                                eprintln!("Failed to create headless display: {error}");
                                std::process::exit(2);
                            },
                        ),
                    ));
                    let manager = graphics::initialize_with_input_devices(
                        time_manager,
                        screen_device,
                        &[],
                        graphics::get_minimal_buffer_size(&resolution),
                        true,
                    )
                    .await;
                    (manager, None)
                }
            };
            let graphics_manager: &'static graphics::Manager =
                Box::leak(Box::new(graphics_manager));
            graphics::set_ffi_manager(graphics_manager);

            task_manager
                .spawn(task, "Graphics", None, |_| {
                    graphics_manager.r#loop(task::Manager::sleep)
                })
                .await
                .unwrap();

            if let Some(mut runner) = event_runner {
                task_manager
                    .spawn(task, "Event Loop", None, async move |_| {
                        runner.run(power::request_power_off).await;
                    })
                    .await
                    .unwrap();
            }

            let bootsplash = Bootsplash::new(graphics_manager).await.unwrap();
            (Some(graphics_manager), Some(bootsplash))
        } else {
            (None, None)
        };

    storage::prepare_disk(
        std::path::Path::new(&config.disk_path),
        std::path::Path::new(&config.seed_image),
        config.disk_size,
    )
    .expect("Failed to import reference disk; existing disks are never replaced");
    let disk_path = std::path::Path::new(&config.disk_path);
    let drive = startup::open_disk(disk_path).expect("Failed to open disk");
    let file_system = match startup::mount_disk(disk_path, drive) {
        Ok(file_system) => file_system,
        // Not a panic: a panic saves a crash report for a later start.
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    };
    #[cfg(feature = "crash")]
    let storage_capacity = {
        use xila::file_system::mbr::{Mbr, PartitionKind};
        Mbr::read_from_device(drive)
            .ok()
            .and_then(|table| {
                table
                    .partitions
                    .into_iter()
                    .find(|entry| entry.is_valid() && entry.kind == PartitionKind::Xila)
            })
            .map_or(config.disk_size, |entry| {
                u64::from(entry.block_count) * Mbr::SIZE as u64
            })
    };

    let virtual_file_system =
        startup::initialize_file_system(task_manager, users_manager, time_manager, file_system)
            .unwrap();

    log::information!("Virtual file system initialized.");

    startup::mount_device_file_system(virtual_file_system, task)
        .await
        .expect("Failed to mount the in-memory device file system");

    // - - Create the default system hierarchy
    virtual_file_system::hierarchy::create_default_hierarchy(virtual_file_system, task)
        .await
        .expect("Failed to create the default filesystem hierarchy");
    virtual_file_system::hierarchy::clear_temporary(virtual_file_system, task)
        .await
        .expect("Failed to clear temporary storage at boot");

    #[cfg(feature = "neural-network")]
    {
        virtual_file_system::hierarchy::ignore_already_exists_error(
            virtual_file_system
                .create_directory(task, &"/devices/nn")
                .await,
        )
        .expect("Failed to create NN device directory");
        drivers_shared::devices::neural_network::mount_loader(
            virtual_file_system,
            task,
            "/devices/nn/cpu",
            drivers_shared::devices::neural_network::Target::Cpu,
            CPU_NN_LOADER_MAXIMUM_MODEL_SIZE,
        )
        .await
        .expect("Failed to mount CPU neural network loader");
        drivers_shared::devices::neural_network::mount_backend_information(
            virtual_file_system,
            task,
            "/devices/nn/backend",
        )
        .await
        .expect("Failed to mount neural network backend information");
    }

    #[cfg(feature = "virtual-gpio")]
    drivers_shared::devices::virtual_gpio::mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the virtual GPIO lines");

    #[cfg(target_os = "linux")]
    for (name, path) in &config.uart_ports {
        let uart = drivers_std::uart::LinuxUart::open(path, drivers_std::uart::Config::default())
            .unwrap_or_else(|e| {
                eprintln!("Failed to open serial port '{name}' ({path}): {e}");
                std::process::exit(2);
            });
        drivers_peripherals::uart::mount_uart(virtual_file_system, task, name, uart)
            .await
            .unwrap_or_else(|e| {
                eprintln!("Failed to mount serial port '{name}': {e:?}");
                std::process::exit(2);
            });
    }

    if graphics_manager.is_some() {
        virtual_file_system::hierarchy::ignore_already_exists_error(
            virtual_file_system
                .create_directory(task, &"/devices/graphics/debug")
                .await,
        )
        .expect("Failed to create debug device directory");
        virtual_file_system
            .mount_character_device(
                task,
                "/devices/graphics/debug/transport",
                drivers_native::window_screen::DebugTransportDevice,
            )
            .await
            .expect("Failed to mount debug transport");
    }

    #[cfg(feature = "audio")]
    let mut audio_runner = {
        // Keep the mixer pinned for the lifetime of every mounted VFS stream.
        let audio_system: &'static drivers_native::audio::System =
            Box::leak(Box::new(drivers_native::audio::System::new().unwrap()));
        // SAFETY: the leaked service can never move or be freed.
        let audio_system = unsafe { core::pin::Pin::new_unchecked(audio_system) };
        match drivers_native::audio::new(audio_system, 1) {
            Ok(runner) => {
                virtual_file_system
                    .mount_character_device(
                        task,
                        "/devices/audio/playback",
                        audio::AudioStreamDevice::new(audio_system),
                    )
                    .await
                    .expect("Failed to mount audio playback");
                log::information!("Native audio ready");
                Some(runner)
            }
            Err(error) => {
                log::warning!("Audio unavailable; applications can run silently: {error}");
                None
            }
        }
    };

    #[cfg(feature = "log-ring")]
    drivers_shared::log_ring::mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the log device");
    // System power device: the lifecycle supervisor's final step.
    drivers_peripherals::mount_peripheral(
        virtual_file_system,
        task,
        xila::lifecycle::POWER_DEVICE_PATH,
        drivers_peripherals::power::PowerHandle::new(drivers_std::power::ProcessPower),
    )
    .await
    .expect("Failed to mount the power device");

    // Human interface emulation: on Linux, a uinput controller mounted through the upper
    // half lets applications act as a keyboard, media remote and mouse toward this
    // computer. Without write access to /dev/uinput the device is not mounted and the
    // system still starts. The uinput ioctl request numbers use the generic ioctl layout
    // of the Linux kernel, available on these architectures only.
    #[cfg(all(
        feature = "human-interface",
        target_os = "linux",
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "riscv32",
            target_arch = "riscv64"
        )
    ))]
    match drivers_std::human_interface::UinputController::open() {
        Ok(controller) => {
            drivers_peripherals::human_interface::mount_human_interface(
                virtual_file_system,
                task,
                "emulation",
                controller,
            )
            .await
            .expect("Failed to mount the human interface emulation device");
            log::information!("Human interface emulation ready");
        }
        Err(error) => {
            log::warning!(
                "Human interface emulation unavailable, cannot create the uinput device ({error}); write access to /dev/uinput is required"
            );
        }
    }

    virtual_file_system
        .set_permissions(
            task,
            xila::lifecycle::POWER_DEVICE_PATH,
            xila::file_system::Permissions::from_octal(0o600).unwrap(),
        )
        .await
        .expect("Failed to restrict the power device");

    log::information!("Default hierarchy created.");

    if let Some(graphics) = graphics_manager {
        graphics::appearance::restore_appearance(graphics, virtual_file_system, task).await;
    }

    let network_manager: &'static network::Manager = Box::leak(Box::new(network::initialize(
        task_manager,
        virtual_file_system,
        time_manager,
        &drivers_shared::devices::RandomDevice,
    )));
    let http_client = Box::leak(Box::new(drivers_shared::devices::HttpClientDevice::new(
        network_manager,
        task_manager,
    )));

    startup::mount_devices(
        virtual_file_system,
        task,
        &[
            (
                "/devices/compute/informations",
                &drivers_std::devices::CpuInformationsDevice,
            ),
            startup::RANDOM_DEVICE,
            startup::NULL_DEVICE,
            ("/devices/network/http_client", http_client),
            startup::HASH_DEVICE,
        ],
    )
    .await
    .unwrap();

    // Core mounts the raw TCP client with mode 0660 (Core decision 0399).
    network::tcp_client::TcpClientDevice::new(network_manager, task_manager)
        .mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the TCP client device");

    let mqtt_client = network::mqtt::MqttClientDevice::new(
        network_manager,
        task_manager,
        network::mqtt::Configuration::DEFAULT,
    );
    #[cfg(feature = "transport_layer_security")]
    let mut mqtt_client = mqtt_client;
    #[cfg(feature = "transport_layer_security")]
    if let Ok(publisher_key) = std::env::var("XILA_TLS_ANCHOR_PUBLIC_KEY") {
        let build_epoch = env!("XILA_BUILD_EPOCH")
            .parse::<u64>()
            .expect("the build script emits Unix seconds");
        match drivers_shared::devices::HttpsClientDevice::configure(
            network_manager,
            task_manager,
            &publisher_key,
            Some(build_epoch),
            core::num::NonZeroUsize::new(4).unwrap(),
        ) {
            Ok(device) => {
                mqtt_client = mqtt_client.with_tls(device.service());
                startup::mount_devices(
                    virtual_file_system,
                    task,
                    &[("/devices/network/https_client", Box::leak(Box::new(device)))],
                )
                .await
                .expect("Failed to mount HTTPS client device");
                if networking
                    && let Err(error) = network::sntp::Service::new(
                        task_manager,
                        network_manager,
                        time_manager,
                        virtual_file_system,
                        xila::time::Timestamp::from_seconds(
                            i64::try_from(build_epoch).expect("the build epoch fits in an i64"),
                        ),
                    )
                    .start(task)
                    .await
                {
                    log::warning!("Xila: cannot start the SNTP service ({error:?})");
                }
            }
            Err(error) => log::warning!("HTTPS: cannot configure the trust store ({error})"),
        }
    }
    virtual_file_system
        .mount_character_device(task, "/devices/network/mqtt_client", mqtt_client)
        .await
        .expect("Failed to mount the MQTT client device");

    #[cfg(target_os = "linux")]
    if networking {
        use xila::file_system::AccessFlags;
        use xila::network::{ADD_DNS_SERVER, ADD_IP_ADDRESS, ADD_ROUTE};
        use xila::virtual_file_system::File;

        let (interface_device, controller_device) =
            drivers_std::tuntap::new(&config.interface_name, false, true)
                .expect("Failed to create network interface.");

        network_manager
            .mount_interface(task, "tunnel0", interface_device, controller_device, None)
            .await
            .expect("Failed to mount network interface.");

        let mut file = File::open(
            virtual_file_system,
            task,
            "/devices/network/tunnel0",
            AccessFlags::READ_WRITE.into(),
        )
        .await
        .expect("Failed to open network interface file.");

        for ip_cidr in drivers_std::tuntap::IP_ADDRESSES {
            file.control(ADD_IP_ADDRESS, &network::IpCidrAbi::from(ip_cidr.clone()))
                .await
                .ok();
        }

        for route in drivers_std::tuntap::ROUTES {
            file.control(ADD_ROUTE, &network::RouteAbi::from(route.clone()))
                .await
                .ok();
        }

        for dns_server in drivers_std::tuntap::DEFAULT_DNS_SERVERS {
            file.control(
                ADD_DNS_SERVER,
                &network::IpAddressAbi::from(dns_server.clone()),
            )
            .await
            .ok();
        }

        file.close(virtual_file_system).await.unwrap();

        // Answer multicast DNS queries on the TAP interface, so the host is
        // reachable as `<host name>.local` (platforms#382, Core decision 0349).
        if let Err(error) = network::multicast_dns::Service::new(
            task_manager,
            network_manager,
            time_manager,
            virtual_file_system,
        )
        .start(task)
        .await
        {
            log::warning!("Xila: cannot start the multicast DNS service ({error:?})");
        }
    }

    if config.mock_wifi {
        let (controller, runner) = drivers_native::wifi::MockWifiController::new(
            drivers_native::wifi::MockWifiConfiguration::demo(),
        )
        .expect("Invalid mock Wi-Fi fixture");
        let (packets, _) = network::create_loopback_device();
        network_manager
            .mount_interface(task, "wlan0", packets, controller, None)
            .await
            .expect("Failed to mount mock Wi-Fi");
        task_manager
            .spawn(task, "Mock Wi-Fi", None, move |_| async move {
                runner.run().await
            })
            .await
            .expect("Failed to spawn mock Wi-Fi runner");
    }

    // Mount static executables

    let executable_context: &'static executable::ExecutableContext =
        Box::leak(Box::new(executable::ExecutableContext {
            task_manager,
            users_manager,
            virtual_file_system,
            graphics_manager,
            network_manager: (networking || config.mock_wifi).then_some(network_manager),
            formats: native_executables::FORMATS,
            time_manager,
        }));

    wasm::WasmExecutable::new({
        #[cfg(feature = "wasm-engine-wamr")]
        let engine = wasm::WamrEngine::DEFAULT;
        #[cfg(not(feature = "wasm-engine-wamr"))]
        let engine = wasm::WasmiEngine::DEFAULT;
        engine
    })
    .mount(executable_context, task, "/applications/executables/wasm")
    .await
    .unwrap();
    mount_executables!(
        executable_context,
        virtual_file_system,
        task,
        &[
            (
                &"/applications/executables/graphical_shell",
                graphical_shell::ShellExecutable
            ),
            (
                &"/applications/executables/file_manager",
                file_manager::FileManagerExecutable
            ),
            (
                &"/applications/executables/command_line_shell",
                command_line_shell::ShellExecutable
            ),
            (
                &"/applications/executables/terminal",
                terminal::TerminalExecutable
            ),
            (
                &"/applications/executables/settings",
                settings::SettingsExecutable
            ),
            (
                &"/applications/executables/activity",
                activity::ActivityExecutable
            ),
            (
                &"/applications/executables/package",
                package::PackageExecutable
            ),
            // The stack switch of the C sample exists only on Linux.
            #[cfg(target_os = "linux")]
            (&"/applications/executables/c_demo", c_demo::CDemoExecutable),
            #[cfg(feature = "console_management")]
            (
                &"/applications/executables/transfer",
                transfer_application::TransferExecutable
            ),
            #[cfg(feature = "secure-shell-server")]
            (
                &"/applications/executables/secure_shell",
                secure_shell_server::SecureShellExecutable
            ),
            (
                &"/applications/executables/debug",
                debug_application::DebugExecutable
            ),
        ]
    )
    .await
    .unwrap();

    let authentication_context = authentication::Context {
        virtual_file_system,
        task_manager,
        users_manager,
        task,
    };
    if let Err(error) = authentication::seed::initialize_seeded(&authentication_context).await {
        log::error!("Failed to initialize saved accounts: {error}");
        eprintln!("Failed to initialize saved accounts: {error}");
    }
    #[cfg(feature = "crash")]
    if let Err(error) =
        drivers_std::crash::import_pending(virtual_file_system, &pending_crash, storage_capacity)
            .await
    {
        log::warning!("Failed to import the pending crash report: {error}");
    }

    // Root and the sudo group may use the power device, and therefore
    // request a shutdown through the lifecycle subsystem.
    virtual_file_system
        .set_ownership(
            task,
            xila::lifecycle::POWER_DEVICE_PATH,
            None,
            Some(users::names::SUDO_GROUP_IDENTIFIER),
        )
        .await
        .expect("Failed to delegate the power device");
    virtual_file_system
        .set_permissions(
            task,
            xila::lifecycle::POWER_DEVICE_PATH,
            xila::file_system::Permissions::from_octal(0o660).unwrap(),
        )
        .await
        .expect("Failed to restrict the power device");

    startup::set_default_environment(task_manager, task).unwrap();

    // - - Time zone: the stored setting becomes `TZ` in this task and in the
    // services already started, so every task started from here inherits it.
    // A missing or invalid setting gives UTC with one warning.
    xila::local_time::initialize(task_manager, virtual_file_system, task).await;

    if let (Some(bootsplash), Some(graphics_manager)) = (bootsplash, graphics_manager) {
        bootsplash.stop(graphics_manager).await.unwrap();
    }

    // Headless sessions have no physical input with which to open the Debug
    // application. Start its subsystem-backed transport before the shell so
    // a host agent can inspect and control the UI immediately after boot.
    if config.interface == cli::InterfaceMode::Graphical && config.debug_transport {
        let debug_standard = Standard::open(
            &"/devices/standard_io/null",
            &"/devices/standard_io/null",
            &"/devices/standard_io/null",
            task,
            virtual_file_system,
            executable_context,
        )
        .await
        .expect("Failed to open standard files for the headless Debug app");
        executable::execute(
            executable_context,
            &"/applications/executables/debug",
            vec!["--background".into()],
            debug_standard,
            None,
        )
        .await
        .expect("Failed to start the headless Debug app");
    }

    // Only the graphical shell shows the messages. Mount the queue before a
    // service or a session starts, so that no program can make an entry at its
    // path.
    #[cfg(feature = "notifications")]
    if config.interface == cli::InterfaceMode::Graphical
        && let Err(error) = graphical_shell::mount_notifications(virtual_file_system, task).await
    {
        log::error!("Failed to mount the notifications: {error}");
    }

    // Everything already running is a runtime service; the shell (or the
    // startup application) and what it launches are stopped by the lifecycle
    // pipeline.
    let services = task_manager.get_children(task).unwrap();
    // From now on a person may be typing on the terminal. The ring keeps the
    // messages of the services, and other programs that read the output get them.
    #[cfg(feature = "log-ring")]
    if config.interface == cli::InterfaceMode::Terminal
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        log::set_console_level(log::LevelFilter::Warning);
    }
    // The shutdown must stop the packaged services before it commits storage,
    // so they are not in the list above.
    if let Err(error) = xila::services::start(executable_context, task).await {
        log::warning!("Failed to start packaged services ({error:?})");
    }

    // A task of root: it gives each session the identity of its user. The
    // shutdown must stop its sessions too, so it is not in the list above.
    #[cfg(feature = "secure-shell-server")]
    if networking
        && let Err(error) = task_manager
            .spawn(task, "Secure shell server", None, move |server| {
                secure_shell_server::run(executable_context, server)
            })
            .await
    {
        log::warning!("Xila: cannot start the SSH server ({error:?})");
    }

    // - - A startup application (`/configuration/system/startup.json`)
    // replaces the graphical shell. If it is invalid or cannot start, the
    // graphical shell starts instead.
    let startup_application = match config.interface {
        cli::InterfaceMode::Graphical => {
            match startup_application::load(virtual_file_system, users_manager, task).await {
                Ok(application) => application,
                Err(error) => {
                    log::error!("Startup application: {error}; starting the shell instead");
                    None
                }
            }
        }
        cli::InterfaceMode::Terminal => None,
    };
    if let Some(application) = startup_application {
        use core::sync::atomic::{AtomicBool, Ordering};

        log::information!(
            "Startup application {}",
            startup_application::describe(&application)
        );
        let application: &'static startup_application::Application =
            Box::leak(Box::new(application));
        let failed: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        task_manager
            .spawn(task, "Application session", None, async move |session| {
                if let Err(error) =
                    startup_application::run(executable_context, session, application).await
                {
                    log::error!("{}: {error}; starting the shell instead", application.name);
                    failed.store(true, Ordering::Release);
                }
            })
            .await
            .expect("Failed to spawn the application session");
        // The application session runs until a lifecycle request, which ends
        // in `power::finish` like leaving the shell does.
        while !failed.load(Ordering::Acquire) {
            if !xila::lifecycle::SYSTEM.is_running() {
                power::finish(virtual_file_system, time_manager, task, &services, 0).await;
                return;
            }
            #[cfg(feature = "audio")]
            if let Some(runner) = &audio_runner
                && let Err(error) = runner.check()
            {
                log::warning!("Native audio stopped: {error}; restart to reopen the host output");
                audio_runner = None;
            }
            task::Manager::sleep(Duration::from_millis(100)).await;
        }
    }

    let standard = startup::open_standard_streams(virtual_file_system, task, executable_context)
        .await
        .unwrap();

    // - - Execute the shell
    let shell_path = match config.interface {
        cli::InterfaceMode::Graphical => "/applications/executables/graphical_shell",
        cli::InterfaceMode::Terminal => "/applications/executables/command_line_shell",
    };
    let shell =
        match executable::execute(executable_context, shell_path, vec![], standard, None).await {
            Ok(shell) => shell,
            Err(_) if !xila::lifecycle::SYSTEM.is_running() => {
                power::finish(virtual_file_system, time_manager, task, &services, 0).await;
                return;
            }
            Err(error) => panic!("Failed to start shell: {error:?}"),
        };
    let mut join = core::pin::pin!(shell.join());
    // Returning from this task does not stop the native executor: leaving the
    // shell (or a lifecycle request) always ends in `power::finish`.
    let status = loop {
        use core::{
            future::{Future, poll_fn},
            task::Poll,
        };
        if let Poll::Ready(status) =
            poll_fn(|context| Poll::Ready(join.as_mut().poll(context))).await
        {
            break power::shell_status(status);
        }
        if !xila::lifecycle::SYSTEM.is_running() {
            break 0;
        }
        #[cfg(feature = "audio")]
        if let Some(runner) = &audio_runner
            && let Err(error) = runner.check()
        {
            log::warning!("Native audio stopped: {error}; restart to reopen the host output");
            audio_runner = None;
        }
        task::Manager::sleep(Duration::from_millis(100)).await;
    };

    power::finish(virtual_file_system, time_manager, task, &services, status).await;
    #[cfg(feature = "audio")]
    drop(audio_runner);
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn main() {
    panic!("This example is only for native platforms.");
}
