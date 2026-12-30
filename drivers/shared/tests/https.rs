#![cfg(feature = "transport_layer_security")]
//! Full HTTPS device test using a local Python/OpenSSL TLS server. The relay
//! connects Xila's isolated smoltcp loopback to the host's loopback socket;
//! TLS records pass through unchanged, including the real handshake.
extern crate alloc;
use network::TcpSocket;
drivers_std::memory::instantiate_global_allocator!();
use alloc::{format, vec::Vec};
use core::{
    future::poll_fn,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use ed25519_dalek::{Signer, SigningKey};
use file_system::{AccessFlags, BaseOperations, Context, CreateFlags, Flags, Path, Permissions};
use io_error::Kind;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

/// The warnings of all threads. The request worker can run on either executor, so a
/// count of the warnings of one thread can miss its warnings.
static WARNINGS: AtomicUsize = AtomicUsize::new(0);

struct WarningCounter;

impl log::LoggerTrait for WarningCounter {
    fn log(&self, record: &log::Record) {
        if record.level == log::Level::Warning {
            WARNINGS.fetch_add(1, Ordering::Relaxed);
        }
        testing_support::logger::Logger.log(record);
    }

    fn enabled(&self, level: log::Level) -> bool {
        testing_support::logger::Logger.enabled(level)
    }

    fn write(&self, arguments: core::fmt::Arguments) {
        testing_support::logger::Logger.write(arguments);
    }
}

struct Server {
    child: Child,
    directory: std::path::PathBuf,
    port: u16,
    authority: rcgen::Certificate,
    output: BufReader<ChildStdout>,
}
impl Server {
    fn start() -> Self {
        let directory = std::env::temp_dir().join(format!("xila-https-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let key = directory.join("key.pem");
        let cert = directory.join("cert.pem");
        let mut parameters = CertificateParams::default();
        parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        parameters.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let authority_key = KeyPair::generate().unwrap();
        let authority = parameters.self_signed(&authority_key).unwrap();
        let issuer = Issuer::new(parameters, authority_key);
        let leaf_key = KeyPair::generate().unwrap();
        let mut parameters = CertificateParams::new(["127.0.0.1".into()]).unwrap();
        parameters.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        std::fs::write(
            &cert,
            parameters.signed_by(&leaf_key, &issuer).unwrap().pem(),
        )
        .unwrap();
        std::fs::write(&key, leaf_key.serialize_pem()).unwrap();
        let mut child = Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/https_server.py"
            ))
            .arg(cert)
            .arg(key)
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3 required");
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut server = Self {
            child,
            directory,
            port: 0,
            authority,
            output,
        };
        server.port = server.line().parse().unwrap();
        server
    }

    fn line(&mut self) -> std::string::String {
        let mut line = std::string::String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim().into()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn install_test_anchor(
    file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    authority: &rcgen::Certificate,
    signing_key: &SigningKey,
) {
    const STORE: &str = "/system/trust/anchors";
    for directory in ["/system/trust", STORE] {
        file_system
            .create_directory_with_permissions(
                task,
                &Path::from_str(directory),
                Permissions::from_octal(0o755).unwrap(),
            )
            .await
            .unwrap();
    }
    let anchor = webpki::anchor_from_trusted_cert(authority.der()).unwrap();
    let digest = Sha256::digest(&anchor.subject);
    let filename = digest
        .iter()
        .fold(alloc::string::String::new(), |mut filename, byte| {
            use core::fmt::Write;
            write!(filename, "{byte:02x}").unwrap();
            filename
        });
    let path = format!("{STORE}/{filename}");
    let mut data = b"XILA-TLS-ANCHORS-V1\0".to_vec();
    for field in [
        anchor.subject.as_ref(),
        anchor.subject_public_key_info.as_ref(),
        &[],
    ] {
        data.extend_from_slice(&u16::try_from(field.len()).unwrap().to_be_bytes());
        data.extend_from_slice(field);
    }
    let signature = signing_key.sign(&data).to_bytes();
    let mut file = virtual_file_system::File::open_with_permissions(
        file_system,
        task,
        Path::from_str(&path),
        Flags::new(
            AccessFlags::Write,
            Some(CreateFlags::CREATE_EXCLUSIVE),
            None,
        ),
        Permissions::from_octal(0o644).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(file.write(&signature).await.unwrap(), signature.len());
    assert_eq!(file.write(&data).await.unwrap(), data.len());
    file.close(file_system).await.unwrap();
}

async fn relay(mut socket: TcpSocket, host_port: u16) {
    socket.accept(Some([127, 0, 0, 1]), 51020).await.unwrap();
    let mut host = std::net::TcpStream::connect(("127.0.0.1", host_port)).unwrap();
    host.set_nonblocking(true).unwrap();
    let mut buffer = [0; 4096];
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    while std::time::Instant::now() < deadline {
        match host.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                let mut sent = 0;
                while sent < n {
                    match socket.write(&buffer[sent..n]).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => sent += n,
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
        match embassy_futures::select::select(
            socket.read(&mut buffer),
            task::sleep(Duration::from_millis(1)),
        )
        .await
        {
            embassy_futures::select::Either::First(Ok(0) | Err(_)) => break,
            embassy_futures::select::Either::First(Ok(n)) => {
                let mut sent = 0;
                while sent < n {
                    match host.write(&buffer[sent..n]) {
                        Ok(0) => return,
                        Ok(n) => sent += n,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            task::sleep(Duration::from_millis(1)).await
                        }
                        Err(_) => return,
                    }
                }
            }
            embassy_futures::select::Either::Second(()) => {}
        }
    }
    socket.close().await;
}

#[task::test]
#[ignore = "requires Python TLS support; local TLS 1.3 end-to-end test"]
async fn https_device_with_real_tls_server() {
    // Before `testing::initialize`, because the first logger stays.
    log::initialize(&WarningCounter).unwrap();
    let standard = testing::initialize(false, false).await;
    let context = standard.context;
    let tasks = context.task_manager;
    static ENTROPY: drivers_shared::devices::RandomDevice = drivers_shared::devices::RandomDevice;
    let manager = Box::leak(Box::new(network::Manager::new(
        tasks,
        context.virtual_file_system,
        context.time_manager,
        &ENTROPY,
    )));
    let spawner = drivers_std::executor::new_thread_executor(tasks).await;
    let task = tasks.get_current_task_identifier().await;
    // Spawning is executor-local: mount from a task sent to the network
    // thread, so the interface runner is spawned there.
    let manager: &'static network::Manager = manager;
    tasks
        .spawn_send(
            task,
            "Mount TLS loopback",
            Some(spawner),
            move |_| async move {
                let (device, controller) = network::create_loopback_device();
                manager
                    .mount_interface(task, "tls-loopback", device, controller, None)
                    .await
            },
        )
        .unwrap()
        .0
        .join()
        .await
        .unwrap();
    let mut interface = virtual_file_system::File::open(
        context.virtual_file_system,
        task,
        "/devices/network/tls-loopback",
        file_system::AccessFlags::Write.into(),
    )
    .await
    .unwrap();
    interface
        .control(
            network::ADD_IP_ADDRESS,
            &network::IpCidrAbi::from(network::IpCidr::new(
                core::net::Ipv4Addr::LOCALHOST.into(),
                8,
            )),
        )
        .await
        .unwrap();
    interface.close(context.virtual_file_system).await.unwrap();
    let mut server = Server::start();
    let signing_key = SigningKey::from_bytes(&[33; 32]);
    install_test_anchor(
        context.virtual_file_system,
        task,
        &server.authority,
        &signing_key,
    )
    .await;
    context
        .time_manager
        .set_realtime(time::RealtimeSample {
            timestamp: context.time_manager.realtime_now().unwrap(),
            source: time::ClockSource::Network,
            resolution: context.time_manager.realtime_resolution(),
            accuracy: None,
        })
        .unwrap();
    let policy =
        network::tls::TrustPolicy::new(signing_key.verifying_key().to_bytes(), None).unwrap();
    let service = manager
        .configure_tls(policy, core::num::NonZeroUsize::MIN)
        .unwrap();
    let device = drivers_shared::devices::HttpDevice::new_https(service, tasks);
    // The application closes the device during the TLS handshake: no server answers the
    // ClientHello. The requests below need the only connection slot.
    let mut listener = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
    listener.with_mutable(|s| s.listen(51022).unwrap()).await;
    let mut context = Context::new_empty();
    device.open(&mut context).unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:51022\r\n\r\n";
    poll_fn(|cx| device.write(&mut context, cx, request, 0))
        .await
        .unwrap();
    listener.accept(Some([127, 0, 0, 1]), 51022).await.unwrap();
    assert!(listener.read(&mut [0; 256]).await.unwrap() > 0);
    device.close(&mut context).unwrap();
    expect_abort(listener, "during the handshake").await;
    for (path, length, truncated) in [
        ("/length", 11, false),
        ("/chunked", 11, false),
        ("/close", 11, false),
        ("/interim", 11, false),
        ("/large", 262144, false),
        ("/truncated", 5, true),
        ("/truncated-chunk", 5, true),
        // The application closes the device before the end of the response.
        ("/stall", 5, false),
    ] {
        let listener = manager.new_tcp_socket(4096, 4096, None).await.unwrap();
        listener.with_mutable(|s| s.listen(51020).unwrap()).await;
        let port = server.port;
        let (relay_task, _) = tasks
            .spawn(
                task::Manager::ROOT_TASK_IDENTIFIER,
                "TLS test relay",
                None,
                move |_| async move {
                    relay(listener, port).await;
                },
            )
            .await
            .unwrap();
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:51020\r\nConnection: close\r\n\r\n");
        let started = std::time::Instant::now();
        let operation = async {
            poll_fn(|cx| device.write(&mut context, cx, request.as_bytes(), 0))
                .await
                .unwrap();
            let mut head = Vec::new();
            let mut buffer = [0; 4096];
            while xila_http::get_body(&head).is_none() {
                let n = poll_fn(|cx| device.read(&mut context, cx, &mut buffer, 0))
                    .await
                    .expect(path);
                assert!(n > 0, "missing head: {path}");
                head.extend_from_slice(&buffer[..n]);
            }
            assert_eq!(
                xila_http::HttpResponseParser::from_buffer(&head).get_status_code(),
                Some(200)
            );
            let mut total = 0;
            let mut body = Vec::new();
            while !(path == "/stall" && total == length) {
                match poll_fn(|cx| device.read(&mut context, cx, &mut buffer, 0)).await {
                    Ok(0) => {
                        assert!(!truncated, "silent truncation: {path}");
                        break;
                    }
                    Ok(n) => {
                        total += n;
                        if path != "/large" {
                            body.extend_from_slice(&buffer[..n]);
                        } else {
                            assert!(buffer[..n].iter().all(|b| *b == b'x'));
                        }
                    }
                    Err(error) => {
                        assert!(truncated, "unexpected {error:?}: {path}");
                        assert_eq!(error, Kind::InputOutput);
                        break;
                    }
                }
            }
            assert_eq!(total, length, "body length: {path}");
            if !truncated && path != "/large" && path != "/stall" {
                assert_eq!(&body, b"hello world");
            }
        };
        assert!(
            matches!(
                embassy_futures::select::select(operation, task::sleep(Duration::from_secs(10)))
                    .await,
                embassy_futures::select::Either::First(())
            ),
            "HTTPS timed out: {path}"
        );
        device.close(&mut context).unwrap();
        relay_task.join().await;
        // Also after an error and a cancellation.
        assert_eq!(server.line(), format!("{path} close_notify"));
        std::println!(
            "HTTPS {path}: {length} body bytes, truncation={truncated}, {:?}",
            started.elapsed()
        );
    }
    plain_http_device_ends_each_connection(manager, tasks).await;
}

/// The device aborts its connection, well before the time limit of the request.
async fn expect_abort(mut listener: TcpSocket, case: &str) {
    let mut buffer = [0; 256];
    let end = embassy_time::with_timeout(embassy_time::Duration::from_secs(5), async {
        loop {
            match listener.read(&mut buffer).await {
                Ok(count) if count > 0 => {}
                end => break end,
            }
        }
    })
    .await;
    assert!(matches!(end, Ok(Err(_))), "not aborted, {case}: {end:?}");
    listener.close_forced().await;
}

/// The plain HTTP device shares its code with the HTTPS device. The server is in the
/// Xila stack, so that it sees how each connection ends.
async fn plain_http_device_ends_each_connection(
    manager: &'static network::Manager,
    tasks: &'static task::Manager,
) {
    const PORT: u16 = 51021;
    // The type of a build without the HTTPS client.
    let device =
        drivers_shared::devices::HttpDevice::<core::convert::Infallible>::new_http(manager, tasks);
    let request = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n");
    // The second time, the application closes the device before the response.
    for stopped in [false, true] {
        let mut listener = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
        listener.with_mutable(|s| s.listen(PORT).unwrap()).await;
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        poll_fn(|cx| device.write(&mut context, cx, request.as_bytes(), 0))
            .await
            .unwrap();
        listener.accept(Some([127, 0, 0, 1]), PORT).await.unwrap();
        let mut buffer = [0; 256];
        assert!(listener.read(&mut buffer).await.unwrap() > 0);
        if !stopped {
            let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
            assert_eq!(listener.write(response).await, Ok(response.len()));
            while poll_fn(|cx| device.read(&mut context, cx, &mut buffer, 0))
                .await
                .unwrap()
                > 0
            {}
        }
        device.close(&mut context).unwrap();
        expect_abort(listener, if stopped { "stopped" } else { "complete" }).await;
    }

    // The application closes the device while the connection opens: no host has this
    // address, so the connection stays open until then.
    let warnings = WARNINGS.load(Ordering::Relaxed);
    let mut context = Context::new_empty();
    device.open(&mut context).unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: 127.0.0.2\r\n\r\n";
    poll_fn(|cx| device.write(&mut context, cx, request, 0))
        .await
        .unwrap();
    task::sleep(Duration::from_millis(200)).await;
    device.close(&mut context).unwrap();
    task::sleep(Duration::from_millis(200)).await;
    assert_eq!(WARNINGS.load(Ordering::Relaxed), warnings);
}
