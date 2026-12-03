use anyhow::{anyhow, Result};
use std::io::Error;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::timeout;

const V2_SIGNATURE: [u8; 12] = [
    0x0d, 0x0a, 0x0d, 0x0a, 0x00, 0x0d, 0x0a, 0x0a, 0x51, 0x55, 0x49, 0x54,
];

pub struct ProxyStream {
    inner: TcpStream,
    pending: Vec<u8>,
    pos: usize,
}

impl ProxyStream {
    pub async fn accept(mut inner: TcpStream, peer: SocketAddr) -> Result<(Self, IpAddr)> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let source = timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Some(result) = try_parse_proxy_header(&buf, peer.ip()) {
                    let (header_len, source_ip) = result?;
                    let mut pending = buf.clone();
                    pending.drain(..header_len);
                    return Ok::<_, anyhow::Error>((pending, source_ip));
                }
                let n = inner.read(&mut tmp).await?;
                if n == 0 {
                    return Ok::<_, anyhow::Error>((buf.clone(), peer.ip()));
                }
                buf.extend_from_slice(&tmp[..n]);
            }
        })
        .await
        .map_err(|_| anyhow!("解析 PROXY protocol 头超时"))??;
        let (pending, source_ip) = source;
        Ok((
            Self {
                inner,
                pending,
                pos: 0,
            },
            source_ip,
        ))
    }
}

fn try_parse_proxy_header(buf: &[u8], peer_ip: IpAddr) -> Option<Result<(usize, IpAddr)>> {
    if buf.starts_with(b"PROXY ") {
        if let Some(end) = buf.windows(2).position(|w| w == b"\r\n") {
            let line_end = end + 2;
            let line = String::from_utf8_lossy(&buf[..end]);
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 6 || parts[1] != "TCP4" && parts[1] != "TCP6" {
                return Some(Ok((line_end, peer_ip)));
            }
            let ip = match parts[1] {
                "TCP4" => parts[2].parse::<Ipv4Addr>().map(IpAddr::V4),
                _ => parts[2].parse::<Ipv6Addr>().map(IpAddr::V6),
            };
            return Some(match ip {
                Ok(ip) => Ok((line_end, ip)),
                Err(_) => Ok((line_end, peer_ip)),
            });
        }
        return None;
    }

    if buf.len() >= V2_SIGNATURE.len() && buf[..V2_SIGNATURE.len()] == V2_SIGNATURE {
        if buf.len() < 16 {
            return None;
        }
        let ver_cmd = buf[12];
        let family = buf[13];
        let len = u16::from_be_bytes([buf[14], buf[15]]) as usize;
        let total = 16 + len;
        if buf.len() < total {
            return None;
        }
        if ver_cmd >> 4 != 2 || ver_cmd & 0x0f == 0 {
            return Some(Ok((total, peer_ip)));
        }
        let family = family >> 4;
        let addr_len = match family {
            1 => 4,
            2 => 16,
            _ => return Some(Ok((total, peer_ip))),
        };
        if len < addr_len * 2 + 4 {
            return Some(Ok((total, peer_ip)));
        }
        let src = &buf[16..16 + addr_len];
        let ip = if addr_len == 4 {
            IpAddr::V4(Ipv4Addr::new(src[0], src[1], src[2], src[3]))
        } else {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(src);
            IpAddr::V6(Ipv6Addr::from(octets))
        };
        return Some(Ok((total, ip)));
    }

    Some(Ok((0, peer_ip)))
}

impl AsyncRead for ProxyStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.pos < self.pending.len() {
            let remaining = &self.pending[self.pos..];
            let to_copy = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..to_copy]);
            self.pos += to_copy;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProxyStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::result::Result<usize, Error>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::result::Result<(), Error>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::result::Result<(), Error>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
