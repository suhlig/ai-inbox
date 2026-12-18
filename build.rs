use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=swift/AIInboxReminders.swift");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let helper = out_dir.join("ai-inbox-reminders");
    let status = Command::new("swiftc")
        .args(["-O", "-swift-version", "5", "-framework", "EventKit", "-o"])
        .arg(&helper)
        .arg("swift/AIInboxReminders.swift")
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => panic!("swiftc failed with status {status}"),
        Err(err) => panic!("failed to run swiftc: {err}"),
    }
}
