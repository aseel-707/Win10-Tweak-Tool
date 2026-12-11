use crate::error::{Result, TweakError};
use crate::journal::Journal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{SocketAddr, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsProvider {
    pub id: &'static str,
    pub name: &'static str,
    pub primary_ipv4: &'static str,
    pub secondary_ipv4: &'static str,
    pub primary_ipv6: Option<&'static str>,
    pub doh_template: &'static str,
}

pub const DNS_PROVIDERS: &[DnsProvider] = &[
    DnsProvider {
        id: "dns_cf",
        name: "Cloudflare (1.1.1.1)",
        primary_ipv4: "1.1.1.1",
        secondary_ipv4: "1.0.0.1",
        primary_ipv6: Some("2606:4700:4700::1111"),
        doh_template: "https://cloudflare-dns.com/dns-query",
    },
    DnsProvider {
        id: "dns_cf_malware",
        name: "Cloudflare Security (1.1.1.2)",
        primary_ipv4: "1.1.1.2",
        secondary_ipv4: "1.0.0.2",
        primary_ipv6: Some("2606:4700:4700::1112"),
        doh_template: "https://security.cloudflare-dns.com/dns-query",
    },
    DnsProvider {
        id: "dns_cf_family",
        name: "Cloudflare Family (1.1.1.3)",
        primary_ipv4: "1.1.1.3",
        secondary_ipv4: "1.0.0.3",
        primary_ipv6: Some("2606:4700:4700::1113"),
        doh_template: "https://family.cloudflare-dns.com/dns-query",
    },
    DnsProvider {
        id: "dns_gg",
        name: "Google Public DNS (8.8.8.8)",
        primary_ipv4: "8.8.8.8",
        secondary_ipv4: "8.8.4.4",
        primary_ipv6: Some("2001:4860:4860::8888"),
        doh_template: "https://dns.google/dns-query",
    },
    DnsProvider {
        id: "dns_quad9",
        name: "Quad9 (9.9.9.9)",
        primary_ipv4: "9.9.9.9",
        secondary_ipv4: "149.112.112.112",
        primary_ipv6: Some("2620:fe::fe"),
        doh_template: "https://dns.quad9.net/dns-query",
    },
    DnsProvider {
        id: "dns_adguard",
        name: "AdGuard DNS (AdBlock)",
        primary_ipv4: "94.140.14.14",
        secondary_ipv4: "94.140.15.15",
        primary_ipv6: Some("2a10:50c0::ad1:ff"),
        doh_template: "https://dns.adguard-dns.com/dns-query",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsBenchmarkResult {
    pub id: String,
    pub name: String,
    pub primary_ip: String,
    pub ping_ms: Option<f64>,
    pub reachable: bool,
    #[serde(default)]
    pub supports_doh: bool,
}

fn random_dns_txid() -> [u8; 2] {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0),
    );
    let v = (hasher.finish() & 0xFFFF) as u16;
    v.to_be_bytes()
}

fn measure_udp_dns_latency(ip: &str, timeout: Duration) -> Option<f64> {
    use std::net::UdpSocket;
    let target: SocketAddr = format!("{}:53", ip).parse().ok()?;
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_read_timeout(Some(timeout)).ok()?;
    socket.set_write_timeout(Some(timeout)).ok()?;
    // Connected UDP socket enforces peer source IP/port matching in the OS kernel
    socket.connect(target).ok()?;

    let txid = random_dns_txid();
    // Standard DNS query packet for www.microsoft.com (A record, IN class)
    let packet: [u8; 35] = [
        txid[0], txid[1], // Randomized 16-bit Transaction ID
        0x01, 0x00, // Flags: standard query, RD=1
        0x00, 0x01, // QDCOUNT = 1
        0x00, 0x00, // ANCOUNT = 0
        0x00, 0x00, // NSCOUNT = 0
        0x00, 0x00, // ARCOUNT = 0
        // QNAME: 3www9microsoft3com0
        0x03, b'w', b'w', b'w', 0x09, b'm', b'i', b'c', b'r', b'o', b's', b'o', b'f', b't', 0x03,
        b'c', b'o', b'm', 0x00, // QTYPE: 0x0001 (A)
        0x00, 0x01, // QCLASS: 0x0001 (IN)
        0x00, 0x01,
    ];

    let start = Instant::now();
    socket.send(&packet).ok()?;
    let mut buf = [0u8; 512];
    let len = socket.recv(&mut buf).ok()?;
    let elapsed = start.elapsed();

    if len >= 12 && buf[0] == txid[0] && buf[1] == txid[1] && (buf[2] & 0x80) != 0 {
        Some(elapsed.as_secs_f64() * 1000.0)
    } else {
        None
    }
}

/// Measures DNS query response latency or fallback TCP handshake latency to DNS providers in parallel
pub fn benchmark_dns_providers(timeout_ms: u64) -> Vec<DnsBenchmarkResult> {
    let timeout = Duration::from_millis(timeout_ms.clamp(100, 3000));

    let mut results: Vec<DnsBenchmarkResult> = std::thread::scope(|s| {
        let handles: Vec<_> = DNS_PROVIDERS
            .iter()
            .map(|p| {
                s.spawn(move || {
                    let ping_result =
                        measure_udp_dns_latency(p.primary_ipv4, timeout).or_else(|| {
                            let addr_str = format!("{}:53", p.primary_ipv4);
                            if let Ok(addr) = addr_str.parse::<SocketAddr>() {
                                let start = Instant::now();
                                match TcpStream::connect_timeout(&addr, timeout) {
                                    Ok(_) => {
                                        let elapsed = start.elapsed();
                                        Some(elapsed.as_secs_f64() * 1000.0)
                                    }
                                    Err(_) => None,
                                }
                            } else {
                                None
                            }
                        });

                    DnsBenchmarkResult {
                        id: p.id.to_string(),
                        name: p.name.to_string(),
                        primary_ip: p.primary_ipv4.to_string(),
                        ping_ms: ping_result,
                        reachable: ping_result.is_some(),
                        supports_doh: !p.doh_template.is_empty(),
                    }
                })
            })
            .collect();

        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    // Sort: reachable first with lowest ping ms
    results.sort_by(|a, b| match (a.ping_ms, b.ping_ms) {
        (Some(pa), Some(pb)) => pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.name.cmp(&b.name),
    });

    results
}

/// Discovers active network interface aliases (e.g. Ethernet, Wi-Fi)
pub fn get_active_network_interfaces() -> Vec<String> {
    active_interfaces().unwrap_or_default()
}

fn active_interfaces() -> Result<Vec<String>> {
    let ps = crate::get_system32_exe("powershell.exe")?;
    let script = r#"[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $adapters = @(Get-NetAdapter -Physical -ErrorAction Stop | Where-Object Status -eq 'Up' | Select-Object -ExpandProperty Name); ConvertTo-Json -InputObject $adapters -Compress"#;
    let out = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()?;
    if !out.status.success() {
        return Err(TweakError::Network(format!(
            "Cannot enumerate network adapters: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

pub(crate) fn adapter_guid(alias: &str) -> Result<uuid::Uuid> {
    use windows::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceAliasToLuid, ConvertInterfaceLuidToGuid,
    };
    if !crate::is_valid_powershell_safe_str(alias) {
        return Err(TweakError::Safety("Invalid network interface alias".into()));
    }
    let wide: Vec<_> = alias.encode_utf16().chain(Some(0)).collect();
    let mut luid = Default::default();
    let mut guid = Default::default();
    unsafe {
        ConvertInterfaceAliasToLuid(windows::core::PCWSTR(wide.as_ptr()), &mut luid)
            .ok()
            .and_then(|_| ConvertInterfaceLuidToGuid(&luid, &mut guid).ok())
    }
    .map_err(|e| TweakError::Network(format!("Cannot identify adapter {alias}: {e}")))?;
    Ok(uuid::Uuid::from_u128(guid.to_u128()))
}

pub(crate) fn configured_ipv4_servers(
    value: Option<(String, serde_json::Value)>,
) -> Result<Vec<String>> {
    let Some((kind, value)) = value else {
        return Ok(Vec::new());
    };
    let text = value
        .as_str()
        .filter(|_| kind == "String")
        .ok_or_else(|| TweakError::Network("Invalid static DNS registry value".into()))?;
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|ip| {
            ip.parse::<std::net::Ipv4Addr>()
                .map(|a| a.to_string())
                .map_err(|_| {
                    TweakError::Network(format!("Unsupported static IPv4 DNS address: {ip}"))
                })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TcpGlobalSettings {
    pub autotuninglevel: String,
    pub ecncapability: String,
    pub rss: String,
    pub congestionprovider: String,
}

fn is_valid_autotuning_token(v: &str) -> bool {
    matches!(
        v,
        "disabled" | "highlyrestricted" | "restricted" | "normal" | "experimental"
    )
}

fn is_valid_toggle_token(v: &str) -> bool {
    matches!(v, "disabled" | "enabled" | "default")
}

fn is_valid_congestion_token(v: &str) -> bool {
    matches!(
        v,
        "none" | "ctcp" | "dctcp" | "cubic" | "bbr" | "bbr2" | "newreno" | "default"
    )
}

pub fn parse_netsh_tcp_global_output(
    text: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut autotuninglevel = None;
    let mut ecncapability = None;
    let mut rss = None;

    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some((k, v)) = lower.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if (k.contains("auto-tuning") || k.contains("autotuning"))
                && is_valid_autotuning_token(v)
            {
                autotuninglevel = Some(v.to_string());
            } else if k.contains("ecn capability") && is_valid_toggle_token(v) {
                ecncapability = Some(v.to_string());
            } else if k.contains("receive-side scaling") && is_valid_toggle_token(v) {
                rss = Some(v.to_string());
            }
        }
    }

    (autotuninglevel, ecncapability, rss)
}

pub fn parse_netsh_tcp_supplemental_output(text: &str) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some((k, v)) = lower.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if k.contains("congestion control provider") && is_valid_congestion_token(v) {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn run_netsh_checked(args: &[&str]) -> Result<()> {
    let netsh = crate::get_system32_exe("netsh.exe")?;
    let output = Command::new(netsh)
        .args(args)
        .output()
        .map_err(|e| TweakError::Network(format!("Failed to execute netsh {:?}: {}", args, e)))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(TweakError::Network(format!(
            "netsh {:?} failed ({}): {}",
            args, output.status, detail
        )))
    }
}

/// Queries live Windows TCP global and supplemental congestion settings via netsh with PowerShell CIM fallback for localized OS UIs
pub fn query_tcp_global_settings() -> TcpGlobalSettings {
    let mut autotuninglevel: Option<String> = None;
    let mut ecncapability: Option<String> = None;
    let mut rss: Option<String> = None;
    let mut congestionprovider: Option<String> = None;

    if let Ok(netsh) = crate::get_system32_exe("netsh.exe") {
        if let Ok(out) = Command::new(&netsh)
            .args(["int", "tcp", "show", "global"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let (at, ecn, r) = parse_netsh_tcp_global_output(&text);
                autotuninglevel = at;
                ecncapability = ecn;
                rss = r;
            }
        }

        if let Ok(out) = Command::new(&netsh)
            .args(["int", "tcp", "show", "supplemental"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                congestionprovider = parse_netsh_tcp_supplemental_output(&text);
            }
        }
    }

    // Locale-independent PowerShell CIM fallback if netsh fields were translated or unavailable
    if autotuninglevel.is_none()
        || ecncapability.is_none()
        || rss.is_none()
        || congestionprovider.is_none()
    {
        if let Ok(ps) = crate::get_system32_exe("powershell.exe") {
            if let Ok(out) = Command::new(ps)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$tcp = Get-NetTCPSetting -SettingName Internet -ErrorAction SilentlyContinue; $off = Get-NetOffloadGlobalSetting -ErrorAction SilentlyContinue; [PSCustomObject]@{ AutoTuning = [string]$tcp.AutoTuningLevelLocal; Ecn = [string]$tcp.EcnCapability; Rss = [string]$off.ReceiveSideScaling; Congestion = [string]$tcp.CongestionProvider } | ConvertTo-Json -Compress",
                ])
                .output()
            {
                if out.status.success() {
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        if autotuninglevel.is_none() {
                            if let Some(s) = v.get("AutoTuning").and_then(|x| x.as_str()) {
                                let lower = s.trim().to_ascii_lowercase();
                                if is_valid_autotuning_token(&lower) {
                                    autotuninglevel = Some(lower);
                                }
                            }
                        }
                        if ecncapability.is_none() {
                            if let Some(s) = v.get("Ecn").and_then(|x| x.as_str()) {
                                let lower = s.trim().to_ascii_lowercase();
                                if is_valid_toggle_token(&lower) {
                                    ecncapability = Some(lower);
                                }
                            }
                        }
                        if rss.is_none() {
                            if let Some(s) = v.get("Rss").and_then(|x| x.as_str()) {
                                let lower = s.trim().to_ascii_lowercase();
                                if is_valid_toggle_token(&lower) {
                                    rss = Some(lower);
                                }
                            }
                        }
                        if congestionprovider.is_none() {
                            if let Some(s) = v.get("Congestion").and_then(|x| x.as_str()) {
                                let lower = s.trim().to_ascii_lowercase();
                                if is_valid_congestion_token(&lower) {
                                    congestionprovider = Some(lower);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    TcpGlobalSettings {
        autotuninglevel: autotuninglevel.unwrap_or_else(|| "normal".to_string()),
        ecncapability: ecncapability.unwrap_or_else(|| "disabled".to_string()),
        rss: rss.unwrap_or_else(|| "enabled".to_string()),
        congestionprovider: congestionprovider.unwrap_or_else(|| "cubic".to_string()),
    }
}

/// Restores Windows TCP global parameters from a Journal snapshot entry
pub fn restore_tcp_global_settings(settings: &crate::models::TcpGlobalSnapshotEntry) -> Result<()> {
    let at = settings.autotuninglevel.trim().to_ascii_lowercase();
    if is_valid_autotuning_token(&at) {
        run_netsh_checked(&[
            "int",
            "tcp",
            "set",
            "global",
            &format!("autotuninglevel={}", at),
        ])?;
    }

    let ecn = settings.ecncapability.trim().to_ascii_lowercase();
    if is_valid_toggle_token(&ecn) {
        run_netsh_checked(&[
            "int",
            "tcp",
            "set",
            "global",
            &format!("ecncapability={}", ecn),
        ])?;
    }

    let rss = settings.rss.trim().to_ascii_lowercase();
    if is_valid_toggle_token(&rss) {
        run_netsh_checked(&["int", "tcp", "set", "global", &format!("rss={}", rss)])?;
    }

    let cp = settings.congestionprovider.trim().to_ascii_lowercase();
    if is_valid_congestion_token(&cp) {
        let arg = format!("congestionprovider={}", cp);
        if run_netsh_checked(&[
            "int",
            "tcp",
            "set",
            "supplemental",
            "template=internet",
            &arg,
        ])
        .is_err()
        {
            if cp == "cubic" {
                run_netsh_checked(&[
                    "int",
                    "tcp",
                    "set",
                    "supplemental",
                    "template=internet",
                    "congestionprovider=default",
                ])?;
            } else {
                return Err(TweakError::Network(format!(
                    "Failed to restore TCP congestion provider '{}'",
                    cp
                )));
            }
        }
    }

    Ok(())
}

/// Enables global Receive-Side Scaling (RSS) using checked `netsh` execution,
/// consistent with `apply_tcp_latency_engine` and `restore_tcp_global_settings`.
pub fn enable_rss_checked() -> Result<()> {
    run_netsh_checked(&["int", "tcp", "set", "global", "rss=enabled"])
}

/// Applies latency-optimized TCP/IP tuning with full Journal registration for rollback
pub fn apply_network_latency_tuning(journal: &Journal) -> Result<()> {
    // 1. Multimedia & Network Throttling Index (Disables network packet throttling)
    journal.set_reg(
        "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
        "NetworkThrottlingIndex",
        &json!(0xFFFFFFFFu32),
        "DWord",
    )?;

    // 2. System Responsiveness (Allocates 100% CPU priority to game/app networking)
    journal.set_reg(
        "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
        "SystemResponsiveness",
        &json!(0),
        "DWord",
    )?;

    // NOTE: DefaultTTL / EnableTCPA were removed. DefaultTTL=64 only changes the OS
    // fingerprint (Windows default is 128) and EnableTCPA is a legacy offload switch;
    // neither lowers latency on modern Windows.

    if journal.is_dry_run() {
        return Ok(());
    }

    // Save current netsh TCP state for atomic rollback
    journal.save_tcp_global_original_state()?;

    // Netsh global TCP settings. ECN is deliberately NOT forced on: many home routers and
    // ISP middleboxes mishandle ECN-marked packets, causing stalled or dropped connections.
    run_netsh_checked(&["int", "tcp", "set", "global", "autotuninglevel=normal"])?;
    enable_rss_checked()?;

    // Congestion provider: CUBIC (Windows default), fallback to "default".
    // BBR/BBR2 is deliberately NOT used: on Windows 11 it breaks loopback (localhost) TCP,
    // which freezes apps whose UI talks to a local process (Steam client, game launchers,
    // Electron/CEF apps, dev servers).
    if run_netsh_checked(&[
        "int",
        "tcp",
        "set",
        "supplemental",
        "template=internet",
        "congestionprovider=cubic",
    ])
    .is_err()
    {
        run_netsh_checked(&[
            "int",
            "tcp",
            "set",
            "supplemental",
            "template=internet",
            "congestionprovider=default",
        ])?;
    }

    Ok(())
}

/// Applies TCP/IP latency parameters (network throttling, system responsiveness, autotuning, RSS).
///
/// Legacy values (DisableTaskOffload, EnableDCA, MaxUserPort, TcpTimedWaitDelay, DefaultTTL)
/// were removed: they are ignored or obsolete on Windows 10/11 and only add risk.
pub fn apply_tcp_latency_engine(journal: &Journal) -> Result<()> {
    journal.set_reg(
        "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
        "NetworkThrottlingIndex",
        &json!(0xFFFFFFFFu32),
        "DWord",
    )?;

    journal.set_reg(
        "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
        "SystemResponsiveness",
        &json!(0),
        "DWord",
    )?;

    if journal.is_dry_run() {
        return Ok(());
    }

    journal.save_tcp_global_original_state()?;

    // ECN intentionally not forced (see apply_network_latency_tuning).
    run_netsh_checked(&["int", "tcp", "set", "global", "autotuninglevel=normal"])?;
    enable_rss_checked()?;

    Ok(())
}

/// Applies Gaming NIC Adapter optimizations (disables delayed ACKs & Nagle algorithm)
pub fn apply_gaming_nic_tuning(journal: &Journal) -> Result<()> {
    journal.set_reg(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters",
        "TcpAckFrequency",
        &json!(1),
        "DWord",
    )?;

    journal.set_reg(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters",
        "TCPNoDelay",
        &json!(1),
        "DWord",
    )?;

    if journal.is_dry_run() {
        return Ok(());
    }

    journal.save_tcp_global_original_state()?;

    // Enable Receive Side Scaling (RSS) via checked netsh execution
    enable_rss_checked()?;

    Ok(())
}

/// Configures DNS provider for active network interfaces and records snapshot in Journal
pub fn apply_dns_provider(provider_id: &str, journal: &Journal) -> Result<()> {
    if journal.is_dry_run() {
        return Ok(());
    }
    let provider = DNS_PROVIDERS
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| TweakError::Network(format!("Unknown DNS provider: {}", provider_id)))?;

    let interfaces = active_interfaces()?;
    if interfaces.is_empty() {
        return Err(TweakError::Network(
            "No active network adapters found".into(),
        ));
    }
    let servers = [
        provider.primary_ipv4.to_string(),
        provider.secondary_ipv4.to_string(),
    ];
    for alias in interfaces {
        let guid = adapter_guid(&alias)?;
        journal.capture_dns_state(&alias, guid)?;
        set_ipv4_dns(guid, false, &servers)?;
    }
    Ok(())
}

fn validate_ipv4_dns(automatic: bool, servers: &[String]) -> Result<()> {
    if automatic {
        if !servers.is_empty() {
            return Err(TweakError::Safety(
                "Automatic DNS configuration must not contain static server addresses".into(),
            ));
        }
        return Ok(());
    }
    if servers.is_empty() || servers.len() > 8 {
        return Err(TweakError::Safety("Invalid IPv4 DNS configuration".into()));
    }
    for ip_str in servers {
        let Ok(ip) = ip_str.parse::<std::net::Ipv4Addr>() else {
            return Err(TweakError::Safety("Invalid IPv4 DNS configuration".into()));
        };
        if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
            return Err(TweakError::Safety(format!(
                "Disallowed IPv4 DNS address in configuration: {ip_str}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn verify_existing_adapter_guid(guid: uuid::Uuid) -> Result<()> {
    use windows::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToIndex,
    };
    let mut luid = Default::default();
    let mut index = 0u32;
    unsafe {
        ConvertInterfaceGuidToLuid(&windows::core::GUID::from_u128(guid.as_u128()), &mut luid)
            .ok()
            .and_then(|_| ConvertInterfaceLuidToIndex(&luid, &mut index).ok())
    }
    .map_err(|e| {
        TweakError::Safety(format!(
            "DNS snapshot references unknown or non-existent network adapter GUID {guid}: {e}"
        ))
    })?;
    Ok(())
}

fn set_ipv4_dns(guid: uuid::Uuid, automatic: bool, servers: &[String]) -> Result<()> {
    use windows::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToIndex,
    };
    validate_ipv4_dns(automatic, servers)?;
    let mut luid = Default::default();
    let mut index = 0;
    unsafe {
        ConvertInterfaceGuidToLuid(&windows::core::GUID::from_u128(guid.as_u128()), &mut luid)
            .ok()
            .and_then(|_| ConvertInterfaceLuidToIndex(&luid, &mut index).ok())
    }
    .map_err(|e| TweakError::Network(format!("Cannot locate saved network adapter {guid}: {e}")))?;
    let name = format!("name={index}");
    if automatic {
        return run_netsh_checked(&[
            "interface",
            "ipv4",
            "set",
            "dnsservers",
            &name,
            "source=dhcp",
        ]);
    }
    run_netsh_checked(&[
        "interface",
        "ipv4",
        "set",
        "dnsservers",
        &name,
        "source=static",
        &format!("address={}", servers[0]),
        "validate=no",
    ])?;
    for (i, ip) in servers.iter().enumerate().skip(1) {
        run_netsh_checked(&[
            "interface",
            "ipv4",
            "add",
            "dnsservers",
            &name,
            &format!("address={ip}"),
            &format!("index={}", i + 1),
            "validate=no",
        ])?;
    }
    Ok(())
}

pub fn restore_dns_interface(alias: &str, automatic: bool, servers: &[String]) -> Result<()> {
    validate_ipv4_dns(automatic, servers)?;
    set_ipv4_dns(adapter_guid(alias)?, automatic, servers)
}

pub(crate) fn validate_dns_entry(entry: &crate::models::DnsSnapshotEntry) -> Result<()> {
    if !entry.address_family.eq_ignore_ascii_case("IPv4")
        || !crate::is_valid_powershell_safe_str(&entry.interface_alias)
    {
        return Err(TweakError::Safety(
            "Invalid DNS adapter or unsupported address family".into(),
        ));
    }
    if entry.interface_guid.is_empty() {
        return Err(TweakError::Safety(
            "DNS snapshot entry must specify a valid existing adapter GUID".into(),
        ));
    }
    let guid = uuid::Uuid::parse_str(&entry.interface_guid).map_err(|_| {
        TweakError::Safety(format!(
            "Invalid DNS adapter GUID in snapshot: {:?}",
            entry.interface_guid
        ))
    })?;
    verify_existing_adapter_guid(guid)?;
    if !entry.owners.is_empty()
        && !entry
            .owners
            .iter()
            .all(|owner| DNS_PROVIDERS.iter().any(|p| p.id == owner))
    {
        return Err(TweakError::Safety(format!(
            "DNS snapshot entry references unauthorized owner key(s): {:?}",
            entry.owners
        )));
    }
    validate_ipv4_dns(entry.automatic, &entry.server_addresses)
}

pub(crate) fn validate_doh_entry(entry: &crate::models::DohSnapshotEntry) -> Result<()> {
    if !crate::is_valid_ip_str(&entry.server_address) {
        return Err(TweakError::Safety(format!(
            "Invalid DoH server IP address in snapshot: {:?}",
            entry.server_address
        )));
    }
    if (entry.exists || !entry.doh_template.is_empty())
        && !crate::is_valid_doh_template(&entry.doh_template)
    {
        return Err(TweakError::Safety(format!(
            "Invalid DoH template URL in snapshot: {:?}",
            entry.doh_template
        )));
    }
    if !crate::allowlist::is_allowed_doh_entry(
        &entry.server_address,
        &entry.doh_template,
        entry.exists,
    ) {
        return Err(TweakError::Safety(format!(
            "Unauthorized DoH configuration in snapshot (server={:?}, template={:?}); only known DNS presets are permitted",
            entry.server_address, entry.doh_template
        )));
    }
    Ok(())
}

pub(crate) fn restore_dns_entry(entry: &crate::models::DnsSnapshotEntry) -> Result<()> {
    validate_dns_entry(entry)?;
    let guid = uuid::Uuid::parse_str(&entry.interface_guid)
        .map_err(|e| TweakError::Network(e.to_string()))?;
    set_ipv4_dns(guid, entry.automatic, &entry.server_addresses)
}

/// Restores DNS over HTTPS (DoH) configuration for a given server address
pub fn restore_doh_server(entry: &crate::models::DohSnapshotEntry) -> Result<()> {
    validate_doh_entry(entry)?;

    let ps_exe = crate::get_system32_exe("powershell.exe")?;
    let mut cmd = Command::new(ps_exe);
    cmd.env("WTT_DOH_ADDR", &entry.server_address);

    if entry.exists {
        let auto_up = if entry.auto_upgrade {
            "$true"
        } else {
            "$false"
        };
        let fallback = if entry.allow_fallback_to_udp {
            "$true"
        } else {
            "$false"
        };
        let script = format!(
            "Set-DnsClientDohServerAddress -ServerAddress $env:WTT_DOH_ADDR -DohTemplate $env:WTT_DOH_TPL -AutoUpgrade {} -AllowFallbackToUdp {} -ErrorAction Stop",
            auto_up, fallback
        );
        cmd.env("WTT_DOH_TPL", &entry.doh_template).args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ]);
    } else {
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Remove-DnsClientDohServerAddress -ServerAddress $env:WTT_DOH_ADDR -ErrorAction Stop",
        ]);
    }

    let status = cmd
        .status()
        .map_err(|e| TweakError::Network(format!("Failed to execute DoH restore: {}", e)))?;

    if !status.success() {
        return Err(TweakError::Network(format!(
            "Failed to restore DoH configuration for server {}",
            entry.server_address
        )));
    }
    Ok(())
}

#[cfg(test)]
mod dns_baseline_tests {
    use super::*;
    #[test]
    fn only_explicit_static_ipv4_configuration_is_saved_as_static() {
        assert!(configured_ipv4_servers(None).unwrap().is_empty());
        let parse = |v| configured_ipv4_servers(Some(("String".into(), serde_json::json!(v))));
        assert!(parse("").unwrap().is_empty());
        assert_eq!(parse("1.1.1.1, 8.8.8.8").unwrap(), ["1.1.1.1", "8.8.8.8"]);
        assert!(parse("invalid").is_err());
        assert!(validate_ipv4_dns(false, &[]).is_err());
    }
}
