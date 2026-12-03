//! Peeling link, IP and TCP headers off a captured packet.

use std::net::IpAddr;

use etherparse::{NetSlice, SlicedPacket, TransportSlice};
use pcap::Linktype;

/// Linux "cooked" capture, what the `any` interface gives on older libpcap.
const LINUX_SLL: Linktype = Linktype(113);
/// Linux "cooked" capture v2, what the `any` interface gives on newer libpcap.
const LINUX_SLL2: Linktype = Linktype(276);
/// Raw IP packets, with no link header at all.
const RAW: Linktype = Linktype(101);
/// BSD loopback: a 4-byte address family, then IP.
const NULL: Linktype = Linktype(0);

/// One side of a TCP connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Endpoint {
    /// IP address.
    pub(crate) ip: IpAddr,
    /// TCP port.
    pub(crate) port: u16,
}

/// The parts of a TCP segment we use.
#[derive(Clone, Debug)]
pub(crate) struct Segment<'a> {
    /// Sender.
    pub(crate) from: Endpoint,
    /// Receiver.
    pub(crate) to: Endpoint,
    /// Sequence number of the first payload byte.
    pub(crate) seq: u32,
    /// Opens the connection.
    pub(crate) syn: bool,
    /// Closes this direction.
    pub(crate) fin: bool,
    /// Aborts the connection.
    pub(crate) rst: bool,
    /// The data carried.
    pub(crate) payload: &'a [u8],
}

/// Parses a captured frame of link type `linktype` down to its TCP segment.
///
/// Returns `None` for anything that isn't TCP over IPv4 or IPv6, or that
/// fails to parse.
pub(crate) fn parse(linktype: Linktype, data: &[u8]) -> Option<Segment<'_>> {
    let sliced = match linktype {
        Linktype::ETHERNET => SlicedPacket::from_ethernet(data).ok()?,
        LINUX_SLL => SlicedPacket::from_ip(data.get(16..)?).ok()?,
        LINUX_SLL2 => SlicedPacket::from_ip(data.get(20..)?).ok()?,
        NULL => SlicedPacket::from_ip(data.get(4..)?).ok()?,
        RAW => SlicedPacket::from_ip(data).ok()?,
        _ => return None,
    };
    let (source, destination) = match sliced.net? {
        NetSlice::Ipv4(ip) => (
            IpAddr::V4(ip.header().source_addr()),
            IpAddr::V4(ip.header().destination_addr()),
        ),
        NetSlice::Ipv6(ip) => (
            IpAddr::V6(ip.header().source_addr()),
            IpAddr::V6(ip.header().destination_addr()),
        ),
        NetSlice::Arp(_) => return None,
    };
    let TransportSlice::Tcp(tcp) = sliced.transport? else {
        return None;
    };
    Some(Segment {
        from: Endpoint {
            ip: source,
            port: tcp.source_port(),
        },
        to: Endpoint {
            ip: destination,
            port: tcp.destination_port(),
        },
        seq: tcp.sequence_number(),
        syn: tcp.syn(),
        fin: tcp.fin(),
        rst: tcp.rst(),
        payload: tcp.payload(),
    })
}

#[cfg(test)]
mod tests {
    use etherparse::PacketBuilder;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn parses_tcp_over_ethernet() {
        let builder = PacketBuilder::ethernet2([1; 6], [2; 6])
            .ipv4([10, 0, 0, 1], [192, 168, 1, 2], 64)
            .tcp(5555, 40000, 1234, 4096);
        let payload = [1, 0x08];
        let mut data = Vec::new();
        builder.write(&mut data, &payload).unwrap();

        let segment = parse(Linktype::ETHERNET, &data).unwrap();
        assert_eq!(segment.from.port, 5555);
        assert_eq!(segment.to.port, 40000);
        assert_eq!(segment.seq, 1234);
        assert_eq!(segment.payload, &payload);
        assert!(!segment.syn);
    }

    #[test]
    fn ignores_udp() {
        let builder = PacketBuilder::ethernet2([1; 6], [2; 6])
            .ipv4([10, 0, 0, 1], [192, 168, 1, 2], 64)
            .udp(5555, 40000);
        let mut data = Vec::new();
        builder.write(&mut data, &[0]).unwrap();
        assert!(parse(Linktype::ETHERNET, &data).is_none());
    }

    #[test]
    fn ignores_unknown_link_types() {
        assert!(parse(Linktype(9999), &[0; 64]).is_none());
    }
}
