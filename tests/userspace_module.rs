//! End-to-end tests for the userspace mode: no VpnService/TUN, real iroh mesh,
//! local SOCKS5 TCP/UDP and inbound port forwarding.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use p2p_vpn::{
    config::{Config, DEFAULT_SUBNET, NewConfigOpts},
    invite::InvitePayload,
    mesh::MeshRuntimeOpts,
    userspace::{InboundForward, InboundProtocol, SocksAuth, UserspaceHandle, UserspaceOptions},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};

const WAIT: Duration = Duration::from_secs(20);
const AUTH: &str = "test-auth-token";

fn offline(mut cfg: Config) -> Config {
    cfg.discovery.mdns = false;
    cfg.discovery.pkarr_dns = false;
    cfg.discovery.disable_relays = true;
    cfg
}

fn opts(hostname: &str) -> NewConfigOpts {
    NewConfigOpts {
        hostname: hostname.into(),
        ..Default::default()
    }
}

fn first_config(hostname: &str) -> Config {
    offline(
        Config::new_network(
            "test",
            DEFAULT_SUBNET.parse().unwrap(),
            &iroh::SecretKey::generate(),
            rand::random(),
            opts(hostname),
        )
        .unwrap(),
    )
}

fn join_config(invite: &str, hostname: &str) -> Config {
    let payload = InvitePayload::decode(invite).unwrap();
    offline(Config::from_invite(&payload, &iroh::SecretKey::generate(), opts(hostname)).unwrap())
}

async fn wait_connected(a: &UserspaceHandle, b: &UserspaceHandle) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let a_connected = a
            .mesh()
            .registry()
            .peer(&b.mesh().endpoint_id())
            .is_some_and(|peer| peer.is_connected());
        let b_connected = b
            .mesh()
            .registry()
            .peer(&a.mesh().endpoint_id())
            .is_some_and(|peer| peer.is_connected());
        if a_connected && b_connected {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "mesh did not connect");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn start_node(cfg: Config, inbound: Vec<InboundForward>) -> UserspaceHandle {
    UserspaceHandle::start(
        cfg,
        None,
        UserspaceOptions {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            auth: Some(SocksAuth {
                username: "cynosure".into(),
                password: AUTH.into(),
            }),
            inbound,
            mesh_opts: MeshRuntimeOpts {
                bind_loopback: true,
                ..Default::default()
            },
        },
    )
    .await
    .unwrap()
}

async fn host_tcp_echo() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                loop {
                    let n = match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if socket.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (addr, task)
}

async fn host_udp_echo() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = socket.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut buf = vec![0u8; 65535];
        loop {
            let Ok((n, peer)) = socket.recv_from(&mut buf).await else {
                break;
            };
            let _ = socket.send_to(&buf[..n], peer).await;
        }
    });
    (addr, task)
}

async fn socks_auth(stream: &mut TcpStream) {
    stream.write_all(&[5, 1, 2]).await.unwrap();
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply, [5, 2]);
    let user = b"cynosure";
    let pass = AUTH.as_bytes();
    let mut request = vec![1, user.len() as u8];
    request.extend_from_slice(user);
    request.push(pass.len() as u8);
    request.extend_from_slice(pass);
    stream.write_all(&request).await.unwrap();
    let mut auth_reply = [0u8; 2];
    stream.read_exact(&mut auth_reply).await.unwrap();
    assert_eq!(auth_reply, [1, 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn userspace_tcp_socks_and_inbound_forward() {
    let (tcp_echo, _tcp_echo_task) = host_tcp_echo().await;
    let a = start_node(
        first_config("alpha"),
        vec![InboundForward {
            protocol: InboundProtocol::Tcp,
            virtual_port: 7000,
            local_port: tcp_echo.port(),
            local_ip: Ipv4Addr::LOCALHOST,
        }],
    )
    .await;
    let invite = a.mesh().build_invite().unwrap();
    let b = start_node(join_config(&invite, "bravo"), Vec::new()).await;
    wait_connected(&a, &b).await;

    let mut client = TcpStream::connect(b.socks_addr()).await.unwrap();
    socks_auth(&mut client).await;
    let mut request = vec![5, 1, 0, 1];
    request.extend_from_slice(&a.local_ip().octets());
    request.extend_from_slice(&7000u16.to_be_bytes());
    client.write_all(&request).await.unwrap();
    let mut reply = [0u8; 10];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply, [5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);

    let payload = b"hello through userspace mesh tcp";
    client.write_all(payload).await.unwrap();
    let mut got = vec![0u8; payload.len()];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&got, payload);

    drop(client);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn userspace_socks5_udp_associate_and_inbound_udp_forward() {
    let (udp_echo, _udp_echo_task) = host_udp_echo().await;
    let a = start_node(
        first_config("alpha"),
        vec![InboundForward {
            protocol: InboundProtocol::Udp,
            virtual_port: 9999,
            local_port: udp_echo.port(),
            local_ip: Ipv4Addr::LOCALHOST,
        }],
    )
    .await;
    let invite = a.mesh().build_invite().unwrap();
    let b = start_node(join_config(&invite, "bravo"), Vec::new()).await;
    wait_connected(&a, &b).await;

    let mut control = TcpStream::connect(b.socks_addr()).await.unwrap();
    socks_auth(&mut control).await;
    control.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
    let mut reply = [0u8; 10];
    control.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply[..4], &[5, 0, 0, 1]);
    let relay = SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(reply[4], reply[5], reply[6], reply[7])),
        u16::from_be_bytes([reply[8], reply[9]]),
    );

    let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let payload = b"hello through userspace mesh udp";
    let mut packet = vec![0, 0, 0, 1];
    packet.extend_from_slice(&a.local_ip().octets());
    packet.extend_from_slice(&9999u16.to_be_bytes());
    packet.extend_from_slice(payload);
    client.send_to(&packet, relay).await.unwrap();

    let mut received = vec![0u8; 1024];
    let (n, _) = tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert!(n > 10);
    assert_eq!(&received[..4], &[0, 0, 0, 1]);
    assert_eq!(&received[4..8], &a.local_ip().octets());
    assert_eq!(u16::from_be_bytes([received[8], received[9]]), 9999);
    assert_eq!(&received[10..n], payload);

    drop(control);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn userspace_rejects_wrong_socks_auth() {
    let a = start_node(first_config("alpha"), Vec::new()).await;
    let invite = a.mesh().build_invite().unwrap();
    let b = start_node(join_config(&invite, "bravo"), Vec::new()).await;

    let mut client = TcpStream::connect(b.socks_addr()).await.unwrap();
    client.write_all(&[5, 1, 2]).await.unwrap();
    let mut method = [0u8; 2];
    client.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 2]);
    client.write_all(&[1, 1, b'x', 1, b'y']).await.unwrap();
    let mut denied = [0u8; 2];
    client.read_exact(&mut denied).await.unwrap();
    assert_eq!(denied, [1, 1]);

    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn userspace_udp_associate_atyp_and_clean_shutdown() {
    let b = start_node(first_config("bravo"), Vec::new()).await;

    // UDP ASSOCIATE with IPv6 DST.ADDR ([::]:0) must succeed without rejecting ATYP=4.
    let mut ctrl_v6 = TcpStream::connect(b.socks_addr()).await.unwrap();
    socks_auth(&mut ctrl_v6).await;
    let mut req_v6 = vec![5, 3, 0, 4];
    req_v6.extend_from_slice(&[0u8; 18]);
    ctrl_v6.write_all(&req_v6).await.unwrap();
    let mut reply_v6 = [0u8; 10];
    ctrl_v6.read_exact(&mut reply_v6).await.unwrap();
    assert_eq!(&reply_v6[..4], &[5, 0, 0, 1]);
    let relay_v6 = u16::from_be_bytes([reply_v6[8], reply_v6[9]]);

    // UDP ASSOCIATE with domain DST.ADDR must not perform a failing DNS lookup.
    let mut ctrl_dom = TcpStream::connect(b.socks_addr()).await.unwrap();
    socks_auth(&mut ctrl_dom).await;
    let domain = b"nonexistent.invalid";
    let mut req_dom = vec![5, 3, 0, 3, domain.len() as u8];
    req_dom.extend_from_slice(domain);
    req_dom.extend_from_slice(&0u16.to_be_bytes());
    ctrl_dom.write_all(&req_dom).await.unwrap();
    let mut reply_dom = [0u8; 10];
    ctrl_dom.read_exact(&mut reply_dom).await.unwrap();
    assert_eq!(&reply_dom[..4], &[5, 0, 0, 1]);
    let relay_dom = u16::from_be_bytes([reply_dom[8], reply_dom[9]]);

    // Shut down while both UDP ASSOCIATE control connections are still open.
    tokio::time::timeout(Duration::from_secs(3), b.shutdown())
        .await
        .expect("shutdown timed out");

    // Both UDP relay sockets must have been stopped and closed cleanly.
    assert!(UdpSocket::bind((Ipv4Addr::LOCALHOST, relay_v6)).await.is_ok());
    assert!(UdpSocket::bind((Ipv4Addr::LOCALHOST, relay_dom)).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn userspace_startup_bind_error_cleans_up() {
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let occupied_addr = occupied.local_addr().unwrap();

    let res = UserspaceHandle::start(
        first_config("alpha"),
        None,
        UserspaceOptions {
            bind: occupied_addr,
            mesh_opts: MeshRuntimeOpts {
                bind_loopback: true,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .await;
    assert!(res.is_err());
    drop(occupied);
}
