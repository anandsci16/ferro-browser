//! Which network adapters the PC has (Wi-Fi, the Windows hotspot, wired LAN).
//!
//! LocalSend in Ferro can be limited to Wi-Fi, so the phone never talks to the ship /
//! office LAN, and Ferro starts the Windows hotspot when Wi-Fi is not connected.

use std::net::Ipv4Addr;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetIf {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    /// a Wi-Fi adapter (including the hotspot's virtual adapter)
    pub wifi: bool,
    /// the Windows Mobile Hotspot adapter
    pub hotspot: bool,
    pub name: String,
}

impl NetIf {
    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        let bits = self.prefix.min(32) as u32;
        if bits == 0 {
            return true;
        }
        let mask = if bits == 32 {
            u32::MAX
        } else {
            !(u32::MAX >> bits)
        };
        (u32::from(self.ip) & mask) == (u32::from(ip) & mask)
    }
}

/// Usable IPv4 interfaces that are up (no loopback / link-local).
#[cfg(windows)]
pub fn interfaces() -> Vec<NetIf> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    const IF_TYPE_IEEE80211: u32 = 71;
    const IF_OPER_STATUS_UP: i32 = 1;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;

    fn wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        // SAFETY: Windows gives NUL-terminated UTF-16 strings
        unsafe {
            while *p.add(len) != 0 && len < 512 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }

    let mut out = Vec::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    let mut ok = false;
    for _ in 0..3 {
        buf = vec![0u64; (size as usize / 8) + 1];
        // SAFETY: buffer is large enough for `size` bytes and 8-byte aligned
        let rc = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if rc == 0 {
            ok = true;
            break;
        }
        if rc != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if !ok {
        return out;
    }
    // SAFETY: walking the linked list Windows filled into `buf`
    unsafe {
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let ad = &*a;
            if ad.OperStatus as i32 == IF_OPER_STATUS_UP {
                let desc = wide(ad.Description);
                let name = wide(ad.FriendlyName);
                let wifi = ad.IfType == IF_TYPE_IEEE80211;
                let mut u = ad.FirstUnicastAddress;
                while !u.is_null() {
                    let ua = &*u;
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() && (*sa).sa_family == AF_INET {
                        let sin = &*(sa as *const SOCKADDR_IN);
                        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr));
                        if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() {
                            let hotspot = wifi
                                && (desc.to_ascii_lowercase().contains("wi-fi direct")
                                    || ip == Ipv4Addr::new(192, 168, 137, 1));
                            out.push(NetIf {
                                ip,
                                prefix: ua.OnLinkPrefixLength,
                                wifi,
                                hotspot,
                                name: if name.is_empty() {
                                    desc.clone()
                                } else {
                                    name.clone()
                                },
                            });
                        }
                    }
                    u = ua.Next;
                }
            }
            a = ad.Next;
        }
    }
    out
}

#[cfg(not(windows))]
pub fn interfaces() -> Vec<NetIf> {
    if_addrs::get_if_addrs()
        .map(|list| {
            list.into_iter()
                .filter(|i| !i.is_loopback())
                .filter_map(|i| match i.addr {
                    if_addrs::IfAddr::V4(v4) if !v4.ip.is_link_local() => {
                        let prefix = u32::from(v4.netmask).count_ones() as u8;
                        let wifi = i.name.starts_with("wl");
                        Some(NetIf {
                            ip: v4.ip,
                            prefix,
                            wifi,
                            hotspot: false,
                            name: i.name.clone(),
                        })
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subnet() {
        let n = NetIf {
            ip: Ipv4Addr::new(192, 168, 137, 1),
            prefix: 24,
            wifi: true,
            hotspot: true,
            name: "x".into(),
        };
        assert!(n.contains(Ipv4Addr::new(192, 168, 137, 77)));
        assert!(!n.contains(Ipv4Addr::new(192, 168, 1, 77)));
    }
}
