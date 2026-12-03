//! The system calls behind the network widget. COM must already be initialised on the calling
//! thread (`Gfx::new` does that).
//!
//! `status` uses the Network List Manager and only asks WLAN which adapters are wireless, so the
//! bar can call it freely. `scan`, `wifi_list` are different: since Windows 11 24H2 they need
//! location permission, so only the flyout calls them, i.e. after the user asked to see networks.

use std::ffi::c_void;

use windows::core::{Result, GUID, PCWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_any, wlan_connection_mode_profile, WlanCloseHandle, WlanConnect,
    WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList, WlanOpenHandle, WlanScan,
    WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
    WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::Networking::NetworkListManager::{
    INetwork, INetworkListManager, NetworkListManager, NLM_ENUM_NETWORK_CONNECTED,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::network_logic::{arrange, Link, Status, Wifi};

/// Why there is no list of networks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unavailable {
    /// No wireless adapter (desktops, most VMs), or the WLAN service is not running.
    NoAdapter,
    /// Windows refused: location access is off for this app.
    NeedsLocation,
    Failed,
}

/// An open handle to the WLAN service, closed when dropped.
struct Wlan(HANDLE);

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

impl Wlan {
    unsafe fn open() -> Option<Wlan> {
        let mut version = 0u32;
        let mut handle = HANDLE::default();
        (WlanOpenHandle(2, None, &mut version, &mut handle) == 0).then_some(Wlan(handle))
    }

    /// The wireless adapters.
    unsafe fn interfaces(&self) -> Vec<GUID> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(self.0, None, &mut list) != 0 || list.is_null() {
            return Vec::new();
        }
        // The struct declares one element; the real count is in `dwNumberOfItems`.
        let first = std::ptr::addr_of!((*list).InterfaceInfo).cast();
        let items = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize);
        let guids = items
            .iter()
            .map(
                |item: &windows::Win32::NetworkManagement::WiFi::WLAN_INTERFACE_INFO| {
                    item.InterfaceGuid
                },
            )
            .collect();
        WlanFreeMemory(list as *const c_void);
        guids
    }
}

/// What the machine is connected to right now. Needs no permission.
pub fn status() -> Status {
    unsafe { read_status().unwrap_or_default() }
}

unsafe fn read_status() -> Result<Status> {
    let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
    let wireless = Wlan::open().map_or_else(Vec::new, |wlan| wlan.interfaces());
    let networks = manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;

    let mut status = Status::default();
    loop {
        let mut next: [Option<INetwork>; 1] = [None];
        let mut fetched = 0u32;
        if networks.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
            break;
        }
        let Some(network) = next[0].take() else {
            break;
        };
        let internet = network
            .IsConnectedToInternet()
            .is_ok_and(|value| value.as_bool());
        // With several connections (VPN, virtual adapters) the one with internet names the chip.
        if status.link.is_some() && (status.internet || !internet) {
            continue;
        }
        let mut link = Link::Wired;
        let connections = network.GetNetworkConnections()?;
        loop {
            let mut next = [None];
            let mut fetched = 0u32;
            if connections.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(connection) = next[0].take() else {
                break;
            };
            if wireless.contains(&connection.GetAdapterId()?) {
                link = Link::Wifi;
            }
        }
        status = Status {
            link: Some(link),
            internet,
            name: String::from_utf16_lossy(&network.GetName()?),
        };
    }
    Ok(status)
}

/// Ask the adapters to look for networks again. Results arrive in later `wifi_list` calls.
pub fn scan() {
    unsafe {
        if let Some(wlan) = Wlan::open() {
            for interface in wlan.interfaces() {
                WlanScan(wlan.0, &interface, None, None, None);
            }
        }
    }
}

/// The networks in range of the first wireless adapter.
pub fn wifi_list() -> std::result::Result<Vec<Wifi>, Unavailable> {
    unsafe {
        let wlan = Wlan::open().ok_or(Unavailable::NoAdapter)?;
        let interface = *wlan.interfaces().first().ok_or(Unavailable::NoAdapter)?;

        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let code = WlanGetAvailableNetworkList(wlan.0, &interface, 0, None, &mut list);
        if code == ERROR_ACCESS_DENIED.0 {
            return Err(Unavailable::NeedsLocation);
        }
        if code != 0 || list.is_null() {
            return Err(Unavailable::Failed);
        }

        let first = std::ptr::addr_of!((*list).Network).cast();
        let items = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize);
        let found = items
            .iter()
            .map(
                |item: &windows::Win32::NetworkManagement::WiFi::WLAN_AVAILABLE_NETWORK| {
                    let length = (item.dot11Ssid.uSSIDLength as usize).min(32);
                    let profile = (item.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0)
                        .then(|| from_wide(&item.strProfileName));
                    Wifi {
                        name: String::from_utf8_lossy(&item.dot11Ssid.ucSSID[..length]).into(),
                        signal: item.wlanSignalQuality.min(100),
                        secured: item.bSecurityEnabled.as_bool(),
                        connected: item.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                        profile,
                    }
                },
            )
            .collect();
        WlanFreeMemory(list as *const c_void);
        Ok(arrange(found))
    }
}

/// Start connecting with a saved profile. Success means Windows accepted the request; the
/// connection itself completes (or fails) a few seconds later.
pub fn connect(profile: &str) -> bool {
    unsafe {
        let Some(wlan) = Wlan::open() else {
            return false;
        };
        let Some(&interface) = wlan.interfaces().first() else {
            return false;
        };
        let name: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
        let parameters = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_any,
            dwFlags: 0,
        };
        WlanConnect(wlan.0, &interface, &parameters, None) == 0
    }
}

fn from_wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}
