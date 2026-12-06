use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

const SSDP_ADDR: &str = "239.255.255.250:1900";
const SEARCH_TARGETS: &[&str] = &[
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

#[derive(Debug, Clone)]
pub struct Gateway {
    pub location_url: String,
    pub control_url: String,
    pub service_type: String,
    pub local_ip: Ipv4Addr,
}

#[derive(Debug, Clone)]
pub struct MappingGuardInfo {
    pub gateway: Gateway,
    pub external_ip: Ipv4Addr,
    pub external_port: u16,
    pub effective_lease_secs: u32,
}

/// Detects the primary outbound LAN IPv4 address via OS routing table (no packets sent).
pub fn detect_local_ipv4() -> Result<Ipv4Addr, String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("udp bind failed: {}", e))?;
    if sock.connect("8.8.8.8:80").is_err() {
        sock.connect("1.1.1.1:80")
            .map_err(|e| format!("failed to query local route: {}", e))?;
    }
    match sock.local_addr().map_err(|e| e.to_string())?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Ok(ip),
        other => Err(format!("non-LAN local address detected: {}", other)),
    }
}

/// Returns a human-readable warning if an external IP is not publicly routable (CGNAT / double NAT).
pub fn cgnat_or_private_warning(ip: Ipv4Addr) -> Option<&'static str> {
    let o = ip.octets();
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return Some(
            "CGNAT detected (100.64.0.0/10): your ISP uses carrier-grade NAT, so UPnP ports will not be reachable from the public internet. Use Tailscale or ZeroTier instead.",
        );
    }
    if ip.is_private() {
        return Some(
            "Double NAT detected (RFC1918 private WAN IP): your router sits behind another modem/router. Put the ISP modem in bridge mode, forward UDP on both routers, or use Tailscale.",
        );
    }
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
        return Some("Non-routable external IP reported by router.");
    }
    None
}

/// Discovers a UPnP IGD gateway on the local LAN using SSDP M-SEARCH.
pub fn discover_gateway(timeout: Duration) -> Result<Gateway, String> {
    let local_ip = detect_local_ipv4()?;
    let sock = UdpSocket::bind(SocketAddrV4::new(local_ip, 0))
        .or_else(|_| UdpSocket::bind("0.0.0.0:0"))
        .map_err(|e| format!("SSDP bind failed: {}", e))?;
    sock.set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| format!("set_read_timeout failed: {}", e))?;

    for target in SEARCH_TARGETS {
        let req = format!(
            "M-SEARCH * HTTP/1.1\r\n\
             HOST: {SSDP_ADDR}\r\n\
             MAN: \"ssdp:discover\"\r\n\
             MX: 2\r\n\
             ST: {target}\r\n\
             USER-AGENT: larp-coop/0.1\r\n\r\n"
        );
        let _ = sock.send_to(req.as_bytes(), SSDP_ADDR);
    }

    let deadline = Instant::now() + timeout;
    let mut seen_locations: Vec<String> = Vec::new();
    let mut buf = [0u8; 4096];
    let mut last_err = String::from("no UPnP Internet Gateway Device responded on LAN (is UPnP enabled in router settings?)");

    while Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, _src)) => {
                let resp = String::from_utf8_lossy(&buf[..n]);
                if let Some(location) = extract_header(&resp, "location") {
                    if seen_locations.iter().any(|x| x.eq_ignore_ascii_case(&location)) {
                        continue;
                    }
                    seen_locations.push(location.clone());
                    match fetch_and_parse_gateway(&location, local_ip) {
                        Ok(gw) => return Ok(gw),
                        Err(e) => last_err = format!("gateway {} skipped: {}", location, e),
                    }
                }
            }
            Err(e) if crate::is_transient_udp_error(&e) => continue,
            Err(e) => return Err(format!("SSDP recv failed: {}", e)),
        }
    }

    Err(last_err)
}

impl Gateway {
    pub fn get_external_ip(&self) -> Result<Ipv4Addr, String> {
        let body = format!(
            "<u:GetExternalIPAddress xmlns:u=\"{}\"></u:GetExternalIPAddress>",
            self.service_type
        );
        let xml = self
            .soap_action("GetExternalIPAddress", &body)
            .map_err(|(code, msg)| format!("GetExternalIPAddress failed (HTTP {}): {}", code, msg))?;
        let ip_str = extract_xml_tag(&xml, "NewExternalIPAddress")
            .ok_or_else(|| "router response missing <NewExternalIPAddress>".to_string())?;
        ip_str
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|e| format!("invalid external IP '{}': {}", ip_str.trim(), e))
    }

    /// Maps `external_port` (UDP) -> `internal_ip:internal_port`.
    /// Automatically retries with permanent lease (0) if the router returns UPnP error 725.
    pub fn add_udp_mapping(
        &self,
        external_port: u16,
        internal_ip: Ipv4Addr,
        internal_port: u16,
        lease_secs: u32,
        description: &str,
    ) -> Result<u32, String> {
        match self.add_udp_mapping_once(
            external_port,
            internal_ip,
            internal_port,
            lease_secs,
            description,
        ) {
            Ok(()) => Ok(lease_secs),
            Err((_status, msg)) if lease_secs != 0 && msg.contains("725") => {
                self.add_udp_mapping_once(external_port, internal_ip, internal_port, 0, description)
                    .map_err(|(s, m)| format!("AddPortMapping (lease=0 retry) failed (HTTP {}): {}", s, m))?;
                Ok(0)
            }
            Err((status, msg)) => Err(format!("AddPortMapping failed (HTTP {}): {}", status, msg)),
        }
    }

    fn add_udp_mapping_once(
        &self,
        external_port: u16,
        internal_ip: Ipv4Addr,
        internal_port: u16,
        lease_secs: u32,
        description: &str,
    ) -> Result<(), (u16, String)> {
        let desc = xml_escape(description);
        let body = format!(
            "<u:AddPortMapping xmlns:u=\"{st}\">\
             <NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{external_port}</NewExternalPort>\
             <NewProtocol>UDP</NewProtocol>\
             <NewInternalPort>{internal_port}</NewInternalPort>\
             <NewInternalClient>{internal_ip}</NewInternalClient>\
             <NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>{desc}</NewPortMappingDescription>\
             <NewLeaseDuration>{lease_secs}</NewLeaseDuration>\
             </u:AddPortMapping>",
            st = self.service_type
        );
        self.soap_action("AddPortMapping", &body).map(|_| ())
    }

    pub fn remove_udp_mapping(&self, external_port: u16) -> Result<(), String> {
        let body = format!(
            "<u:DeletePortMapping xmlns:u=\"{st}\">\
             <NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{external_port}</NewExternalPort>\
             <NewProtocol>UDP</NewProtocol>\
             </u:DeletePortMapping>",
            st = self.service_type
        );
        self.soap_action("DeletePortMapping", &body)
            .map(|_| ())
            .map_err(|(code, msg)| format!("DeletePortMapping failed (HTTP {}): {}", code, msg))
    }

    fn soap_action(&self, action: &str, inner_xml: &str) -> Result<String, (u16, String)> {
        let envelope = format!(
            "<?xml version=\"1.0\"?>\r\n\
             <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
             <s:Body>{inner_xml}</s:Body></s:Envelope>"
        );
        let parsed = parse_http_url(&self.control_url).map_err(|e| (0, e))?;
        let req = format!(
            "POST {path} HTTP/1.1\r\n\
             Host: {host}:{port}\r\n\
             Content-Type: text/xml; charset=\"utf-8\"\r\n\
             Content-Length: {len}\r\n\
             SOAPACTION: \"{st}#{action}\"\r\n\
             Connection: close\r\n\r\n\
             {envelope}",
            path = parsed.path,
            host = parsed.host,
            port = parsed.port,
            len = envelope.len(),
            st = self.service_type,
        );
        let (status, resp_body) = http_exchange(&parsed.host, parsed.port, req.as_bytes())
            .map_err(|e| (0, e))?;
        if (200..300).contains(&status) {
            Ok(resp_body)
        } else {
            let err_code = extract_xml_tag(&resp_body, "errorCode").unwrap_or_default();
            let err_desc = extract_xml_tag(&resp_body, "errorDescription").unwrap_or_default();
            if !err_code.is_empty() || !err_desc.is_empty() {
                Err((status, format!("UPnP error {} ({})", err_code.trim(), err_desc.trim())))
            } else {
                Err((status, resp_body.chars().take(240).collect()))
            }
        }
    }
}

/// Convenience helper: discovers gateway, maps UDP port, and fetches external IP.
pub fn open_udp_port(port: u16, lease_secs: u32, desc: &str) -> Result<MappingGuardInfo, String> {
    let gateway = discover_gateway(Duration::from_millis(2500))?;
    let effective_lease_secs =
        gateway.add_udp_mapping(port, gateway.local_ip, port, lease_secs, desc)?;
    let external_ip = gateway.get_external_ip()?;
    Ok(MappingGuardInfo {
        gateway,
        external_ip,
        external_port: port,
        effective_lease_secs,
    })
}

fn fetch_and_parse_gateway(location_url: &str, local_ip: Ipv4Addr) -> Result<Gateway, String> {
    let parsed = parse_http_url(location_url)?;
    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {host}:{port}\r\n\
         Connection: close\r\n\
         User-Agent: larp-coop/0.1\r\n\r\n",
        path = parsed.path,
        host = parsed.host,
        port = parsed.port
    );
    let (status, xml) = http_exchange(&parsed.host, parsed.port, req.as_bytes())?;
    if !(200..300).contains(&status) {
        return Err(format!("description XML returned HTTP {}", status));
    }
    let (service_type, control_url) = parse_igd_service_xml(location_url, &xml)
        .ok_or_else(|| "no WANIPConnection/WANPPPConnection service in XML".to_string())?;
    Ok(Gateway {
        location_url: location_url.to_string(),
        control_url,
        service_type,
        local_ip,
    })
}

fn parse_igd_service_xml(location_url: &str, xml: &str) -> Option<(String, String)> {
    let url_base = extract_xml_tag(xml, "URLBase")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let base = url_base.as_deref().unwrap_or(location_url);

    let lower = xml.to_ascii_lowercase();
    let mut cursor = 0usize;
    let mut best: Option<(u8, String, String)> = None;

    while let Some(rel_start) = lower[cursor..].find("<service>") {
        let start = cursor + rel_start;
        let Some(rel_end) = lower[start..].find("</service>") else {
            break;
        };
        let end = start + rel_end + "</service>".len();
        let block = &xml[start..end];
        cursor = end;

        if let (Some(st), Some(ctrl)) = (
            extract_xml_tag(block, "serviceType"),
            extract_xml_tag(block, "controlURL"),
        ) {
            let st_trim = st.trim();
            let prio = if st_trim.eq_ignore_ascii_case("urn:schemas-upnp-org:service:WANIPConnection:2") {
                Some(3)
            } else if st_trim.eq_ignore_ascii_case("urn:schemas-upnp-org:service:WANIPConnection:1") {
                Some(2)
            } else if st_trim.eq_ignore_ascii_case("urn:schemas-upnp-org:service:WANPPPConnection:1") {
                Some(1)
            } else {
                None
            };
            if let Some(p) = prio {
                if let Some(resolved) = resolve_url(base, ctrl.trim()) {
                    if best.as_ref().map(|b| p > b.0).unwrap_or(true) {
                        best = Some((p, st_trim.to_string(), resolved));
                    }
                }
            }
        }
    }

    best.map(|(_, st, ctrl)| (st, ctrl))
}

fn resolve_url(base: &str, relative_or_abs: &str) -> Option<String> {
    if relative_or_abs.starts_with("http://") || relative_or_abs.starts_with("https://") {
        return Some(relative_or_abs.to_string());
    }
    let parsed = parse_http_url(base).ok()?;
    if relative_or_abs.starts_with('/') {
        Some(format!("http://{}:{}{}", parsed.host, parsed.port, relative_or_abs))
    } else {
        let dir = match parsed.path.rfind('/') {
            Some(idx) => &parsed.path[..=idx],
            None => "/",
        };
        Some(format!(
            "http://{}:{}{}{}",
            parsed.host, parsed.port, dir, relative_or_abs
        ))
    }
}

struct ParsedUrl {
    host: String,
    port: u16,
    path: String,
}

fn parse_http_url(url: &str) -> Result<ParsedUrl, String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
        .ok_or_else(|| format!("unsupported URL scheme: {}", trimmed))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            let port_num = p
                .parse::<u16>()
                .map_err(|_| format!("invalid port in URL: {}", trimmed))?;
            (h.to_string(), port_num)
        }
        None => (authority.to_string(), 80),
    };
    if host.is_empty() {
        return Err(format!("empty host in URL: {}", trimmed));
    }
    Ok(ParsedUrl {
        host,
        port,
        path: path.to_string(),
    })
}

fn http_exchange(host: &str, port: u16, request: &[u8]) -> Result<(u16, String), String> {
    let addr: SocketAddr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS resolve {}:{} failed: {}", host, port, e))?
        .next()
        .ok_or_else(|| format!("no address for {}:{}", host, port))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("TCP connect {} failed: {}", addr, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    stream
        .write_all(request)
        .map_err(|e| format!("HTTP write failed: {}", e))?;

    let mut raw = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&tmp[..n]);
                if raw.len() > 256 * 1024 {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if raw.is_empty() {
                    return Err(format!("HTTP read failed: {}", e));
                }
                break;
            }
        }
    }

    parse_http_response(&raw)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, String), String> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response (missing header separator)".to_string())?;
    let header_str = String::from_utf8_lossy(&raw[..sep]);
    let body_bytes = &raw[sep + 4..];

    let status_line = header_str.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {}", status_line))?;

    let is_chunked = extract_header(&header_str, "transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);

    let decoded = if is_chunked {
        decode_chunked(body_bytes)
    } else {
        body_bytes.to_vec()
    };
    Ok((status, String::from_utf8_lossy(&decoded).into_owned()))
}

fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let Some(crlf) = data.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&data[..crlf]);
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        data = &data[crlf + 2..];
        if chunk_len == 0 || chunk_len > data.len() {
            break;
        }
        out.extend_from_slice(&data[..chunk_len]);
        data = &data[chunk_len..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    out
}

fn extract_header(headers: &str, name: &str) -> Option<String> {
    for line in headers.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    let tag_lower = tag.to_ascii_lowercase();

    // Match either `<tag>` / `<tag ...>` or `<ns:tag>` / `<ns:tag ...>`
    let mut search_from = 0usize;
    while let Some(lt) = lower[search_from..].find('<') {
        let open_pos = search_from + lt;
        let Some(gt_rel) = lower[open_pos..].find('>') else {
            break;
        };
        let gt_pos = open_pos + gt_rel;
        let tag_header = lower[open_pos + 1..gt_pos].trim();
        let name_token = tag_header.split_whitespace().next().unwrap_or("");
        let bare_name = name_token.rsplit(':').next().unwrap_or(name_token);

        if bare_name == tag_lower && !tag_header.starts_with('/') && !tag_header.ends_with('/') {
            let content_start = gt_pos + 1;
            // Find matching closing tag `</...tag>`
            let mut close_cursor = content_start;
            while let Some(cl_rel) = lower[close_cursor..].find("</") {
                let cl_pos = close_cursor + cl_rel;
                let Some(cl_gt_rel) = lower[cl_pos..].find('>') else {
                    break;
                };
                let cl_name = lower[cl_pos + 2..cl_pos + cl_gt_rel].trim();
                let cl_bare = cl_name.rsplit(':').next().unwrap_or(cl_name);
                if cl_bare == tag_lower {
                    return Some(xml[content_start..cl_pos].to_string());
                }
                close_cursor = cl_pos + cl_gt_rel + 1;
            }
            return None;
        }
        search_from = gt_pos + 1;
    }
    None
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_igd_description_xml_with_relative_control_url() {
        let xml = r#"
<root>
  <device>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1</serviceType>
        <controlURL>/ctl/CmnIfCfg</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
        <controlURL>/ctl/IPConn</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;
        let (st, ctrl) = parse_igd_service_xml("http://192.168.1.1:5000/rootDesc.xml", xml).unwrap();
        assert_eq!(st, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(ctrl, "http://192.168.1.1:5000/ctl/IPConn");
    }

    #[test]
    fn extracts_namespaced_soap_tags() {
        let resp = r#"<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress>198.51.100.25</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>"#;
        assert_eq!(
            extract_xml_tag(resp, "NewExternalIPAddress").as_deref(),
            Some("198.51.100.25")
        );
    }

    #[test]
    fn decodes_chunked_http_body() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let (status, body) = parse_http_response(raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "hello world");
    }

    #[test]
    fn detects_cgnat_and_private_ips() {
        assert!(cgnat_or_private_warning(Ipv4Addr::new(100, 64, 1, 5)).is_some());
        assert!(cgnat_or_private_warning(Ipv4Addr::new(192, 168, 0, 10)).is_some());
        assert!(cgnat_or_private_warning(Ipv4Addr::new(198, 51, 100, 7)).is_none());
    }
}
