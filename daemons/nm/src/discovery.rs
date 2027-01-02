use std::collections::HashSet;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::time::{Instant, timeout_at};

use anyhow::Result;
use futures::StreamExt;
use nm_api::model::{DiscoveredService, DiscoveryAddress, DiscoverySnapshot, DiscoveryTxtRecord};
use nm_api::params::AddressFamily;
use zbus::{Connection, Proxy};

use crate::error::{
    DomainError, ErrorCode, ErrorOperation, ErrorSource, Problem, Rule, ensure_domain, field_name,
    service_is_absent,
};

pub(crate) const RESOLVED_DESTINATION: &str = "org.freedesktop.resolve1";
pub(crate) const RESOLVED_PATH: &str = "/org/freedesktop/resolve1";
pub(crate) const RESOLVED_INTERFACE: &str = "org.freedesktop.resolve1.Manager";
const MDNS_DOMAIN: &str = "local";
const AF_UNSPEC: i32 = 0;
const AF_INET: i32 = 2;
const AF_INET6: i32 = 10;

type ResolvedAddress = (i32, i32, Vec<u8>);
type ResolvedService = (u16, u16, u16, String, Vec<ResolvedAddress>, String);
type ResolveServiceReply = (
    Vec<ResolvedService>,
    Vec<Vec<u8>>,
    String,
    String,
    String,
    u64,
);
type ResolvedRecord = (i32, u16, u16, Vec<u8>);
type ResolveRecordReply = (Vec<ResolvedRecord>, u64);

const DNS_CLASS_IN: u16 = 1;
const DNS_TYPE_PTR: u16 = 12;
const MAX_DISCOVERY_INSTANCES: usize = 128;
/// The most places (SRV records) of one instance that are told. A service of mDNS is at one,
/// and RFC 6763 (section 5) has more only for servers that share their work.
const MAX_PLACES: usize = 8;
/// The most bytes of text of one instance that are told, as they are in its TXT record. RFC 6763
/// (section 6.2) has 200 for what a device usually says, 400 for a printer, and advises against
/// more than 1300. This is three times that.
const MAX_TEXT: usize = 4096;
/// The most bytes of memory for the services of one answer. Written down they are less, so the
/// answer is never one that is refused for its length.
const MAX_SERVICES: usize =
    <nm_api::network::DiscoverServices as shelllist_daemon_core::api::Call>::MOST_ANSWER as usize;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(8);
const INSTANCE_TIMEOUT: Duration = Duration::from_secs(2);
// SD_RESOLVED_MDNS_IPV4 / SD_RESOLVED_MDNS_IPV6: never fall back to
// unicast DNS or LLMNR for this local-discovery API.
const MDNS_IPV4: u64 = 1 << 3;
const MDNS_IPV6: u64 = 1 << 4;

#[derive(Debug)]
pub(crate) struct ServiceQuery {
    pub(crate) service_type: String,
    pub(crate) name: Option<String>,
    pub(crate) interface_index: i32,
    pub(crate) family: AddressFamily,
}

impl ServiceQuery {
    pub(crate) fn new(
        service_type: String,
        name: Option<String>,
        interface_index: Option<i32>,
        family: AddressFamily,
    ) -> Result<Self> {
        validate_service_type(&service_type)?;
        // An instance is one DNS label. Spaces (including leading/trailing
        // spaces) are meaningful and must not be trimmed.
        let name = name.filter(|name| !name.is_empty());
        if name.as_ref().is_some_and(|name| name.len() > 63) {
            return Err(DomainError::validation(
                ErrorOperation::Discovery,
                field_name!("name"),
                Rule::Length { least: 1, most: 63 },
                "DNS-SD service instance names must not exceed 63 bytes",
            )
            .into());
        }
        let interface_index = interface_index.unwrap_or(0);
        if interface_index < 0 {
            return Err(DomainError::validation(
                ErrorOperation::Discovery,
                field_name!("interface_index"),
                Rule::Range {
                    least: 0,
                    most: i32::MAX.into(),
                },
                "discovery interface_index must be zero or a positive interface index",
            )
            .into());
        }
        Ok(Self {
            service_type,
            name,
            interface_index,
            family,
        })
    }
}

fn mdns_flags(family: AddressFamily) -> u64 {
    match family {
        AddressFamily::Any => MDNS_IPV4 | MDNS_IPV6,
        AddressFamily::Ipv4 => MDNS_IPV4,
        AddressFamily::Ipv6 => MDNS_IPV6,
    }
}

fn resolved_value(family: AddressFamily) -> i32 {
    match family {
        AddressFamily::Any => AF_UNSPEC,
        AddressFamily::Ipv4 => AF_INET,
        AddressFamily::Ipv6 => AF_INET6,
    }
}

pub(crate) async fn resolve_services(
    conn: Connection,
    query: &ServiceQuery,
) -> Result<DiscoverySnapshot> {
    let deadline = Instant::now() + DISCOVERY_TIMEOUT;
    let proxy = timeout_at(
        deadline,
        Proxy::new(
            &conn,
            RESOLVED_DESTINATION,
            RESOLVED_PATH,
            RESOLVED_INTERFACE,
        ),
    )
    .await
    .map_err(|_| discovery_timeout())?
    .map_err(unresolved)?;
    resolve_with_proxy(&proxy, query, deadline).await
}

async fn resolve_with_proxy(
    proxy: &Proxy<'_>,
    query: &ServiceQuery,
    deadline: Instant,
) -> Result<DiscoverySnapshot> {
    match query.name.as_deref() {
        Some(instance) => resolve_one(proxy, query, query.interface_index, instance, deadline)
            .await
            .map(|reply| {
                let mut heard = Heard::default();
                let response_flags = heard.take(reply);
                DiscoverySnapshot {
                    services: heard.services,
                    warnings: heard.warnings,
                    ..empty_snapshot(query, response_flags)
                }
            }),
        None => browse(proxy, query, deadline).await,
    }
}

async fn resolve_one(
    proxy: &Proxy<'_>,
    query: &ServiceQuery,
    interface_index: i32,
    instance: &str,
    deadline: Instant,
) -> Result<ResolveServiceReply> {
    timeout_at(
        deadline,
        proxy.call(
            "ResolveService",
            &(
                interface_index,
                instance,
                query.service_type.as_str(),
                MDNS_DOMAIN,
                resolved_value(query.family),
                mdns_flags(query.family),
            ),
        ),
    )
    .await
    .map_err(|_| discovery_timeout())?
    .map_err(unresolved)
}

/// What the resolver said no with, or that there is none.
fn unresolved(error: zbus::Error) -> anyhow::Error {
    if service_is_absent(&error) {
        return DomainError::new(
            ErrorCode::NotFound,
            ErrorOperation::Discovery,
            ErrorSource::Dbus,
            "systemd-resolved does not run",
        )
        .said(Problem::NoResolver)
        .with_cause(error.into())
        .into();
    }
    ensure_domain(ErrorOperation::Discovery, error.into())
}

fn discovery_timeout() -> anyhow::Error {
    DomainError::timeout(
        ErrorOperation::Discovery,
        "mDNS discovery deadline exceeded",
    )
    .into()
}

async fn browse(
    proxy: &Proxy<'_>,
    query: &ServiceQuery,
    deadline: Instant,
) -> Result<DiscoverySnapshot> {
    let record_name = format!("{}.{}", query.service_type, MDNS_DOMAIN);
    let reply: ResolveRecordReply = match timeout_at(
        deadline,
        proxy.call(
            "ResolveRecord",
            &(
                query.interface_index,
                record_name.as_str(),
                DNS_CLASS_IN,
                DNS_TYPE_PTR,
                mdns_flags(query.family),
            ),
        ),
    )
    .await
    .map_err(|_| discovery_timeout())?
    {
        Ok(reply) => reply,
        Err(error) if empty_browse_error(&error) => return Ok(empty_snapshot(query, 0)),
        Err(error) => return Err(unresolved(error)),
    };

    let (records, response_flags) = reply;
    let (instances, warnings) = browse_instances(records, query);
    let mut heard = Heard {
        warnings,
        ..Heard::default()
    };
    let response_flags = resolve_instances(
        proxy,
        query,
        instances,
        response_flags,
        &mut heard,
        deadline,
    )
    .await;
    Ok(DiscoverySnapshot {
        services: heard.services,
        warnings: heard.warnings,
        ..empty_snapshot(query, response_flags)
    })
}

fn browse_instances(
    records: Vec<ResolvedRecord>,
    query: &ServiceQuery,
) -> (Vec<(i32, String)>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    let mut candidates = records
        .into_iter()
        .filter_map(|record| match browse_instance(record, query) {
            Ok(instance) => instance,
            Err(message) => {
                warnings.push(message.to_string());
                None
            }
        })
        .filter(|(interface, instance)| seen.insert((*interface, instance.to_ascii_lowercase())));
    let instances = candidates.by_ref().take(MAX_DISCOVERY_INSTANCES).collect();
    // One unique lookahead distinguishes a full result from a truncated one.
    // Duplicates and invalid records still receive their normal treatment until
    // that point; nothing after the first excess unique instance is inspected.
    if candidates.next().is_some() {
        warnings.push(format!(
            "limited DNS-SD resolution to {MAX_DISCOVERY_INSTANCES} instances"
        ));
    }
    (instances, warnings)
}

fn browse_instance(
    (interface, class, record_type, bytes): ResolvedRecord,
    query: &ServiceQuery,
) -> std::result::Result<Option<(i32, String)>, &'static str> {
    if interface <= 0 || (query.interface_index != 0 && interface != query.interface_index) {
        return Err("ignored a DNS-SD record from an unexpected interface");
    }
    if class != DNS_CLASS_IN || record_type != DNS_TYPE_PTR {
        return Ok(None);
    }
    let instance = ptr_instance(&bytes, &query.service_type, MDNS_DOMAIN)
        .ok_or("ignored one malformed DNS-SD PTR record")?;
    Ok(Some((interface, instance)))
}

async fn resolve_instances(
    proxy: &Proxy<'_>,
    query: &ServiceQuery,
    instances: Vec<(i32, String)>,
    mut response_flags: u64,
    heard: &mut Heard,
    deadline: Instant,
) -> u64 {
    // A stale instance must not hold up every other device. Bound concurrency
    // as well as elapsed time; dropping the stream cancels outstanding calls.
    let mut resolutions = futures::stream::iter(instances)
        .map(|(interface_index, instance)| async move {
            let instance_deadline = deadline.min(Instant::now() + INSTANCE_TIMEOUT);
            let reply =
                resolve_one(proxy, query, interface_index, &instance, instance_deadline).await;
            (interface_index, instance, reply)
        })
        .buffer_unordered(8);
    loop {
        if Instant::now() >= deadline {
            let late = "mDNS discovery deadline exceeded; results are incomplete";
            heard.warnings.push(late.to_string());
            break;
        }
        let Some((interface, instance, reply)) = resolutions.next().await else {
            break;
        };
        match reply {
            Ok(reply) => response_flags |= heard.take(reply),
            Err(error) => heard.warnings.push(format!(
                "could not resolve DNS-SD instance {instance} on interface {interface}: {error:#}"
            )),
        }
        if heard.is_full {
            break;
        }
    }
    response_flags
}

fn empty_snapshot(query: &ServiceQuery, response_flags: u64) -> DiscoverySnapshot {
    DiscoverySnapshot {
        source: "systemd-resolved".into(),
        service_type: query.service_type.clone(),
        domain: MDNS_DOMAIN.into(),
        instance: query.name.clone(),
        interface_index: query.interface_index,
        family: query.family,
        response_flags,
        services: Vec::new(),
        warnings: Vec::new(),
    }
}

/// What is there to tell. Anybody on the network can answer a question of mDNS, and as much as
/// they like, so each has its share of this and all together have an end.
#[derive(Default)]
struct Heard {
    services: Vec<DiscoveredService>,
    warnings: Vec<String>,
    /// What the services take of [`MAX_SERVICES`].
    bytes: usize,
    is_full: bool,
}

impl Heard {
    /// Gives the flags of the reply.
    fn take(&mut self, reply: ResolveServiceReply) -> u64 {
        let (places, texts, instance, service_type, domain, response_flags) = reply;
        let mut left = MAX_TEXT;
        let (said, places_said) = (texts.len(), places.len());
        let txt: Vec<_> = texts
            .into_iter()
            .map_while(|text| {
                // Its length is a byte of the record as well.
                left = left.checked_sub(text.len() + 1)?;
                Some(txt_record(text))
            })
            .collect();
        if txt.len() < said {
            self.warnings.push(format!(
                "left out what DNS-SD instance {instance} says after {MAX_TEXT} bytes of text"
            ));
        }
        if places_said > MAX_PLACES {
            self.warnings.push(format!(
                "left out {} of the places of DNS-SD instance {instance}",
                places_said - MAX_PLACES
            ));
        }
        for (priority, weight, port, hostname, addresses, canonical_hostname) in
            places.into_iter().take(MAX_PLACES)
        {
            let service = DiscoveredService {
                instance: instance.clone(),
                service_type: service_type.clone(),
                domain: domain.clone(),
                hostname,
                canonical_hostname,
                port,
                priority,
                weight,
                addresses: addresses.into_iter().map(discovery_address).collect(),
                txt: txt.clone(),
            };
            self.bytes += size_in_memory(&service);
            if self.bytes > MAX_SERVICES {
                self.is_full = true;
                let full = "the devices say more than one answer has; results are incomplete";
                self.warnings.push(full.to_string());
                break;
            }
            self.services.push(service);
        }
        response_flags
    }
}

fn size_in_memory(service: &DiscoveredService) -> usize {
    let one = |text: &Option<String>| text.as_ref().map_or(0, String::len);
    let texts = service.txt.iter().map(|text| {
        size_of::<DiscoveryTxtRecord>() + one(&text.key) + one(&text.value) + text.raw_hex.len()
    });
    let addresses = service.addresses.iter().map(|it| {
        size_of::<DiscoveryAddress>() + it.address.len() + it.raw_hex.len() + it.family.len()
    });
    let names = [
        &service.instance,
        &service.service_type,
        &service.domain,
        &service.hostname,
        &service.canonical_hostname,
    ];
    let names = names.into_iter().map(|name| name.len());
    size_of::<DiscoveredService>() + texts.chain(addresses).chain(names).sum::<usize>()
}

fn empty_browse_error(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, _, _)
            if matches!(
                name.as_str(),
                "org.freedesktop.resolve1.NoSuchRR"
                    | "org.freedesktop.resolve1.DnsError.NXDOMAIN"
            )
    )
}

fn ptr_instance(record: &[u8], service_type: &str, domain: &str) -> Option<String> {
    let mut offset = 0;
    let owner = dns_labels(record, &mut offset)?;
    let expected_owner = format!("{service_type}.{domain}");
    if !labels_match(&owner, &expected_owner) {
        return None;
    }
    let record_type = u16::from_be_bytes(take_bytes(record, &mut offset)?);
    let record_class = u16::from_be_bytes(take_bytes(record, &mut offset)?);
    take_bytes::<4>(record, &mut offset)?;
    let data_length = usize::from(u16::from_be_bytes(take_bytes(record, &mut offset)?));
    let data_end = offset.checked_add(data_length)?;
    if record_type != DNS_TYPE_PTR || record_class != DNS_CLASS_IN || data_end != record.len() {
        return None;
    }
    let labels = dns_labels(&record[..data_end], &mut offset)?;
    if offset != data_end {
        return None;
    }
    let (instance, suffix) = labels.split_first()?;
    if !labels_match(suffix, &expected_owner) {
        return None;
    }
    std::str::from_utf8(instance).ok().map(str::to_string)
}

fn labels_match(labels: &[&[u8]], name: &str) -> bool {
    labels.len() == name.split('.').count()
        && labels
            .iter()
            .zip(name.split('.'))
            .all(|(label, expected)| label.eq_ignore_ascii_case(expected.as_bytes()))
}

fn dns_labels<'a>(bytes: &'a [u8], offset: &mut usize) -> Option<Vec<&'a [u8]>> {
    let start = *offset;
    let mut labels = Vec::new();
    loop {
        let length = usize::from(*bytes.get(*offset)?);
        *offset += 1;
        if length == 0 {
            return (*offset - start <= 255).then_some(labels);
        }
        if length > 63 || *offset - start + length >= 255 {
            return None;
        }
        let end = offset.checked_add(length)?;
        labels.push(bytes.get(*offset..end)?);
        *offset = end;
    }
}

fn take_bytes<const N: usize>(bytes: &[u8], offset: &mut usize) -> Option<[u8; N]> {
    let end = offset.checked_add(N)?;
    let value = bytes.get(*offset..end)?.try_into().ok()?;
    *offset = end;
    Some(value)
}

fn discovery_address((interface_index, family, bytes): ResolvedAddress) -> DiscoveryAddress {
    let (family_name, address) = match (family, bytes.as_slice()) {
        (AF_INET, [a, b, c, d]) => ("ipv4", Ipv4Addr::new(*a, *b, *c, *d).to_string()),
        (AF_INET6, bytes) if bytes.len() == 16 => {
            let mut octets = [0_u8; 16];
            octets.copy_from_slice(bytes);
            ("ipv6", Ipv6Addr::from(octets).to_string())
        }
        _ => ("unknown", hex(&bytes)),
    };
    DiscoveryAddress {
        interface_index,
        family: family_name.into(),
        address,
        raw_hex: hex(&bytes),
    }
}

fn txt_record(bytes: Vec<u8>) -> DiscoveryTxtRecord {
    let raw_hex = hex(&bytes);
    let text = String::from_utf8(bytes).ok();
    let (key, value) = match text.as_deref() {
        Some(text) => match text.split_once('=') {
            Some((key, value)) => (Some(key.to_string()), Some(value.to_string())),
            None => (Some(text.to_string()), None),
        },
        None => (None, None),
    };
    DiscoveryTxtRecord {
        key,
        value,
        raw_hex,
    }
}

fn validate_service_type(service_type: &str) -> Result<()> {
    // RFC 6763 / RFC 6335 service names: 1–15 ASCII letters, digits or
    // hyphens, with at least one letter and no edge/consecutive hyphens.
    let valid = service_type
        .strip_suffix("._tcp")
        .or_else(|| service_type.strip_suffix("._udp"))
        .and_then(|label| label.strip_prefix('_'))
        .is_some_and(|label| {
            (1..=15).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && !label.contains("--")
                && label.bytes().any(|byte| byte.is_ascii_alphabetic())
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    if valid {
        Ok(())
    } else {
        Err(DomainError::validation(
            ErrorOperation::Discovery,
            field_name!("service_type"),
            Rule::Form,
            "service_type must be one DNS-SD type such as _googlecast._tcp",
        )
        .into())
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::Heard;

    mod dbus;

    #[test]
    #[ignore = "opt-in release timing/allocation benchmark"]
    fn benchmark_discovery_snapshot() -> anyhow::Result<()> {
        let reply = (
            vec![
                (
                    0,
                    0,
                    8009,
                    "device.local".into(),
                    vec![(3, 2, vec![192, 0, 2, 10])],
                    "device.local".into()
                );
                super::MAX_PLACES
            ],
            vec![b"fn=Living Room".to_vec(), vec![0xff, 0]],
            "Living Room".into(),
            "_googlecast._tcp".into(),
            "local".into(),
            16,
        );
        crate::test_support::performance::measure(
            "discovery_snapshot_8_services",
            500,
            || reply.clone(),
            |reply| {
                let mut heard = Heard::default();
                heard.take(reply);
                std::hint::black_box(heard.services);
                Ok(())
            },
        )
    }

    fn dns_name(labels: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for label in labels {
            bytes.push(label.len() as u8);
            bytes.extend_from_slice(label.as_bytes());
        }
        bytes.push(0);
        bytes
    }
}
