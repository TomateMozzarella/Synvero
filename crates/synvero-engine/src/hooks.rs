use std::net::UdpSocket;
use std::process::Command;

use tracing::{info, warn};

/// Parses a MAC address like `AA:BB:CC:DD:EE:FF` or `AA-BB-CC-DD-EE-FF` into 6 bytes.
pub fn parse_mac_address(raw: &str) -> Result<[u8; 6], String> {
    let cleaned = raw.trim();
    let parts: Vec<&str> = cleaned.split([':', '-']).collect();
    if parts.len() != 6 {
        return Err(format!(
            "Invalid MAC address '{cleaned}': expected 6 hex octets (e.g. AA:BB:CC:DD:EE:FF)"
        ));
    }
    let mut mac = [0u8; 6];
    for (idx, part) in parts.iter().enumerate() {
        mac[idx] = u8::from_str_radix(part, 16)
            .map_err(|_| format!("Invalid hex octet '{part}' in MAC address '{cleaned}'"))?;
    }
    Ok(mac)
}

/// Builds a standard 102-byte Wake-on-LAN magic packet (6 × 0xFF followed by 16 × MAC).
pub fn build_wol_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0u8; 102];
    packet[..6].fill(0xFF);
    for i in 0..16 {
        let start = 6 + i * 6;
        packet[start..start + 6].copy_from_slice(&mac);
    }
    packet
}

/// Sends a Wake-on-LAN magic packet over UDP broadcast (`255.255.255.255:9`).
pub fn send_wol(mac_str: &str) -> Result<(), String> {
    let mac = parse_mac_address(mac_str)?;
    let packet = build_wol_packet(mac);
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("WoL bind failed: {e}"))?;
    socket
        .set_broadcast(true)
        .map_err(|e| format!("WoL broadcast enable failed: {e}"))?;
    socket
        .send_to(&packet, "255.255.255.255:9")
        .map_err(|e| format!("WoL send failed: {e}"))?;
    info!(mac = %mac_str, "Sent Wake-on-LAN magic packet");
    Ok(())
}

/// Executes an optional shell command hook (pre-sync, post-sync, or on-error).
pub fn run_shell_hook(stage: &str, command: &str, job_name: &str) -> Result<(), String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Ok(());
    }

    info!(stage, job = %job_name, "Executing sync hook");
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", trimmed])
            .env("SYNVERO_JOB_NAME", job_name)
            .env("SYNVERO_HOOK_STAGE", stage)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    };

    #[cfg(not(windows))]
    let output = Command::new("sh")
        .args(["-c", trimmed])
        .env("SYNVERO_JOB_NAME", job_name)
        .env("SYNVERO_HOOK_STAGE", stage)
        .output();

    match output {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let msg = format!(
                "{stage} hook exited with status {}: {}",
                out.status,
                stderr.trim()
            );
            warn!(stage, job = %job_name, "{msg}");
            Err(msg)
        }
        Err(err) => {
            let msg = format!("Failed to spawn {stage} hook: {err}");
            warn!(stage, job = %job_name, "{msg}");
            Err(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mac_and_builds_valid_wol_packet() {
        let mac = parse_mac_address("AA:BB:CC:DD:EE:FF").unwrap();
        assert_eq!(mac, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);

        let mac_dash = parse_mac_address("01-23-45-67-89-ab").unwrap();
        assert_eq!(mac_dash, [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB]);

        let pkt = build_wol_packet(mac);
        assert_eq!(pkt.len(), 102);
        assert!(pkt[..6].iter().all(|&b| b == 0xFF));
        assert_eq!(&pkt[6..12], &mac);
        assert_eq!(&pkt[96..102], &mac);
    }

    #[test]
    fn rejects_invalid_mac() {
        assert!(parse_mac_address("not-a-mac").is_err());
        assert!(parse_mac_address("AA:BB:CC:DD:EE").is_err());
    }
}
