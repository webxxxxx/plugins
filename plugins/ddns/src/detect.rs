//! Public-IP detection, ported from ddns-rs's `detector.rs`.
//!
//! Differences from the original:
//! * blocking, not async;
//! * `kind = "interface"` is gone (`pnet_datalink` was unix-only and never
//!   worked on Windows);
//! * the result is validated with `std::net::IpAddr` before it reaches a
//!   provider — ddns-rs trusted whatever the echo service returned;
//! * detection runs per address family, so one chain can feed an `A` provider
//!   and an `AAAA` provider in the same config.

use crate::config::{DetectCfg, Family};
use crate::http::Http;
use std::net::IpAddr;
use std::process::{Command, Stdio};
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// Try every entry that can serve `family`, in priority order.
pub fn detect(http: &Http, entries: &[DetectCfg], family: Family) -> Result<String, String> {
    let mut chain: Vec<&DetectCfg> = entries
        .iter()
        .filter(|entry| entry.family().is_none() || entry.family() == Some(family))
        .collect();
    chain.sort_by_key(|entry| entry.priority());

    let mut errors = Vec::new();
    for entry in chain {
        match attempt(http, entry, family) {
            Ok(ip) => return Ok(ip),
            Err(error) => errors.push(error),
        }
    }
    Err(if errors.is_empty() {
        format!("no detector is eligible for {}", family.label())
    } else {
        format!(
            "all {} detectors failed: {}",
            family.label(),
            errors.join("; ")
        )
    })
}

fn attempt(http: &Http, entry: &DetectCfg, family: Family) -> Result<String, String> {
    match entry {
        DetectCfg::Interface { iface, .. } => detect_iface(iface.as_deref(), family),
        DetectCfg::Http { url, timeout, .. } => {
            let text = http.text(
                url,
                timeout
                    .map(Duration::from_millis)
                    .unwrap_or(DEFAULT_TIMEOUT),
            )?;
            parse(&text, family).map_err(|error| format!("{url}: {error}"))
        }
        DetectCfg::Command { cmd, timeout, .. } => {
            let text = run(
                cmd,
                timeout
                    .map(Duration::from_millis)
                    .unwrap_or(DEFAULT_TIMEOUT),
            )?;
            parse(&text, family).map_err(|error| format!("`{cmd}`: {error}"))
        }
    }
}

/// Read a global address off the NICs.
///
/// Private, loopback, link-local, CGNAT and ULA addresses are never published:
/// a DDNS record pointing at one of those is worse than no record at all. With
/// several candidates the first one the OS lists wins (Windows lists the stable
/// address before the privacy/temporary one), and the others are logged.
fn detect_iface(wanted: Option<&str>, family: Family) -> Result<String, String> {
    let interfaces =
        if_addrs::get_if_addrs().map_err(|error| format!("cannot list interfaces: {error}"))?;

    let mut found: Vec<(String, IpAddr)> = Vec::new();
    for interface in interfaces {
        if let Some(wanted) = wanted.map(str::trim).filter(|wanted| !wanted.is_empty()) {
            if !interface
                .name
                .to_lowercase()
                .contains(&wanted.to_lowercase())
            {
                continue;
            }
        }
        let address = match interface.addr {
            if_addrs::IfAddr::V4(v4) => IpAddr::V4(v4.ip),
            if_addrs::IfAddr::V6(v6) => IpAddr::V6(v6.ip),
        };
        if usable(address, family) {
            found.push((interface.name, address));
        }
    }

    match found.first() {
        Some((name, address)) => {
            if found.len() > 1 {
                let others: Vec<String> = found[1..]
                    .iter()
                    .map(|(name, address)| format!("{name} {address}"))
                    .collect();
                crate::log_info!(
                    "interface detector picked {address} on {name}; also saw {}",
                    others.join(", ")
                );
            }
            Ok(address.to_string())
        }
        None => Err(match wanted {
            Some(wanted) => format!(
                "interface `{wanted}` has no global {} address",
                family.label()
            ),
            None => format!("no global {} address on any interface", family.label()),
        }),
    }
}

/// Would publishing this address make sense?
pub(crate) fn usable(address: IpAddr, family: Family) -> bool {
    match (address, family) {
        (IpAddr::V4(v4), Family::V4) => {
            !v4.is_unspecified()
                && !v4.is_loopback()
                && !v4.is_private()
                && !v4.is_link_local()
                && !is_cgnat(v4)
        }
        (IpAddr::V6(v6), Family::V6) => {
            !v6.is_unspecified()
                && !v6.is_loopback()
                && !v6.is_multicast()
                && !v6.is_unicast_link_local()
                && !v6.is_unique_local()
        }
        _ => false,
    }
}

/// 100.64.0.0/10 — carrier NAT. The host's "public" address there is the
/// carrier's, not ours, so a record pointing at it would be wrong.
fn is_cgnat(address: std::net::Ipv4Addr) -> bool {
    matches!(address.octets(), [100, second, ..] if (64..=127).contains(&second))
}

/// A detector must return exactly one address of the wanted family.
fn parse(text: &str, family: Family) -> Result<String, String> {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| "empty response".to_string())?;
    match first.parse::<IpAddr>() {
        Ok(ip @ IpAddr::V4(_)) if family == Family::V4 => Ok(ip.to_string()),
        Ok(ip @ IpAddr::V6(_)) if family == Family::V6 => Ok(ip.to_string()),
        Ok(ip) => Err(format!("got {ip}, wanted {}", family.label())),
        Err(_) => Err(format!("not an IP: {}", crate::truncate(first, 60))),
    }
}

fn run(cmd: &str, timeout: Duration) -> Result<String, String> {
    let mut command = shell(cmd);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;

    // `wait_timeout` without a crate: poll, then kill. A hung `curl` must not
    // wedge the update cycle.
    let mut child = child;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err(format!("command exited with {status}"));
                }
                break;
            }
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50));
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("command timed out".to_string());
                }
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("command timed out".to_string());
            }
            Err(error) => return Err(error.to_string()),
        }
    }

    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if text.trim().is_empty() {
        return Err("command printed nothing".to_string());
    }
    Ok(text)
}

#[cfg(unix)]
fn shell(cmd: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd);
    command
}

#[cfg(windows)]
fn shell(cmd: &str) -> Command {
    let mut command = Command::new("cmd");
    command.arg("/C").arg(cmd);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_wanted_family_only() {
        assert_eq!(parse(" 1.2.3.4 \n", Family::V4).unwrap(), "1.2.3.4");
        assert_eq!(parse("::1", Family::V6).unwrap(), "::1");
        assert!(parse("1.2.3.4", Family::V6).is_err());
        assert!(parse("<html>", Family::V4).is_err());
        assert!(parse("", Family::V4).is_err());
    }

    #[test]
    fn only_global_addresses_are_publishable() {
        let v4 = |text: &str| IpAddr::V4(text.parse().unwrap());
        let v6 = |text: &str| IpAddr::V6(text.parse().unwrap());

        assert!(usable(v4("1.2.3.4"), Family::V4));
        assert!(!usable(v4("192.168.1.5"), Family::V4));
        assert!(!usable(v4("10.0.0.5"), Family::V4));
        assert!(!usable(v4("100.64.1.5"), Family::V4));
        assert!(!usable(v4("169.254.1.5"), Family::V4));
        assert!(!usable(v4("127.0.0.1"), Family::V4));

        assert!(usable(v6("240e:36f:47:4eb4::1"), Family::V6));
        assert!(!usable(v6("fe80::1"), Family::V6));
        assert!(!usable(v6("fd00::1"), Family::V6));
        assert!(!usable(v6("::1"), Family::V6));
        assert!(!usable(v6("240e::1"), Family::V4));
    }

    #[test]
    fn takes_the_first_non_empty_line() {
        assert_eq!(
            parse("\n\n 5.6.7.8 \ntrailing", Family::V4).unwrap(),
            "5.6.7.8"
        );
    }
}
