//! The network widgets: what is connected, one switch per network, and the
//! bytes moved today.

use std::sync::{Mutex, PoisonError};

use chrono::Local;
use openlogi_core::switcher_layout::{NetworkTarget, Reading, ReadingRow};
use sysinfo::Networks;

use super::script::run_limited;
use super::system::{format_bytes, fresh, network_totals};

/// One VPN of the system's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Vpn {
    name: String,
    connected: bool,
}

/// The VPNs in the answer of `scutil --nc list`.
fn parse_vpns(output: &str) -> Vec<Vpn> {
    output
        .lines()
        .filter_map(|line| {
            let (_, state) = line.split_once('(')?;
            let (state, rest) = state.split_once(')')?;
            let (_, name) = rest.split_once('"')?;
            let (name, _) = name.split_once('"')?;
            Some(Vpn {
                name: name.to_owned(),
                connected: state == "Connected",
            })
        })
        .collect()
}

fn vpns() -> Vec<Vpn> {
    run_limited("/usr/sbin/scutil", &["--nc", "list"])
        .map(|output| parse_vpns(&output))
        .unwrap_or_default()
}

/// `(port name, device)` pairs of `networksetup -listallhardwareports`.
fn parse_ports(output: &str) -> Vec<(String, String)> {
    let mut ports = Vec::new();
    let mut name = None;
    for line in output.lines() {
        if let Some(port) = line.strip_prefix("Hardware Port: ") {
            name = Some(port.to_owned());
        } else if let Some(device) = line.strip_prefix("Device: ")
            && let Some(name) = name.take()
        {
            ports.push((name, device.to_owned()));
        }
    }
    ports
}

fn ports() -> Vec<(String, String)> {
    run_limited("/usr/sbin/networksetup", &["-listallhardwareports"])
        .map(|output| parse_ports(&output))
        .unwrap_or_default()
}

fn wifi_device() -> Option<String> {
    ports()
        .into_iter()
        .find_map(|(name, device)| (name == "Wi-Fi").then_some(device))
}

/// The address a device has, or `None` when it is not connected.
fn address(device: &str) -> Option<String> {
    let output = run_limited("/usr/sbin/ipconfig", &["getifaddr", device])?;
    let address = output.trim();
    (!address.is_empty()).then(|| address.to_owned())
}

/// A port's name short enough for several to share one line of a tile.
fn short_port(name: &str) -> &str {
    let lower = name.to_lowercase();
    if lower == "wi-fi" {
        "Wi-Fi"
    } else if lower.contains("lan") || lower.contains("ethernet") {
        "LAN"
    } else if lower.contains("iphone") {
        "iPhone"
    } else if lower.contains("thunderbolt") {
        "Thunderbolt"
    } else {
        name
    }
}

/// Every connected port on one line, such as `LAN + Wi-Fi`. Ports that share a
/// short name are counted, so none is hidden.
fn headline<'a>(ports: impl Iterator<Item = &'a str>) -> String {
    let mut named: Vec<(&str, usize)> = Vec::new();
    for port in ports.map(short_port) {
        match named.iter_mut().find(|(name, _)| *name == port) {
            Some((_, count)) => *count += 1,
            None => named.push((port, 1)),
        }
    }
    if named.is_empty() {
        return "Offline".to_owned();
    }
    named
        .into_iter()
        .map(|(name, count)| match count {
            1 => name.to_owned(),
            _ => format!("{name} \u{d7}{count}"),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The connected networks first, then the connected VPNs. The Wi-Fi name is
/// not read: macOS gives it only to apps with Location access.
pub(super) fn connections() -> Reading {
    if !cfg!(target_os = "macos") {
        return Reading::unavailable();
    }
    let mut rows: Vec<ReadingRow> = ports()
        .into_iter()
        .filter_map(|(label, device)| {
            Some(ReadingRow {
                label,
                value: address(&device)?,
                percent: None,
            })
        })
        .collect();
    let primary = headline(rows.iter().map(|row| row.label.as_str()));
    let on: Vec<String> = vpns()
        .into_iter()
        .filter(|vpn| vpn.connected)
        .map(|vpn| vpn.name)
        .collect();
    let secondary = if on.is_empty() {
        "No VPN".to_owned()
    } else {
        format!("VPN: {}", on.join(", "))
    };
    rows.extend(on.into_iter().map(|label| ReadingRow {
        label,
        value: "VPN".to_owned(),
        percent: None,
    }));
    Reading {
        rows,
        ..fresh(primary, secondary, None)
    }
}

/// Whether `target` is on, or `None` when it does not exist here.
fn is_on(target: &NetworkTarget) -> Option<bool> {
    match target {
        NetworkTarget::Wifi => {
            let device = wifi_device()?;
            let output = run_limited("/usr/sbin/networksetup", &["-getairportpower", &device])?;
            Some(output.trim_end().ends_with("On"))
        }
        NetworkTarget::Vpn(name) => vpns()
            .into_iter()
            .find(|vpn| vpn.name == *name)
            .map(|vpn| vpn.connected),
    }
}

/// The state of one switch. Its line is the name, its value the state.
pub(super) fn switch_reading(target: &NetworkTarget) -> Reading {
    if !cfg!(target_os = "macos") {
        return Reading::unavailable();
    }
    let name = match target {
        NetworkTarget::Wifi => "Wi-Fi",
        NetworkTarget::Vpn(name) => name,
    };
    match is_on(target) {
        Some(on) => fresh(
            if on { "On" } else { "Off" }.to_owned(),
            name.to_owned(),
            None,
        ),
        None => Reading::unavailable(),
    }
}

/// Turn `target` on when it is off, and off when it is on.
pub(crate) fn toggle(target: &NetworkTarget) {
    let Some(on) = is_on(target) else {
        return;
    };
    let done = match target {
        NetworkTarget::Wifi => wifi_device().and_then(|device| {
            let state = if on { "off" } else { "on" };
            run_limited(
                "/usr/sbin/networksetup",
                &["-setairportpower", &device, state],
            )
        }),
        NetworkTarget::Vpn(name) => {
            let verb = if on { "stop" } else { "start" };
            run_limited("/usr/sbin/scutil", &["--nc", verb, name])
        }
    };
    if done.is_none() {
        tracing::warn!(?target, "could not switch the network");
    }
}

/// Today's count: the day, the totals last seen, and the bytes added since.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Usage {
    day: String,
    seen: (u64, u64),
    used: (u64, u64),
}

static USAGE: Mutex<Option<Usage>> = Mutex::new(None);

/// The usage text last written to disk, so an unchanged total is not rewritten.
static SAVED_USAGE: Mutex<Option<String>> = Mutex::new(None);

impl Usage {
    /// Count `now`, the totals since the interfaces came up. Totals below the
    /// last ones mean a restart, so all of them are new.
    fn count(&mut self, day: &str, now: (u64, u64)) {
        if self.day != day {
            *self = Self {
                day: day.to_owned(),
                // Bytes since the last look may belong to either day; a first
                // look of the day starts from here.
                seen: now,
                used: (0, 0),
            };
            return;
        }
        let added = |now: u64, seen: u64| now.checked_sub(seen).unwrap_or(now);
        self.used.0 = self.used.0.saturating_add(added(now.0, self.seen.0));
        self.used.1 = self.used.1.saturating_add(added(now.1, self.seen.1));
        self.seen = now;
    }

    fn parse(text: &str) -> Option<Self> {
        let mut fields = text.split_whitespace();
        let day = fields.next()?.to_owned();
        let mut number = || fields.next()?.parse().ok();
        Some(Self {
            day,
            seen: (number()?, number()?),
            used: (number()?, number()?),
        })
    }

    fn text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.day, self.seen.0, self.seen.1, self.used.0, self.used.1
        )
    }
}

/// Bytes moved today over the physical networks, so a VPN is not counted
/// twice. Counting starts the first time the tile is shown on a day.
pub(super) fn data_usage(networks: &mut Networks) -> Reading {
    networks.refresh(true);
    let now = network_totals(networks, |name| {
        ["en", "eth", "wl", "Wi-Fi", "Ethernet"]
            .iter()
            .any(|p| name.starts_with(p))
    });
    let file = openlogi_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join("switcher-data-usage"));
    let mut held = USAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let usage = held.get_or_insert_with(|| {
        file.as_ref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|text| Usage::parse(&text))
            .unwrap_or_default()
    });
    usage.count(&Local::now().format("%Y-%m-%d").to_string(), now);
    if let Some(file) = file {
        let text = usage.text();
        let mut saved = SAVED_USAGE.lock().unwrap_or_else(PoisonError::into_inner);
        if saved.as_deref() != Some(text.as_str()) {
            match std::fs::write(&file, &text) {
                Ok(()) => *saved = Some(text),
                Err(error) => tracing::debug!(%error, "could not save today's data usage"),
            }
        }
    }
    let (down, up) = usage.used;
    fresh(
        format_bytes(down.saturating_add(up)),
        format!("↓ {}  ↑ {}", format_bytes(down), format_bytes(up)),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vpns_and_ports_are_parsed() {
        let vpns = parse_vpns(concat!(
            "Available network connection services in the current set (*=enabled):\n",
            "* (Connected)      39B72C42 VPN (com.effect) \"My VPN\"    [VPN:com.effect]\n",
            "* (Disconnected)   00CA70A7 PPP --> L2TP       \"home\"   [PPP:L2TP]\n",
        ));
        assert_eq!(vpns.len(), 2);
        assert_eq!((vpns[0].name.as_str(), vpns[0].connected), ("My VPN", true));
        assert_eq!((vpns[1].name.as_str(), vpns[1].connected), ("home", false));
        assert_eq!(
            parse_ports("\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: x\n"),
            [("Wi-Fi".to_owned(), "en0".to_owned())]
        );
    }

    #[test]
    fn every_connected_port_fits_the_headline() {
        assert_eq!(
            headline(["USB 10/100/1000 LAN", "Wi-Fi"].into_iter()),
            "LAN + Wi-Fi"
        );
        assert_eq!(
            headline(["Wi-Fi", "Ethernet", "USB 10/100 LAN"].into_iter()),
            "Wi-Fi + LAN \u{d7}2"
        );
        assert_eq!(headline(std::iter::empty()), "Offline");
    }

    #[test]
    fn usage_counts_within_a_day_and_survives_a_restart() {
        let mut usage = Usage::default();
        usage.count("d1", (100, 10));
        assert_eq!(usage.used, (0, 0));
        usage.count("d1", (150, 15));
        assert_eq!(usage.used, (50, 5));
        // The counters started again from zero.
        usage.count("d1", (20, 2));
        assert_eq!(usage.used, (70, 7));
        assert_eq!(Usage::parse(&usage.text()), Some(usage.clone()));
        usage.count("d2", (30, 3));
        assert_eq!(usage.used, (0, 0));
    }
}
