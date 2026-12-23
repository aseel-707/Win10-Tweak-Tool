use crate::error::{Result, TweakError};
use crate::journal::Journal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{SocketAddr, TcpStream};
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveInterface {
    pub alias: String,
    pub guid: uuid::Uuid,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsBatchTarget {
    pub index: u32,
    pub automatic: bool,
    pub servers: Vec<String>,
}

const IF_FLAG_HARDWARE_INTERFACE: u8 = 0x01;
const IF_FLAG_FILTER_INTERFACE: u8 = 0x02;

fn is_active_hardware_interface(
    oper_status: windows::Win32::NetworkManagement::Ndis::IF_OPER_STATUS,
    flags_bitfield: u8,
    access_type: windows::Win32::NetworkManagement::Ndis::NET_IF_ACCESS_TYPE,
    alias: &str,
) -> bool {
    use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_IF_ACCESS_LOOPBACK};
    oper_status == IfOperStatusUp
        && (flags_bitfield & IF_FLAG_HARDWARE_INTERFACE) != 0
        && (flags_bitfield & IF_FLAG_FILTER_INTERFACE) == 0
        && access_type != NET_IF_ACCESS_LOOPBACK
        && !alias.is_empty()
}

fn utf16_nul_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub(crate) fn ipv4_interface_reg_path(guid: uuid::Uuid) -> String {
    format!(r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{{{guid}}}")
}

fn has_ipv4_interface_config(guid: uuid::Uuid) -> bool {
    crate::registry::reg_key_exists(&ipv4_interface_reg_path(guid))
}

fn filter_ipv4_interfaces(
    interfaces: Vec<ActiveInterface>,
    has_ipv4: impl Fn(uuid::Uuid) -> bool,
) -> Vec<ActiveInterface> {
    interfaces
        .into_iter()
        .filter(|iface| has_ipv4(iface.guid))
        .collect()
}

/// Discovers active IPv4-configured network interface aliases (e.g. Ethernet, Wi-Fi)
pub fn get_active_network_interfaces() -> Vec<String> {
    active_interfaces()
        .map(|ifaces| ifaces.into_iter().map(|i| i.alias).collect())
        .unwrap_or_default()
}

pub(crate) type AdapterDnsList = Vec<(String, std::result::Result<Vec<String>, String>)>;

/// A successful empty list means DHCP/automatic; a failed read or parse is
/// retained per adapter so it cannot be mistaken for DHCP.
pub(crate) fn query_active_adapter_dns() -> Result<AdapterDnsList> {
    Ok(query_active_adapter_dns_with(
        active_interfaces()?,
        |path| crate::registry::reg_get_raw_with_key_status(path, "NameServer"),
    ))
}

fn query_active_adapter_dns_with(
    interfaces: Vec<ActiveInterface>,
    mut read: impl FnMut(&str) -> Result<(bool, Option<(String, serde_json::Value)>)>,
) -> AdapterDnsList {
    interfaces
        .into_iter()
        .map(|iface| {
            let servers = read(&ipv4_interface_reg_path(iface.guid))
                .and_then(|(exists, configured)| {
                    if !exists {
                        return Err(TweakError::Network(
                            "IPv4 adapter registry key disappeared".into(),
                        ));
                    }
                    configured_ipv4_servers(configured)
                })
                .map_err(|e| e.to_string());
            (iface.alias, servers)
        })
        .collect()
}

fn active_interfaces() -> Result<Vec<ActiveInterface>> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};

    struct MibTableGuard(*mut MIB_IF_TABLE2);
    impl Drop for MibTableGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { FreeMibTable(self.0 as *const core::ffi::c_void) };
            }
        }
    }

    let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    let status = unsafe { GetIfTable2(&mut table_ptr) };
    status
        .ok()
        .map_err(|e| TweakError::Network(format!("Cannot enumerate network adapters: {e}")))?;

    let _guard = MibTableGuard(table_ptr);
    if table_ptr.is_null() {
        return Ok(Vec::new());
    }

    let rows = unsafe {
        let count = (*table_ptr).NumEntries as usize;
        std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count)
    };

    let mut result = Vec::new();
    for row in rows {
        let alias = utf16_nul_to_string(&row.Alias);
        if is_active_hardware_interface(
            row.OperStatus,
            row.InterfaceAndOperStatusFlags._bitfield,
            row.AccessType,
            &alias,
        ) {
            result.push(ActiveInterface {
                alias,
                guid: uuid::Uuid::from_u128(row.InterfaceGuid.to_u128()),
                index: row.InterfaceIndex,
            });
        }
    }
    Ok(filter_ipv4_interfaces(result, has_ipv4_interface_config))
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

#[derive(Default)]
pub(crate) struct TcpGlobalFields {
    pub(crate) autotuninglevel: Option<String>,
    pub(crate) ecncapability: Option<String>,
    pub(crate) rss: Option<String>,
    pub(crate) congestionprovider: Option<String>,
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
    let output = crate::system32_command("netsh.exe")?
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

fn parse_netsh_script_line_args(line: &str) -> Result<Vec<&str>> {
    if line.is_empty()
        || line.chars().any(char::is_control)
        || line.contains('"')
        || line.contains('\'')
    {
        return Err(TweakError::Safety(
            "Invalid netsh script command line".into(),
        ));
    }

    let args: Vec<&str> = line.split_whitespace().collect();
    if args.is_empty() {
        return Err(TweakError::Safety(
            "Invalid netsh script command line".into(),
        ));
    }

    Ok(args)
}

fn run_netsh_script_lines_with<F>(lines: &[String], mut run_cmd: F) -> Result<()>
where
    F: FnMut(&[&str]) -> Result<()>,
{
    if lines.is_empty() {
        return Ok(());
    }

    let parsed_commands = lines
        .iter()
        .map(|line| parse_netsh_script_line_args(line))
        .collect::<Result<Vec<_>>>()?;

    for args in parsed_commands {
        run_cmd(&args)?;
    }

    Ok(())
}

fn run_netsh_script_checked(lines: &[String]) -> Result<()> {
    run_netsh_script_lines_with(lines, run_netsh_checked)
}

fn is_english_ui_language_id(lang_id: u16) -> bool {
    (lang_id & 0x3FF) == 0x09
}

fn is_english_ui_language() -> bool {
    let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    is_english_ui_language_id(lang_id)
}

fn parse_ps_cim_tcp_json(
    bytes: &[u8],
    autotuninglevel: &mut Option<String>,
    ecncapability: &mut Option<String>,
    rss: &mut Option<String>,
    congestionprovider: &mut Option<String>,
) {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) {
        if autotuninglevel.is_none() {
            if let Some(s) = v.get("AutoTuning").and_then(|x| x.as_str()) {
                let lower = s.trim().to_ascii_lowercase();
                if is_valid_autotuning_token(&lower) {
                    *autotuninglevel = Some(lower);
                }
            }
        }
        if ecncapability.is_none() {
            if let Some(s) = v.get("Ecn").and_then(|x| x.as_str()) {
                let lower = s.trim().to_ascii_lowercase();
                if is_valid_toggle_token(&lower) {
                    *ecncapability = Some(lower);
                }
            }
        }
        if rss.is_none() {
            if let Some(s) = v.get("Rss").and_then(|x| x.as_str()) {
                let lower = s.trim().to_ascii_lowercase();
                if is_valid_toggle_token(&lower) {
                    *rss = Some(lower);
                }
            }
        }
        if congestionprovider.is_none() {
            if let Some(s) = v.get("Congestion").and_then(|x| x.as_str()) {
                let lower = s.trim().to_ascii_lowercase();
                if is_valid_congestion_token(&lower) {
                    *congestionprovider = Some(lower);
                }
            }
        }
    }
}

fn query_tcp_global_fields_with<FG, FS, FP>(
    is_english_ui: bool,
    run_netsh_global: FG,
    run_netsh_supplemental: FS,
    run_ps_cim: FP,
) -> TcpGlobalFields
where
    FG: FnOnce() -> Option<String> + Send,
    FS: FnOnce() -> Option<String> + Send,
    FP: FnOnce() -> Option<Vec<u8>>,
{
    let mut autotuninglevel: Option<String> = None;
    let mut ecncapability: Option<String> = None;
    let mut rss: Option<String> = None;
    let mut congestionprovider: Option<String> = None;

    if is_english_ui {
        let (global_out, supp_out) = std::thread::scope(|s| {
            let h_global = s.spawn(run_netsh_global);
            let h_supp = s.spawn(run_netsh_supplemental);
            (h_global.join().ok().flatten(), h_supp.join().ok().flatten())
        });

        if let Some(text) = global_out {
            let (at, ecn, r) = parse_netsh_tcp_global_output(&text);
            autotuninglevel = at;
            ecncapability = ecn;
            rss = r;
        }
        if let Some(text) = supp_out {
            congestionprovider = parse_netsh_tcp_supplemental_output(&text);
        }
    }

    // Locale-independent PowerShell CIM fallback (or direct path on non-English UI locales)
    if autotuninglevel.is_none()
        || ecncapability.is_none()
        || rss.is_none()
        || congestionprovider.is_none()
    {
        if let Some(bytes) = run_ps_cim() {
            parse_ps_cim_tcp_json(
                &bytes,
                &mut autotuninglevel,
                &mut ecncapability,
                &mut rss,
                &mut congestionprovider,
            );
        }
    }

    TcpGlobalFields {
        autotuninglevel,
        ecncapability,
        rss,
        congestionprovider,
    }
}

impl TcpGlobalFields {
    fn into_verified_baseline(self) -> Result<TcpGlobalSettings> {
        match (
            self.autotuninglevel,
            self.ecncapability,
            self.rss,
            self.congestionprovider,
        ) {
            (Some(autotuninglevel), Some(ecncapability), Some(rss), Some(congestionprovider)) => {
                Ok(TcpGlobalSettings {
                    autotuninglevel,
                    ecncapability,
                    rss,
                    congestionprovider,
                })
            }
            (at, ecn, r, cp) => {
                let mut missing = Vec::with_capacity(4);
                if at.is_none() {
                    missing.push("autotuninglevel");
                }
                if ecn.is_none() {
                    missing.push("ecncapability");
                }
                if r.is_none() {
                    missing.push("rss");
                }
                if cp.is_none() {
                    missing.push("congestionprovider");
                }
                Err(TweakError::Network(format!(
                    "Failed to query verified Windows TCP global settings baseline (missing or unparseable fields: {})",
                    missing.join(", ")
                )))
            }
        }
    }
}

#[cfg(test)]
fn query_tcp_global_settings_with<FG, FS, FP>(
    is_english_ui: bool,
    run_netsh_global: FG,
    run_netsh_supplemental: FS,
    run_ps_cim: FP,
) -> Result<TcpGlobalSettings>
where
    FG: FnOnce() -> Option<String> + Send,
    FS: FnOnce() -> Option<String> + Send,
    FP: FnOnce() -> Option<Vec<u8>>,
{
    query_tcp_global_fields_with(
        is_english_ui,
        run_netsh_global,
        run_netsh_supplemental,
        run_ps_cim,
    )
    .into_verified_baseline()
}

/// Queries live Windows TCP global and supplemental congestion settings via parallel netsh on English UIs,
/// or directly via PowerShell CIM on non-English OS UIs. Returns an error if any required field
/// cannot be queried or parsed rather than substituting guessed defaults.
pub fn query_tcp_global_settings() -> Result<TcpGlobalSettings> {
    query_tcp_global_fields().into_verified_baseline()
}

/// Collects only observed fields for read-only per-tweak verification.
pub(crate) fn query_tcp_global_fields() -> TcpGlobalFields {
    let netsh_path = crate::get_system32_exe("netsh.exe").ok();
    let netsh_global = netsh_path.clone();
    let netsh_supp = netsh_path;

    query_tcp_global_fields_with(
        is_english_ui_language(),
        move || {
            let netsh = netsh_global?;
            let out = crate::hidden_command(netsh)
                .args(["int", "tcp", "show", "global"])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        },
        move || {
            let netsh = netsh_supp?;
            let out = crate::hidden_command(netsh)
                .args(["int", "tcp", "show", "supplemental"])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        },
        || {
            let mut cmd = crate::system32_command("powershell.exe").ok()?;
            let out = cmd
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$tcp = Get-NetTCPSetting -SettingName Internet -ErrorAction SilentlyContinue; $off = Get-NetOffloadGlobalSetting -ErrorAction SilentlyContinue; [PSCustomObject]@{ AutoTuning = [string]$tcp.AutoTuningLevelLocal; Ecn = [string]$tcp.EcnCapability; Rss = [string]$off.ReceiveSideScaling; Congestion = [string]$tcp.CongestionProvider } | ConvertTo-Json -Compress",
                ])
                .output()
                .ok()?;
            out.status.success().then_some(out.stdout)
        },
    )
}

fn build_tcp_global_set_args(autotuninglevel: &str, ecncapability: &str, rss: &str) -> Vec<String> {
    let mut args = Vec::with_capacity(3);

    let at = autotuninglevel.trim().to_ascii_lowercase();
    if is_valid_autotuning_token(&at) {
        args.push(format!("autotuninglevel={at}"));
    }

    let ecn = ecncapability.trim().to_ascii_lowercase();
    if is_valid_toggle_token(&ecn) {
        args.push(format!("ecncapability={ecn}"));
    }

    let rss_val = rss.trim().to_ascii_lowercase();
    if is_valid_toggle_token(&rss_val) {
        args.push(format!("rss={rss_val}"));
    }

    args
}

fn restore_tcp_global_settings_with<F>(
    settings: &crate::models::TcpGlobalSnapshotEntry,
    mut run_netsh: F,
) -> Result<()>
where
    F: FnMut(&[&str]) -> Result<()>,
{
    let global_params = build_tcp_global_set_args(
        &settings.autotuninglevel,
        &settings.ecncapability,
        &settings.rss,
    );
    if !global_params.is_empty() {
        let mut cmd_args: Vec<&str> = Vec::with_capacity(4 + global_params.len());
        cmd_args.extend_from_slice(&["int", "tcp", "set", "global"]);
        cmd_args.extend(global_params.iter().map(String::as_str));
        run_netsh(&cmd_args)?;
    }

    let cp = settings.congestionprovider.trim().to_ascii_lowercase();
    if is_valid_congestion_token(&cp) {
        let arg = format!("congestionprovider={}", cp);
        if run_netsh(&[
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
                run_netsh(&[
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

/// Restores Windows TCP global parameters from a Journal snapshot entry in coalesced netsh calls
pub fn restore_tcp_global_settings(settings: &crate::models::TcpGlobalSnapshotEntry) -> Result<()> {
    restore_tcp_global_settings_with(settings, run_netsh_checked)
}

fn apply_tcp_global_params_with<F>(
    journal: &Journal,
    params: &[(&str, &str)],
    mut run_netsh: F,
) -> Result<bool>
where
    F: FnMut(&[&str]) -> Result<()>,
{
    let pending = journal.filter_pending_tcp_params(params);
    if pending.is_empty() {
        return Ok(false);
    }

    let owned_args: Vec<String> = pending.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut cmd_args: Vec<&str> = Vec::with_capacity(4 + owned_args.len());
    cmd_args.extend_from_slice(&["int", "tcp", "set", "global"]);
    cmd_args.extend(owned_args.iter().map(String::as_str));

    run_netsh(&cmd_args)?;
    journal.record_applied_tcp_params(&pending);
    Ok(true)
}

fn apply_tcp_supplemental_congestion_with<F>(
    journal: &Journal,
    preferred: &str,
    fallback: Option<&str>,
    mut run_netsh: F,
) -> Result<bool>
where
    F: FnMut(&[&str]) -> Result<()>,
{
    const SUPPLEMENTAL_KEY: &str = "supplemental.congestionprovider";
    if journal
        .filter_pending_tcp_params(&[(SUPPLEMENTAL_KEY, preferred)])
        .is_empty()
    {
        return Ok(false);
    }

    let preferred_arg = format!("congestionprovider={preferred}");
    if run_netsh(&[
        "int",
        "tcp",
        "set",
        "supplemental",
        "template=internet",
        &preferred_arg,
    ])
    .is_ok()
    {
        journal.record_applied_tcp_params(&[(SUPPLEMENTAL_KEY, preferred)]);
        return Ok(true);
    }

    if let Some(fb) = fallback {
        let fb_arg = format!("congestionprovider={fb}");
        run_netsh(&[
            "int",
            "tcp",
            "set",
            "supplemental",
            "template=internet",
            &fb_arg,
        ])?;
        journal.record_applied_tcp_params(&[(SUPPLEMENTAL_KEY, preferred)]);
        return Ok(true);
    }

    Err(TweakError::Network(format!(
        "Failed to set TCP congestion provider '{preferred}'"
    )))
}

fn apply_tcp_global_with_baseline<FQ, FN>(
    journal: &Journal,
    params: &[(&str, &str)],
    query_tcp: FQ,
    run_netsh: FN,
) -> Result<bool>
where
    FQ: FnOnce() -> Result<TcpGlobalSettings>,
    FN: FnMut(&[&str]) -> Result<()>,
{
    journal.save_tcp_global_original_state_with(query_tcp)?;
    apply_tcp_global_params_with(journal, params, run_netsh)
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

    // Save current netsh TCP state for atomic rollback, then apply global TCP settings in a
    // single coalesced invocation. ECN is deliberately NOT forced on: many home routers and ISP
    // middleboxes mishandle ECN-marked packets, causing stalled or dropped connections.
    apply_tcp_global_with_baseline(
        journal,
        &[("autotuninglevel", "normal"), ("rss", "enabled")],
        query_tcp_global_settings,
        run_netsh_checked,
    )?;

    // Congestion provider: CUBIC (Windows default), fallback to "default".
    // BBR/BBR2 is deliberately NOT used: on Windows 11 it breaks loopback (localhost) TCP,
    // which freezes apps whose UI talks to a local process (Steam client, game launchers,
    // Electron/CEF apps, dev servers).
    apply_tcp_supplemental_congestion_with(journal, "cubic", Some("default"), run_netsh_checked)?;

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

    // ECN intentionally not forced (see apply_network_latency_tuning).
    apply_tcp_global_with_baseline(
        journal,
        &[("autotuninglevel", "normal"), ("rss", "enabled")],
        query_tcp_global_settings,
        run_netsh_checked,
    )?;

    Ok(())
}

/// Applies Gaming NIC Adapter optimizations (disables delayed ACKs & Nagle algorithm)
///
/// `TcpAckFrequency` / `TCPNoDelay` are per-interface values: Windows only reads them from
/// `Tcpip\Parameters\Interfaces\{GUID}`, so writing them to the global `Tcpip\Parameters`
/// key has no effect. They are written for every active IPv4 hardware adapter.
pub fn apply_gaming_nic_tuning(journal: &Journal) -> Result<()> {
    let interfaces = active_interfaces()?;
    if interfaces.is_empty() && !journal.is_dry_run() {
        return Err(TweakError::Network(
            "No active network adapters found".into(),
        ));
    }

    for iface in &interfaces {
        let reg_path = ipv4_interface_reg_path(iface.guid);
        journal.set_reg(&reg_path, "TcpAckFrequency", &json!(1), "DWord")?;
        journal.set_reg(&reg_path, "TCPNoDelay", &json!(1), "DWord")?;
    }

    if journal.is_dry_run() {
        return Ok(());
    }

    // Save current netsh TCP state for atomic rollback, then enable Receive Side Scaling (RSS)
    // via checked, transaction-deduplicated netsh execution.
    apply_tcp_global_with_baseline(
        journal,
        &[("rss", "enabled")],
        query_tcp_global_settings,
        run_netsh_checked,
    )?;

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
    let servers = vec![
        provider.primary_ipv4.to_string(),
        provider.secondary_ipv4.to_string(),
    ];
    let mut targets = Vec::with_capacity(interfaces.len());
    for iface in interfaces {
        journal.capture_dns_state(&iface.alias, iface.guid)?;
        targets.push(DnsBatchTarget {
            index: iface.index,
            automatic: false,
            servers: servers.clone(),
        });
    }
    apply_ipv4_dns_batch(&targets)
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

fn interface_index_from_guid(guid: uuid::Uuid) -> Result<u32> {
    use windows::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToIndex,
    };
    let mut luid = Default::default();
    let mut index = 0;
    unsafe {
        ConvertInterfaceGuidToLuid(&windows::core::GUID::from_u128(guid.as_u128()), &mut luid)
            .ok()
            .and_then(|_| ConvertInterfaceLuidToIndex(&luid, &mut index).ok())
    }
    .map_err(|e| TweakError::Network(format!("Cannot locate saved network adapter {guid}: {e}")))?;
    Ok(index)
}

fn build_ipv4_dns_netsh_lines(
    index: u32,
    automatic: bool,
    servers: &[String],
) -> Result<Vec<String>> {
    validate_ipv4_dns(automatic, servers)?;
    let name = format!("name={index}");
    if automatic {
        return Ok(vec![format!(
            "interface ipv4 set dnsservers {name} source=dhcp"
        )]);
    }

    let mut lines = Vec::with_capacity(servers.len());
    lines.push(format!(
        "interface ipv4 set dnsservers {name} source=static address={} validate=no",
        servers[0]
    ));
    for (i, ip) in servers.iter().enumerate().skip(1) {
        lines.push(format!(
            "interface ipv4 add dnsservers {name} address={ip} index={} validate=no",
            i + 1
        ));
    }
    Ok(lines)
}

fn build_ipv4_dns_netsh_script_lines(targets: &[DnsBatchTarget]) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for target in targets {
        lines.extend(build_ipv4_dns_netsh_lines(
            target.index,
            target.automatic,
            &target.servers,
        )?);
    }
    Ok(lines)
}

pub(crate) fn apply_ipv4_dns_batch(targets: &[DnsBatchTarget]) -> Result<()> {
    let lines = build_ipv4_dns_netsh_script_lines(targets)?;
    run_netsh_script_checked(&lines)
}

fn apply_ipv4_dns_batch_results_with<F>(
    targets: &[DnsBatchTarget],
    mut run_script: F,
) -> Vec<Result<()>>
where
    F: FnMut(&[String]) -> Result<()>,
{
    // Direct argv execution is already one process per command. Group by
    // adapter on the first pass so a failure cannot cause unrelated writes
    // to be replayed, and keep each adapter's full result for the journal.
    targets
        .iter()
        .map(|target| {
            let lines =
                build_ipv4_dns_netsh_lines(target.index, target.automatic, &target.servers)?;
            run_script(&lines)
        })
        .collect()
}

pub(crate) fn apply_ipv4_dns_batch_results(targets: &[DnsBatchTarget]) -> Vec<Result<()>> {
    apply_ipv4_dns_batch_results_with(targets, run_netsh_script_checked)
}

fn set_ipv4_dns(guid: uuid::Uuid, automatic: bool, servers: &[String]) -> Result<()> {
    validate_ipv4_dns(automatic, servers)?;
    let index = interface_index_from_guid(guid)?;
    let lines = build_ipv4_dns_netsh_lines(index, automatic, servers)?;
    run_netsh_script_checked(&lines)
}

pub fn restore_dns_interface(alias: &str, automatic: bool, servers: &[String]) -> Result<()> {
    validate_ipv4_dns(automatic, servers)?;
    set_ipv4_dns(adapter_guid(alias)?, automatic, servers)
}

pub(crate) fn validate_dns_entry_static(
    entry: &crate::models::DnsSnapshotEntry,
) -> Result<uuid::Uuid> {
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
    validate_ipv4_dns(entry.automatic, &entry.server_addresses)?;
    Ok(guid)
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

pub fn resolve_dns_entry_target(entry: &crate::models::DnsSnapshotEntry) -> Result<DnsBatchTarget> {
    let guid = validate_dns_entry_static(entry)?;
    verify_existing_adapter_guid(guid)?;
    let index = interface_index_from_guid(guid)?;
    Ok(DnsBatchTarget {
        index,
        automatic: entry.automatic,
        servers: entry.server_addresses.clone(),
    })
}

#[allow(dead_code)]
pub(crate) fn restore_dns_entry(entry: &crate::models::DnsSnapshotEntry) -> Result<()> {
    let target = resolve_dns_entry_target(entry)?;
    apply_ipv4_dns_batch(&[target])
}

#[derive(Serialize)]
struct DohRestorePayloadItem<'a> {
    idx: usize,
    server_address: &'a str,
    exists: bool,
    doh_template: &'a str,
    auto_upgrade: bool,
    allow_fallback_to_udp: bool,
}

#[derive(Default)]
struct DohBatchOutput {
    ok: std::collections::HashSet<usize>,
    err: std::collections::HashMap<usize, String>,
}

const DOH_RESTORE_PS_SCRIPT: &str = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $items = @(($env:WTT_DOH_RESTORE_JSON | ConvertFrom-Json)); foreach ($item in $items) { try { $current = Get-DnsClientDohServerAddress -ServerAddress ([string]$item.server_address) -ErrorAction SilentlyContinue; if ($item.exists) { if ($null -ne $current) { Set-DnsClientDohServerAddress -ServerAddress ([string]$item.server_address) -DohTemplate ([string]$item.doh_template) -AllowFallbackToUdp ([bool]$item.allow_fallback_to_udp) -AutoUpgrade ([bool]$item.auto_upgrade) -ErrorAction Stop | Out-Null } else { Add-DnsClientDohServerAddress -ServerAddress ([string]$item.server_address) -DohTemplate ([string]$item.doh_template) -AllowFallbackToUdp ([bool]$item.allow_fallback_to_udp) -AutoUpgrade ([bool]$item.auto_upgrade) -ErrorAction Stop | Out-Null } } elseif ($null -ne $current) { Remove-DnsClientDohServerAddress -ServerAddress ([string]$item.server_address) -ErrorAction Stop | Out-Null } Write-Output ('OK:{0}' -f $item.idx) } catch { $msg = ($_.Exception.Message -replace '[\\r\\n]+', ' ').Trim(); Write-Output ('ERR:{0}|{1}' -f $item.idx, $msg) } }";

fn parse_doh_batch_output(stdout: &str) -> DohBatchOutput {
    let mut parsed = DohBatchOutput::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(id_str) = trimmed.strip_prefix("OK:") {
            if let Ok(idx) = id_str.trim().parse::<usize>() {
                parsed.ok.insert(idx);
            }
        } else if let Some(rest) = trimmed.strip_prefix("ERR:") {
            if let Some((id_str, msg)) = rest.split_once('|') {
                if let Ok(idx) = id_str.trim().parse::<usize>() {
                    parsed.err.insert(idx, msg.trim().to_string());
                }
            }
        }
    }
    parsed
}

fn prepare_doh_restore_batch(
    entries: &[crate::models::DohSnapshotEntry],
) -> (Vec<Option<Result<()>>>, Vec<DohRestorePayloadItem<'_>>) {
    let mut results: Vec<Option<Result<()>>> = (0..entries.len()).map(|_| None).collect();
    let mut runnable = Vec::with_capacity(entries.len());

    for (idx, entry) in entries.iter().enumerate() {
        if let Err(err) = validate_doh_entry(entry) {
            results[idx] = Some(Err(err));
            continue;
        }
        runnable.push(DohRestorePayloadItem {
            idx,
            server_address: &entry.server_address,
            exists: entry.exists,
            doh_template: &entry.doh_template,
            auto_upgrade: entry.auto_upgrade,
            allow_fallback_to_udp: entry.allow_fallback_to_udp,
        });
    }

    (results, runnable)
}

fn resolve_doh_restore_results(
    entries: &[crate::models::DohSnapshotEntry],
    mut results: Vec<Option<Result<()>>>,
    runnable: &[DohRestorePayloadItem<'_>],
    parsed: &DohBatchOutput,
    fallback_err: Option<&str>,
) -> Vec<Result<()>> {
    for item in runnable {
        let idx = item.idx;
        let server = &entries[idx].server_address;
        if parsed.ok.contains(&idx) {
            results[idx] = Some(Ok(()));
        } else if let Some(msg) = parsed.err.get(&idx).filter(|m| !m.is_empty()) {
            results[idx] = Some(Err(TweakError::Network(format!(
                "Failed to restore DoH configuration for server {}: {}",
                server, msg
            ))));
        } else if let Some(err) = fallback_err.filter(|e| !e.is_empty()) {
            results[idx] = Some(Err(TweakError::Network(format!(
                "Failed to restore DoH configuration for server {}: {}",
                server, err
            ))));
        } else {
            results[idx] = Some(Err(TweakError::Network(format!(
                "Failed to restore DoH configuration for server {}",
                server
            ))));
        }
    }

    results
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            r.unwrap_or_else(|| {
                Err(TweakError::Network(format!(
                    "Failed to restore DoH configuration for server {}",
                    entries[idx].server_address
                )))
            })
        })
        .collect()
}

fn restore_doh_servers_with<F>(
    entries: &[crate::models::DohSnapshotEntry],
    run_ps_batch: F,
) -> Vec<Result<()>>
where
    F: FnOnce(&str) -> std::result::Result<(bool, String, String), String>,
{
    if entries.is_empty() {
        return Vec::new();
    }

    let (results, runnable) = prepare_doh_restore_batch(entries);
    if runnable.is_empty() {
        return resolve_doh_restore_results(
            entries,
            results,
            &runnable,
            &DohBatchOutput::default(),
            None,
        );
    }

    let json_payload = match serde_json::to_string(&runnable) {
        Ok(json) => json,
        Err(e) => {
            let msg = format!("Failed to serialize DoH restore batch: {}", e);
            return resolve_doh_restore_results(
                entries,
                results,
                &runnable,
                &DohBatchOutput::default(),
                Some(&msg),
            );
        }
    };

    match run_ps_batch(&json_payload) {
        Ok((success, stdout, stderr)) => {
            let parsed = parse_doh_batch_output(&stdout);
            let fallback = if !success {
                let err_trim = stderr.trim();
                let out_trim = stdout.trim();
                if !err_trim.is_empty() {
                    Some(err_trim.to_string())
                } else if !out_trim.is_empty() {
                    Some(out_trim.to_string())
                } else {
                    Some("PowerShell exited with a non-zero status".to_string())
                }
            } else {
                None
            };
            resolve_doh_restore_results(entries, results, &runnable, &parsed, fallback.as_deref())
        }
        Err(err) => resolve_doh_restore_results(
            entries,
            results,
            &runnable,
            &DohBatchOutput::default(),
            Some(&err),
        ),
    }
}

/// Restores a batch of DNS over HTTPS (DoH) entries in a single hidden `powershell.exe`
/// invocation, validating every entry beforehand and returning per-server results.
pub fn restore_doh_servers(entries: &[crate::models::DohSnapshotEntry]) -> Vec<Result<()>> {
    restore_doh_servers_with(entries, |json_payload| {
        let mut cmd = crate::system32_command("powershell.exe").map_err(|e| e.to_string())?;
        let output = cmd
            .env("WTT_DOH_RESTORE_JSON", json_payload)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                DOH_RESTORE_PS_SCRIPT,
            ])
            .output()
            .map_err(|e| format!("Failed to execute DoH restore: {}", e))?;
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    })
}

/// Restores DNS over HTTPS (DoH) configuration for a given server address
pub fn restore_doh_server(entry: &crate::models::DohSnapshotEntry) -> Result<()> {
    restore_doh_servers(std::slice::from_ref(entry))
        .into_iter()
        .next()
        .unwrap_or(Ok(()))
}

#[cfg(test)]
mod dns_baseline_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_explicit_static_ipv4_configuration_is_saved_as_static() {
        assert!(configured_ipv4_servers(None).unwrap().is_empty());
        let parse = |v| configured_ipv4_servers(Some(("String".into(), serde_json::json!(v))));
        assert!(parse("").unwrap().is_empty());
        assert_eq!(parse("1.1.1.1, 8.8.8.8").unwrap(), ["1.1.1.1", "8.8.8.8"]);
        assert!(parse("invalid").is_err());
        assert!(validate_ipv4_dns(false, &[]).is_err());
    }

    #[test]
    fn adapter_dns_probe_preserves_valid_adapters_and_read_errors() {
        let interfaces: Vec<_> = (1..=6)
            .map(|index| ActiveInterface {
                alias: format!("adapter{index}"),
                guid: uuid::Uuid::from_u128(u128::from(index)),
                index,
            })
            .collect();
        let mut reads = vec![
            Ok((true, Some(("String".into(), json!("1.1.1.1, 1.0.0.1"))))),
            Ok((true, Some(("String".into(), json!("invalid"))))),
            Ok((true, None)),
            Ok((true, Some(("DWord".into(), json!(1))))),
            Ok((false, None)),
            Err(TweakError::Network("read failed".into())),
        ]
        .into_iter();
        let results = query_active_adapter_dns_with(interfaces, |_| reads.next().unwrap());
        assert_eq!(results.len(), 6);
        assert_eq!(
            results[0].1.as_ref().unwrap(),
            &["1.1.1.1".to_string(), "1.0.0.1".to_string()]
        );
        assert!(results[1].1.is_err());
        assert!(results[2].1.as_ref().unwrap().is_empty());
        assert!(results[3..].iter().all(|(_, servers)| servers.is_err()));
    }

    #[test]
    fn active_hardware_interface_filter_matches_operational_physical_adapters() {
        use windows::Win32::NetworkManagement::Ndis::{
            IfOperStatusDown, IfOperStatusUp, NET_IF_ACCESS_BROADCAST, NET_IF_ACCESS_LOOPBACK,
        };

        // Operational physical NIC -> included
        assert!(is_active_hardware_interface(
            IfOperStatusUp,
            IF_FLAG_HARDWARE_INTERFACE,
            NET_IF_ACCESS_BROADCAST,
            "Ethernet"
        ));
        // Down physical NIC -> excluded
        assert!(!is_active_hardware_interface(
            IfOperStatusDown,
            IF_FLAG_HARDWARE_INTERFACE,
            NET_IF_ACCESS_BROADCAST,
            "Ethernet"
        ));
        // Software / virtual interface (no hardware flag) -> excluded
        assert!(!is_active_hardware_interface(
            IfOperStatusUp,
            0,
            NET_IF_ACCESS_BROADCAST,
            "vEthernet (Default Switch)"
        ));
        // Filter interface -> excluded
        assert!(!is_active_hardware_interface(
            IfOperStatusUp,
            IF_FLAG_HARDWARE_INTERFACE | IF_FLAG_FILTER_INTERFACE,
            NET_IF_ACCESS_BROADCAST,
            "Ethernet-WFP Native MAC Layer LightWeight Filter"
        ));
        // Loopback -> excluded
        assert!(!is_active_hardware_interface(
            IfOperStatusUp,
            IF_FLAG_HARDWARE_INTERFACE,
            NET_IF_ACCESS_LOOPBACK,
            "Loopback Pseudo-Interface 1"
        ));
        // Empty alias -> excluded
        assert!(!is_active_hardware_interface(
            IfOperStatusUp,
            IF_FLAG_HARDWARE_INTERFACE,
            NET_IF_ACCESS_BROADCAST,
            ""
        ));

        let raw = ['E' as u16, 't' as u16, 'h' as u16, 0, 'X' as u16];
        assert_eq!(utf16_nul_to_string(&raw), "Eth");
    }

    #[test]
    fn filter_ipv4_interfaces_skips_adapters_without_ipv4_configuration() {
        let ipv4_guid = uuid::Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
        let no_ipv4_guid = uuid::Uuid::parse_str("9a6575c5-6b15-4cea-803a-01c9c6fe708b").unwrap();

        assert_eq!(
            ipv4_interface_reg_path(no_ipv4_guid),
            r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{9a6575c5-6b15-4cea-803a-01c9c6fe708b}"
        );

        let interfaces = vec![
            ActiveInterface {
                alias: "vSwitch Uplink".into(),
                guid: no_ipv4_guid,
                index: 5,
            },
            ActiveInterface {
                alias: "Ethernet".into(),
                guid: ipv4_guid,
                index: 12,
            },
        ];

        let filtered = filter_ipv4_interfaces(interfaces, |guid| guid == ipv4_guid);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].alias, "Ethernet");
        assert_eq!(filtered[0].guid, ipv4_guid);
    }

    #[test]
    fn test_partial_tcp_observation_is_not_a_rollback_baseline() {
        let fields = query_tcp_global_fields_with(
            false,
            || None,
            || None,
            || Some(br#"{"Rss":"Enabled"}"#.to_vec()),
        );
        assert_eq!(fields.rss.as_deref(), Some("enabled"));
        assert!(fields.into_verified_baseline().is_err());
    }

    #[test]
    fn query_tcp_global_settings_parallel_english_and_direct_cim_non_english() {
        assert!(is_english_ui_language_id(0x0409)); // en-US
        assert!(is_english_ui_language_id(0x0809)); // en-GB
        assert!(!is_english_ui_language_id(0x0401)); // ar-SA
        assert!(!is_english_ui_language_id(0x0407)); // de-DE

        // English UI: runs both netsh queries in parallel, skips PowerShell CIM fallback (2 netsh, 0 PS)
        let netsh_calls = AtomicUsize::new(0);
        let ps_calls = AtomicUsize::new(0);
        let en = query_tcp_global_settings_with(
            true,
            || {
                netsh_calls.fetch_add(1, Ordering::SeqCst);
                Some(
                    "Receive-Side Scaling State          : enabled\r\n\
                     Receive Window Auto-Tuning Level    : normal\r\n\
                     ECN Capability                      : disabled\r\n"
                        .to_string(),
                )
            },
            || {
                netsh_calls.fetch_add(1, Ordering::SeqCst);
                Some("Congestion Control Provider         : cubic\r\n".to_string())
            },
            || {
                ps_calls.fetch_add(1, Ordering::SeqCst);
                None
            },
        )
        .unwrap();
        assert_eq!(netsh_calls.load(Ordering::SeqCst), 2);
        assert_eq!(ps_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            en,
            TcpGlobalSettings {
                autotuninglevel: "normal".into(),
                ecncapability: "disabled".into(),
                rss: "enabled".into(),
                congestionprovider: "cubic".into(),
            }
        );

        // Non-English UI: bypasses both netsh calls and queries CIM directly (0 netsh, 1 PS)
        let netsh_calls = AtomicUsize::new(0);
        let ps_calls = AtomicUsize::new(0);
        let ar = query_tcp_global_settings_with(
            false,
            || {
                netsh_calls.fetch_add(1, Ordering::SeqCst);
                None
            },
            || {
                netsh_calls.fetch_add(1, Ordering::SeqCst);
                None
            },
            || {
                ps_calls.fetch_add(1, Ordering::SeqCst);
                Some(
                    br#"{"AutoTuning":"Restricted","Ecn":"Enabled","Rss":"Disabled","Congestion":"ctcp"}"#
                        .to_vec(),
                )
            },
        )
        .unwrap();
        assert_eq!(netsh_calls.load(Ordering::SeqCst), 0);
        assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            ar,
            TcpGlobalSettings {
                autotuninglevel: "restricted".into(),
                ecncapability: "enabled".into(),
                rss: "disabled".into(),
                congestionprovider: "ctcp".into(),
            }
        );
    }

    #[test]
    fn query_tcp_global_settings_rejects_query_failure_empty_and_partial_output() {
        // 1. Both netsh and PowerShell CIM fail (None)
        let err = query_tcp_global_settings_with(true, || None, || None, || None).unwrap_err();
        assert!(matches!(err, TweakError::Network(_)));
        let msg = err.to_string();
        assert!(msg.contains("autotuninglevel"), "unexpected error: {msg}");
        assert!(msg.contains("ecncapability"), "unexpected error: {msg}");
        assert!(msg.contains("rss"), "unexpected error: {msg}");
        assert!(
            msg.contains("congestionprovider"),
            "unexpected error: {msg}"
        );

        // 2. Empty / unparseable output from both netsh and PowerShell CIM
        let err = query_tcp_global_settings_with(
            true,
            || Some(String::new()),
            || Some("   \r\n".to_string()),
            || Some(b"".to_vec()),
        )
        .unwrap_err();
        assert!(matches!(err, TweakError::Network(_)));

        // 3. Partial netsh output with missing congestionprovider and empty/invalid CIM fallback
        let err = query_tcp_global_settings_with(
            true,
            || {
                Some(
                    "Receive-Side Scaling State          : disabled\r\n\
                     Receive Window Auto-Tuning Level    : restricted\r\n\
                     ECN Capability                      : enabled\r\n"
                        .to_string(),
                )
            },
            || Some("Congestion Control Provider         : unknown_algo\r\n".to_string()),
            || Some(br#"{"AutoTuning":"Normal","Congestion":""}"#.to_vec()),
        )
        .unwrap_err();
        assert!(matches!(err, TweakError::Network(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("congestionprovider"),
            "unexpected error: {msg}"
        );
        assert!(
            !msg.contains("autotuninglevel"),
            "parsed field should not be reported missing: {msg}"
        );

        // 4. Partial PowerShell CIM output on non-English UI (missing RSS)
        let err = query_tcp_global_settings_with(
            false,
            || None,
            || None,
            || Some(br#"{"AutoTuning":"Normal","Ecn":"Disabled","Congestion":"cubic"}"#.to_vec()),
        )
        .unwrap_err();
        assert!(matches!(err, TweakError::Network(_)));
        let msg = err.to_string();
        assert!(msg.contains("rss"), "unexpected error: {msg}");
        assert!(!msg.contains("autotuninglevel"), "unexpected error: {msg}");

        // 5. Partial netsh complemented by valid PowerShell CIM fallback succeeds without guessing
        let merged = query_tcp_global_settings_with(
            true,
            || Some("Receive-Side Scaling State : disabled\r\n".to_string()),
            || None,
            || {
                Some(
                    br#"{"AutoTuning":"HighlyRestricted","Ecn":"Enabled","Rss":"Enabled","Congestion":"ctcp"}"#
                        .to_vec(),
                )
            },
        )
        .unwrap();
        assert_eq!(
            merged,
            TcpGlobalSettings {
                autotuninglevel: "highlyrestricted".into(),
                ecncapability: "enabled".into(),
                rss: "disabled".into(),
                congestionprovider: "ctcp".into(),
            }
        );
    }

    #[test]
    fn apply_tcp_global_blocks_mutation_and_persists_nothing_when_baseline_capture_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let snap_path = journal.start_snapshot(&["network".to_string()]).unwrap();
        journal.set_current_key(Some("network".to_string()));

        let mut netsh_mutations = 0usize;
        let err = apply_tcp_global_with_baseline(
            &journal,
            &[("autotuninglevel", "normal"), ("rss", "enabled")],
            || query_tcp_global_settings_with(true, || None, || None, || None),
            |_| {
                netsh_mutations += 1;
                Ok(())
            },
        )
        .unwrap_err();

        assert!(matches!(err, TweakError::Network(_)));
        assert_eq!(
            netsh_mutations, 0,
            "TCP mutation must not run when baseline capture fails"
        );

        journal.complete_snapshot("Failed", &[]).unwrap();
        let snap_json = std::fs::read_to_string(&snap_path).unwrap();
        let snap: crate::models::Snapshot = serde_json::from_str(&snap_json).unwrap();
        assert!(
            snap.tcp.is_none(),
            "Snapshot must not persist guessed TCP defaults on baseline capture failure"
        );
    }

    #[test]
    fn restore_tcp_global_settings_coalesces_global_params_and_preserves_cubic_fallback() {
        let entry = crate::models::TcpGlobalSnapshotEntry {
            autotuninglevel: "normal".into(),
            ecncapability: "disabled".into(),
            rss: "enabled".into(),
            congestionprovider: "cubic".into(),
            owners: vec!["network".into()],
        };

        // Normal case: 1 coalesced global call + 1 supplemental call (2 total vs 4 previously)
        let mut calls: Vec<Vec<String>> = Vec::new();
        restore_tcp_global_settings_with(&entry, |args| {
            calls.push(args.iter().map(|s| s.to_string()).collect());
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            vec![
                "int",
                "tcp",
                "set",
                "global",
                "autotuninglevel=normal",
                "ecncapability=disabled",
                "rss=enabled"
            ]
        );
        assert_eq!(
            calls[1],
            vec![
                "int",
                "tcp",
                "set",
                "supplemental",
                "template=internet",
                "congestionprovider=cubic"
            ]
        );

        // Cubic fallback to default
        let mut fallback_calls: Vec<Vec<String>> = Vec::new();
        restore_tcp_global_settings_with(&entry, |args| {
            fallback_calls.push(args.iter().map(|s| s.to_string()).collect());
            if args.contains(&"congestionprovider=cubic") {
                Err(TweakError::Network("cubic unsupported".into()))
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(fallback_calls.len(), 3);
        assert_eq!(
            fallback_calls[2],
            vec![
                "int",
                "tcp",
                "set",
                "supplemental",
                "template=internet",
                "congestionprovider=default"
            ]
        );

        // Empty entry performs 0 calls
        let empty = crate::models::TcpGlobalSnapshotEntry {
            autotuninglevel: String::new(),
            ecncapability: String::new(),
            rss: String::new(),
            congestionprovider: String::new(),
            owners: vec![],
        };
        let mut empty_calls = 0usize;
        restore_tcp_global_settings_with(&empty, |_| {
            empty_calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(empty_calls, 0);
    }

    #[test]
    fn journal_deduplicates_tcp_writes_across_gaming_and_max_preset_tweaks() {
        let presets = crate::presets::presets_map();
        for preset_name in ["Gaming", "Max"] {
            let keys = &presets[preset_name].keys;
            let network_tweaks: Vec<&str> = keys
                .iter()
                .map(String::as_str)
                .filter(|k| matches!(*k, "network" | "gaming_nic" | "tcp_latency"))
                .collect();
            assert_eq!(
                network_tweaks,
                vec!["network", "gaming_nic", "tcp_latency"],
                "Preset {preset_name} should apply network before gaming_nic and tcp_latency"
            );

            let tmp = tempfile::tempdir().unwrap();
            let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
            journal.start_snapshot(&[preset_name.to_string()]).unwrap();

            let mut global_calls: Vec<Vec<String>> = Vec::new();
            let mut supp_calls: Vec<Vec<String>> = Vec::new();

            for tweak in network_tweaks {
                match tweak {
                    "network" => {
                        apply_tcp_global_params_with(
                            &journal,
                            &[("autotuninglevel", "normal"), ("rss", "enabled")],
                            |args| {
                                global_calls.push(args.iter().map(|s| s.to_string()).collect());
                                Ok(())
                            },
                        )
                        .unwrap();
                        apply_tcp_supplemental_congestion_with(
                            &journal,
                            "cubic",
                            Some("default"),
                            |args| {
                                supp_calls.push(args.iter().map(|s| s.to_string()).collect());
                                Ok(())
                            },
                        )
                        .unwrap();
                    }
                    "gaming_nic" => {
                        apply_tcp_global_params_with(&journal, &[("rss", "enabled")], |args| {
                            global_calls.push(args.iter().map(|s| s.to_string()).collect());
                            Ok(())
                        })
                        .unwrap();
                    }
                    "tcp_latency" => {
                        apply_tcp_global_params_with(
                            &journal,
                            &[("autotuninglevel", "normal"), ("rss", "enabled")],
                            |args| {
                                global_calls.push(args.iter().map(|s| s.to_string()).collect());
                                Ok(())
                            },
                        )
                        .unwrap();
                    }
                    _ => unreachable!(),
                }
            }

            // Before optimization: 5 global netsh calls + 1 supplemental = 6.
            // After optimization: 1 coalesced global call + 1 supplemental = 2.
            assert_eq!(global_calls.len(), 1);
            assert_eq!(
                global_calls[0],
                vec![
                    "int",
                    "tcp",
                    "set",
                    "global",
                    "autotuninglevel=normal",
                    "rss=enabled"
                ]
            );
            assert_eq!(supp_calls.len(), 1);

            journal.complete_snapshot("Completed", &[]).unwrap();

            // Starting a new transaction clears the deduplication cache
            journal.start_snapshot(&["network".to_string()]).unwrap();
            let applied_again = apply_tcp_global_params_with(
                &journal,
                &[("autotuninglevel", "normal"), ("rss", "enabled")],
                |_| Ok(()),
            )
            .unwrap();
            assert!(applied_again);
            journal.complete_snapshot("Completed", &[]).unwrap();
        }
    }

    #[test]
    fn batched_ipv4_dns_script_generation_handles_multi_adapter_and_dhcp() {
        let targets = vec![
            DnsBatchTarget {
                index: 12,
                automatic: false,
                servers: vec!["1.1.1.1".into(), "1.0.0.1".into()],
            },
            DnsBatchTarget {
                index: 19,
                automatic: true,
                servers: vec![],
            },
            DnsBatchTarget {
                index: 24,
                automatic: false,
                servers: vec!["8.8.8.8".into(), "8.8.4.4".into(), "9.9.9.9".into()],
            },
        ];

        // 3 adapters (previously 2 + 1 + 3 = 6 netsh processes) -> 1 batched script with 6 lines
        let lines = build_ipv4_dns_netsh_script_lines(&targets).unwrap();
        assert_eq!(
            lines,
            vec![
                "interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 validate=no",
                "interface ipv4 add dnsservers name=12 address=1.0.0.1 index=2 validate=no",
                "interface ipv4 set dnsservers name=19 source=dhcp",
                "interface ipv4 set dnsservers name=24 source=static address=8.8.8.8 validate=no",
                "interface ipv4 add dnsservers name=24 address=8.8.4.4 index=2 validate=no",
                "interface ipv4 add dnsservers name=24 address=9.9.9.9 index=3 validate=no",
            ]
        );

        // Invalid IPv4 address must be rejected before generating any script line
        let bad_target = vec![DnsBatchTarget {
            index: 12,
            automatic: false,
            servers: vec!["1.1.1.1\r\nexit".into()],
        }];
        assert!(matches!(
            build_ipv4_dns_netsh_script_lines(&bad_target),
            Err(TweakError::Safety(_))
        ));
    }

    #[test]
    fn batched_ipv4_dns_restore_isolates_per_adapter_failures() {
        let targets = vec![
            DnsBatchTarget {
                index: 12,
                automatic: false,
                servers: vec!["1.1.1.1".into(), "1.0.0.1".into()],
            },
            DnsBatchTarget {
                index: 19,
                automatic: true,
                servers: vec![],
            },
            DnsBatchTarget {
                index: 24,
                automatic: false,
                servers: vec!["8.8.8.8".into()],
            },
        ];

        // Happy path: all adapters succeed via one grouped invocation per adapter
        let mut happy_call_lens: Vec<usize> = Vec::new();
        let happy_results = apply_ipv4_dns_batch_results_with(&targets, |lines| {
            happy_call_lens.push(lines.len());
            Ok(())
        });
        assert_eq!(happy_call_lens, vec![2, 1, 1]);
        assert_eq!(happy_results.len(), 3);
        assert!(happy_results.iter().all(Result::is_ok));

        // Partial failure: adapter 19 fails -> isolates only adapter 19 as Err without replaying others
        let mut partial_calls: Vec<Vec<String>> = Vec::new();
        let partial_results = apply_ipv4_dns_batch_results_with(&targets, |lines| {
            partial_calls.push(lines.to_vec());
            if lines.iter().any(|l| l.contains("name=19")) {
                Err(TweakError::Network("adapter 19 disconnected".into()))
            } else {
                Ok(())
            }
        });
        assert_eq!(partial_calls.len(), 3); // 1 per-adapter invocation, no redundant replay
        assert!(partial_results[0].is_ok());
        assert!(partial_results[1].is_err());
        assert!(partial_results[1]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("adapter 19 disconnected"));
        assert!(partial_results[2].is_ok());

        // Single-adapter failure runs once without redundant retry
        let mut single_calls = 0usize;
        let single_results = apply_ipv4_dns_batch_results_with(&targets[1..2], |_| {
            single_calls += 1;
            Err(TweakError::Network("single adapter error".into()))
        });
        assert_eq!(single_calls, 1);
        assert_eq!(single_results.len(), 1);
        assert!(single_results[0].is_err());

        // Mixed valid + invalid target in multi-adapter batch: only invalid target fails
        let mixed = vec![
            targets[0].clone(),
            DnsBatchTarget {
                index: 99,
                automatic: false,
                servers: vec!["not-an-ip".into()],
            },
        ];
        let mut mixed_calls = 0usize;
        let mixed_results = apply_ipv4_dns_batch_results_with(&mixed, |_| {
            mixed_calls += 1;
            Ok(())
        });
        assert_eq!(mixed_calls, 1);
        assert!(mixed_results[0].is_ok());
        assert!(matches!(mixed_results[1], Err(TweakError::Safety(_))));
    }

    #[test]
    fn netsh_script_lines_execute_directly_via_argv_and_fail_fast() {
        // Empty input succeeds without invoking netsh.
        let mut empty_calls = 0usize;
        run_netsh_script_lines_with(&[], |_| {
            empty_calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(empty_calls, 0);

        let lines = vec![
            "interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 validate=no"
                .to_string(),
            "interface ipv4 add dnsservers name=12 address=1.0.0.1 index=2 validate=no".to_string(),
            "interface ipv4 set dnsservers name=19 source=dhcp".to_string(),
        ];

        // Happy path passes tokenized argv slices in order.
        let mut recorded_args: Vec<Vec<String>> = Vec::new();
        run_netsh_script_lines_with(&lines, |args| {
            recorded_args.push(args.iter().map(|s| (*s).to_string()).collect());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            recorded_args,
            vec![
                vec![
                    "interface",
                    "ipv4",
                    "set",
                    "dnsservers",
                    "name=12",
                    "source=static",
                    "address=1.1.1.1",
                    "validate=no",
                ],
                vec![
                    "interface",
                    "ipv4",
                    "add",
                    "dnsservers",
                    "name=12",
                    "address=1.0.0.1",
                    "index=2",
                    "validate=no",
                ],
                vec![
                    "interface",
                    "ipv4",
                    "set",
                    "dnsservers",
                    "name=19",
                    "source=dhcp"
                ],
            ]
        );

        // Mid-batch failure stops immediately and propagates the error without running later lines.
        let mut executed_before_fail = 0usize;
        let err = run_netsh_script_lines_with(&lines, |args| {
            executed_before_fail += 1;
            if args.contains(&"address=1.0.0.1") {
                Err(TweakError::Network("secondary DNS failed".into()))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(executed_before_fail, 2);
        assert!(matches!(err, TweakError::Network(_)));
        assert!(err.to_string().contains("secondary DNS failed"));
    }

    #[test]
    fn netsh_script_lines_reject_malformed_commands_before_execution() {
        let malformed_cases = [
            "",
            "   ",
            "interface ipv4 set dnsservers name=12\0source=dhcp",
            "interface ipv4 set dnsservers name=12\rsource=dhcp",
            "interface ipv4 set dnsservers name=12\nsource=dhcp",
            "interface ipv4 set dnsservers\tname=12 source=dhcp",
            "interface ipv4 set dnsservers name=\"Ethernet\" source=dhcp",
            "interface ipv4 set dnsservers name='Ethernet' source=dhcp",
        ];

        for bad_line in malformed_cases {
            assert!(
                matches!(
                    parse_netsh_script_line_args(bad_line),
                    Err(TweakError::Safety(_))
                ),
                "expected Safety error for malformed line: {bad_line:?}"
            );

            // Place a valid line before the malformed line to verify all lines are validated first.
            let batch = vec![
                "interface ipv4 set dnsservers name=12 source=dhcp".to_string(),
                bad_line.to_string(),
            ];
            let mut executed = 0usize;
            let res = run_netsh_script_lines_with(&batch, |_| {
                executed += 1;
                Ok(())
            });
            assert!(
                matches!(res, Err(TweakError::Safety(_))),
                "expected Safety error for batch containing: {bad_line:?}"
            );
            assert_eq!(
                executed, 0,
                "no command should execute when any line in batch is malformed: {bad_line:?}"
            );
        }
    }

    #[test]
    fn ipv4_dns_argv_failure_does_not_repeat_or_block_other_adapters() {
        let targets = vec![
            DnsBatchTarget {
                index: 12,
                automatic: false,
                servers: vec!["1.1.1.1".into(), "1.0.0.1".into()],
            },
            DnsBatchTarget {
                index: 19,
                automatic: true,
                servers: vec![],
            },
            DnsBatchTarget {
                index: 24,
                automatic: false,
                servers: vec!["8.8.8.8".into()],
            },
        ];

        let mut invoked_argvs: Vec<Vec<String>> = Vec::new();
        let results = apply_ipv4_dns_batch_results_with(&targets, |lines| {
            run_netsh_script_lines_with(lines, |args| {
                invoked_argvs.push(args.iter().map(|s| (*s).to_string()).collect());
                if args.contains(&"name=19") {
                    Err(TweakError::Network(
                        "netsh failed (exit code: 1): adapter 19 unavailable".into(),
                    ))
                } else {
                    Ok(())
                }
            })
        });

        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok());
        assert!(results[1].is_err());
        assert!(results[1]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("adapter 19 unavailable"));
        assert!(results[2].is_ok());

        // Two commands for adapter 12, one failure on 19, then one command for 24.
        assert_eq!(invoked_argvs.len(), 4);
        let args_for_adapter = |name: &str| {
            invoked_argvs
                .iter()
                .filter(|args| args.iter().any(|arg| arg == name))
                .count()
        };
        assert_eq!(args_for_adapter("name=12"), 2);
        assert_eq!(args_for_adapter("name=19"), 1);
        assert_eq!(args_for_adapter("name=24"), 1);
    }

    #[test]
    fn restore_doh_servers_batches_multiple_entries_in_one_call_with_error_isolation() {
        let entries = vec![
            crate::models::DohSnapshotEntry {
                server_address: "1.1.1.1".to_string(),
                exists: true,
                doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
                auto_upgrade: true,
                allow_fallback_to_udp: false,
                owners: vec!["dns_cf".to_string()],
            },
            crate::models::DohSnapshotEntry {
                server_address: "8.8.8.8".to_string(),
                exists: true,
                doh_template: "https://dns.google/dns-query".to_string(),
                auto_upgrade: true,
                allow_fallback_to_udp: true,
                owners: vec!["dns_gg".to_string()],
            },
            crate::models::DohSnapshotEntry {
                server_address: "9.9.9.9".to_string(),
                exists: false,
                doh_template: String::new(),
                auto_upgrade: false,
                allow_fallback_to_udp: false,
                owners: vec!["dns_quad9".to_string()],
            },
        ];

        let calls = AtomicUsize::new(0);
        let results = restore_doh_servers_with(&entries, |payload| {
            calls.fetch_add(1, Ordering::SeqCst);
            let parsed: serde_json::Value = serde_json::from_str(payload).unwrap();
            let arr = parsed.as_array().unwrap();
            assert_eq!(arr.len(), 3);
            assert_eq!(arr[0]["server_address"], "1.1.1.1");
            assert_eq!(arr[0]["exists"], true);
            assert_eq!(arr[1]["server_address"], "8.8.8.8");
            assert_eq!(arr[2]["server_address"], "9.9.9.9");
            assert_eq!(arr[2]["exists"], false);
            Ok((
                true,
                "OK:0\nERR:1|Access denied for 8.8.8.8\nOK:2\n".to_string(),
                String::new(),
            ))
        });

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok());
        assert!(results[1]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("Access denied for 8.8.8.8"));
        assert!(results[2].is_ok());
    }

    #[test]
    fn restore_doh_servers_rejects_invalid_entries_before_spawning() {
        let invalid = crate::models::DohSnapshotEntry {
            server_address: "1.1.1.1; calc.exe".to_string(),
            exists: true,
            doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            owners: vec!["dns_cf".to_string()],
        };
        let valid = crate::models::DohSnapshotEntry {
            server_address: "1.1.1.1".to_string(),
            exists: false,
            doh_template: String::new(),
            auto_upgrade: false,
            allow_fallback_to_udp: false,
            owners: vec!["dns_cf".to_string()],
        };

        // All-invalid batch never spawns PowerShell
        let zero_calls = AtomicUsize::new(0);
        let res_invalid = restore_doh_servers_with(std::slice::from_ref(&invalid), |_| {
            zero_calls.fetch_add(1, Ordering::SeqCst);
            Ok((true, String::new(), String::new()))
        });
        assert_eq!(zero_calls.load(Ordering::SeqCst), 0);
        assert!(matches!(res_invalid[0], Err(TweakError::Safety(_))));

        // Mixed invalid + valid batch excludes invalid entry from JSON payload
        let mixed_calls = AtomicUsize::new(0);
        let res_mixed = restore_doh_servers_with(&[invalid, valid], |payload| {
            mixed_calls.fetch_add(1, Ordering::SeqCst);
            let parsed: serde_json::Value = serde_json::from_str(payload).unwrap();
            let arr = parsed.as_array().unwrap();
            assert_eq!(arr.len(), 1);
            assert_eq!(arr[0]["idx"], 1);
            assert_eq!(arr[0]["server_address"], "1.1.1.1");
            Ok((true, "OK:1\n".to_string(), String::new()))
        });
        assert_eq!(mixed_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(res_mixed[0], Err(TweakError::Safety(_))));
        assert!(res_mixed[1].is_ok());
    }

    #[test]
    fn doh_restore_ps_script_checks_presence_and_handles_absent_entries() {
        assert!(DOH_RESTORE_PS_SCRIPT
            .contains("$items = @(($env:WTT_DOH_RESTORE_JSON | ConvertFrom-Json));"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains(
            "$current = Get-DnsClientDohServerAddress -ServerAddress ([string]$item.server_address) -ErrorAction SilentlyContinue"
        ));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("if ($null -ne $current)"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("elseif ($null -ne $current)"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("Set-DnsClientDohServerAddress"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("Add-DnsClientDohServerAddress"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("Remove-DnsClientDohServerAddress"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("-ErrorAction Stop | Out-Null"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("OK:{0}"));
        assert!(DOH_RESTORE_PS_SCRIPT.contains("ERR:{0}|{1}"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_powershell_can_parse_doh_restore_script_without_executing_it() {
        let output = crate::system32_command("powershell.exe")
            .unwrap()
            .env("WTT_TEST_DOH_SCRIPT", DOH_RESTORE_PS_SCRIPT)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$t=$null; $e=$null; [void][System.Management.Automation.Language.Parser]::ParseInput($env:WTT_TEST_DOH_SCRIPT,[ref]$t,[ref]$e); if ($e.Count) { [Console]::Error.WriteLine(($e -join [Environment]::NewLine)); exit 1 }",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_powershell_doh_restore_script_is_idempotent_with_harmless_stubs() {
        let items = vec![
            DohRestorePayloadItem {
                idx: 0,
                server_address: "1.1.1.1",
                exists: false,
                doh_template: "",
                auto_upgrade: false,
                allow_fallback_to_udp: false,
            },
            DohRestorePayloadItem {
                idx: 1,
                server_address: "1.0.0.1",
                exists: false,
                doh_template: "",
                auto_upgrade: false,
                allow_fallback_to_udp: false,
            },
            DohRestorePayloadItem {
                idx: 2,
                server_address: "8.8.8.8",
                exists: true,
                doh_template: "https://dns.google/dns-query",
                auto_upgrade: true,
                allow_fallback_to_udp: false,
            },
            DohRestorePayloadItem {
                idx: 3,
                server_address: "8.8.4.4",
                exists: true,
                doh_template: "https://dns.google/dns-query",
                auto_upgrade: false,
                allow_fallback_to_udp: true,
            },
            DohRestorePayloadItem {
                idx: 4,
                server_address: "9.9.9.9",
                exists: true,
                doh_template: "https://dns.quad9.net/dns-query",
                auto_upgrade: true,
                allow_fallback_to_udp: true,
            },
        ];
        let payload = serde_json::to_string(&items).unwrap();

        let runner = r#"
$script:present = @{ '1.0.0.1' = $true; '8.8.8.8' = $true; '9.9.9.9' = $true }
$script:calls = New-Object System.Collections.Generic.List[string]
function Get-DnsClientDohServerAddress {
    [CmdletBinding()] param([string]$ServerAddress)
    if ($script:present.ContainsKey($ServerAddress)) {
        return [pscustomobject]@{ ServerAddress = $ServerAddress }
    }
    return $null
}
function Remove-DnsClientDohServerAddress {
    [CmdletBinding()] param([string]$ServerAddress)
    $script:calls.Add("REMOVE:$ServerAddress")
    $null = $script:present.Remove($ServerAddress)
}
function Set-DnsClientDohServerAddress {
    [CmdletBinding()] param([string]$ServerAddress, [string]$DohTemplate, [bool]$AllowFallbackToUdp, [bool]$AutoUpgrade)
    $script:calls.Add("SET:$ServerAddress|$DohTemplate|$AutoUpgrade|$AllowFallbackToUdp")
    if ($ServerAddress -eq '9.9.9.9') { throw 'Access denied for 9.9.9.9' }
}
function Add-DnsClientDohServerAddress {
    [CmdletBinding()] param([string]$ServerAddress, [string]$DohTemplate, [bool]$AllowFallbackToUdp, [bool]$AutoUpgrade)
    $script:calls.Add("ADD:$ServerAddress|$DohTemplate|$AutoUpgrade|$AllowFallbackToUdp")
    $script:present[$ServerAddress] = $true
}
& ([ScriptBlock]::Create($env:WTT_TEST_DOH_SCRIPT))
foreach ($c in $script:calls) { Write-Output "CALL:$c" }
"#;

        let output = crate::system32_command("powershell.exe")
            .unwrap()
            .env("WTT_DOH_RESTORE_JSON", &payload)
            .env("WTT_TEST_DOH_SCRIPT", DOH_RESTORE_PS_SCRIPT)
            .args(["-NoProfile", "-NonInteractive", "-Command", runner])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let stdout = String::from_utf8_lossy(&output.stdout);
        let parsed = parse_doh_batch_output(&stdout);
        assert!(parsed.ok.contains(&0), "stdout: {stdout}");
        assert!(parsed.ok.contains(&1), "stdout: {stdout}");
        assert!(parsed.ok.contains(&2), "stdout: {stdout}");
        assert!(parsed.ok.contains(&3), "stdout: {stdout}");
        assert!(!parsed.ok.contains(&4), "stdout: {stdout}");
        assert_eq!(parsed.ok.len(), 4, "stdout: {stdout}");
        assert_eq!(
            parsed.err.get(&4).map(String::as_str),
            Some("Access denied for 9.9.9.9"),
            "stdout: {stdout}"
        );
        assert_eq!(parsed.err.len(), 1, "stdout: {stdout}");

        let calls: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.trim().strip_prefix("CALL:"))
            .collect();
        assert_eq!(
            calls,
            vec![
                "REMOVE:1.0.0.1",
                "SET:8.8.8.8|https://dns.google/dns-query|True|False",
                "ADD:8.8.4.4|https://dns.google/dns-query|False|True",
                "SET:9.9.9.9|https://dns.quad9.net/dns-query|True|True",
            ],
            "stdout: {stdout}"
        );
    }
}
