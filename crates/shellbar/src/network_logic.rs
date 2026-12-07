//! What the network chip and flyout show, and the rules behind it. No Win32 in here, so it can be
//! unit-tested anywhere; the system calls are in `network.rs`.

/// How the machine is connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Wifi,
    Wired,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// `None` when no network is connected.
    pub link: Option<Link>,
    /// Whether Windows can reach the internet.
    pub internet: bool,
    /// The connected network's name, as Windows shows it.
    pub name: String,
}

impl Status {
    /// The word on the bar chip.
    pub fn chip_text(&self) -> &'static str {
        match (self.link, self.internet) {
            (None, _) => "OFF",
            (Some(_), false) => "LOCAL",
            (Some(Link::Wifi), true) => "WIFI",
            (Some(Link::Wired), true) => "LAN",
        }
    }

    /// The line at the top of the flyout.
    pub fn summary(&self) -> &'static str {
        match (self.link, self.internet) {
            (None, _) => "NOT CONNECTED",
            (Some(_), false) => "NO INTERNET",
            (Some(Link::Wifi), true) => "ONLINE / WI-FI",
            (Some(Link::Wired), true) => "ONLINE / WIRED",
        }
    }
}

/// One Wi-Fi network in range.
#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub name: String,
    /// 0..=100.
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    /// The saved Windows profile for it, which is what lets us connect without a password.
    pub profile: Option<String>,
}

/// Windows lists a network once per saved profile and security type. Merge those into one entry
/// per name, drop hidden (nameless) ones, and order them: connected, then saved, then by signal.
pub fn arrange(found: Vec<Wifi>) -> Vec<Wifi> {
    let mut merged: Vec<Wifi> = Vec::new();
    for network in found.into_iter().filter(|n| !n.name.is_empty()) {
        match merged.iter_mut().find(|n| n.name == network.name) {
            Some(existing) => {
                existing.signal = existing.signal.max(network.signal);
                existing.secured |= network.secured;
                existing.connected |= network.connected;
                if existing.profile.is_none() {
                    existing.profile = network.profile;
                }
            }
            None => merged.push(network),
        }
    }
    merged.sort_by(|a, b| {
        (b.connected, b.profile.is_some(), b.signal)
            .cmp(&(a.connected, a.profile.is_some(), a.signal))
            .then_with(|| a.name.cmp(&b.name))
    });
    merged
}

/// How many of the four signal bars to light.
pub fn bars(signal: u32) -> u32 {
    match signal {
        0 => 0,
        1..=25 => 1,
        26..=50 => 2,
        51..=75 => 3,
        _ => 4,
    }
}

/// What clicking a network does.
#[derive(Debug, PartialEq)]
pub enum Choice {
    /// Connect with this saved profile.
    Connect(String),
    /// Never joined before: Windows' own settings ask for the password.
    Settings,
    /// Already connected.
    Nothing,
}

pub fn choose(network: &Wifi) -> Choice {
    if network.connected {
        Choice::Nothing
    } else if let Some(profile) = &network.profile {
        Choice::Connect(profile.clone())
    } else {
        Choice::Settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wifi(name: &str, signal: u32, connected: bool, profile: Option<&str>) -> Wifi {
        Wifi {
            name: name.to_string(),
            signal,
            secured: true,
            connected,
            profile: profile.map(str::to_string),
        }
    }

    #[test]
    fn chip_words() {
        let status = |link, internet| Status {
            link,
            internet,
            name: String::new(),
        };
        assert_eq!(status(None, false).chip_text(), "OFF");
        assert_eq!(status(Some(Link::Wifi), false).chip_text(), "LOCAL");
        assert_eq!(status(Some(Link::Wifi), true).chip_text(), "WIFI");
        assert_eq!(status(Some(Link::Wired), true).chip_text(), "LAN");
    }

    #[test]
    fn duplicates_merge_and_hidden_networks_are_dropped() {
        let list = arrange(vec![
            wifi("home", 40, false, None),
            wifi("", 90, false, None),
            wifi("home", 70, true, Some("home")),
        ]);
        assert_eq!(list, [wifi("home", 70, true, Some("home"))]);
    }

    #[test]
    fn connected_first_then_saved_then_strongest() {
        let list = arrange(vec![
            wifi("strong", 90, false, None),
            wifi("saved", 30, false, Some("saved")),
            wifi("current", 10, true, Some("current")),
            wifi("weak", 20, false, None),
        ]);
        let names: Vec<&str> = list.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["current", "saved", "strong", "weak"]);
    }

    #[test]
    fn signal_bars() {
        assert_eq!(
            [0, 1, 25, 26, 50, 51, 75, 76, 100].map(bars),
            [0, 1, 1, 2, 2, 3, 3, 4, 4]
        );
    }

    #[test]
    fn clicking_connects_only_saved_networks() {
        assert_eq!(choose(&wifi("a", 50, true, Some("a"))), Choice::Nothing);
        assert_eq!(
            choose(&wifi("a", 50, false, Some("p"))),
            Choice::Connect("p".to_string())
        );
        assert_eq!(choose(&wifi("a", 50, false, None)), Choice::Settings);
    }
}
