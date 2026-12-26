//! Stops every pane and the host for a test user-data dir. Refuses without
//! BEEKUMI_USER_DATA_DIR, so it never stops the host of the user's real app.
//! `BEEKUMI_USER_DATA_DIR=/tmp/… cargo run -p beekumi-core --example host_stop`
use beekumi_core::host::client::*;
use beekumi_core::host::paths::current_host_paths;
use beekumi_core::host::protocol::ClientFrame;
use std::time::Duration;

fn main() {
    if std::env::var_os("BEEKUMI_USER_DATA_DIR").is_none() {
        eprintln!("refusing: set BEEKUMI_USER_DATA_DIR to the test copy's dir");
        std::process::exit(2);
    }
    let paths = current_host_paths(&beekumi_core::paths::current_user_data_dir());
    let token = std::fs::read_to_string(&paths.token).expect("token");
    let stream = connect_socket(&paths.socket).expect("no host running");
    let conn = HostConnection::open(
        stream,
        token.trim(),
        "rust-stop",
        "gui",
        Box::new(|_| {}),
        Box::new(|| {}),
        Duration::from_secs(3),
    )
    .expect("hello");
    let r = conn.request(|id| ClientFrame::Shutdown { id, exit: true });
    println!("shutdown host pid {}: {:?}", conn.welcome.pid, r.0);
}
