//! Защищённое соединение средствами самой системы: сертификаты берутся из неё же.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::error::{Error, Result};

pub trait Stream: Read + Write + Send {
    /// Сколько ждать ответа. Менять время можно только у самого сокета: копия в Windows помнит своё.
    fn set_patience(&self, time: Duration) -> std::io::Result<()>;
}

impl Stream for TcpStream {
    fn set_patience(&self, time: Duration) -> std::io::Result<()> {
        self.set_read_timeout(Some(time))
    }
}

#[cfg(windows)]
type Secured = schannel::tls_stream::TlsStream<TcpStream>;
#[cfg(not(windows))]
type Secured = native_tls::TlsStream<TcpStream>;

impl Stream for Secured {
    fn set_patience(&self, time: Duration) -> std::io::Result<()> {
        self.get_ref().set_patience(time)
    }
}

pub fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>> {
    let found: Vec<SocketAddr> = (host, port).to_socket_addrs().map_err(|_| Error::Dns)?.collect();
    if found.is_empty() { Err(Error::Dns) } else { Ok(found) }
}

pub fn connect(addresses: &[SocketAddr], timeout: Duration) -> Result<TcpStream> {
    let mut last = Error::Dns;
    for address in addresses {
        match TcpStream::connect_timeout(address, timeout) {
            Ok(stream) => {
                stream.set_read_timeout(Some(timeout))?;
                stream.set_write_timeout(Some(timeout))?;
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(error) => last = error.into(),
        }
    }
    Err(last)
}

/// Зашифровать соединение. Чужой или просроченный сертификат: ошибка.
#[cfg(not(windows))]
pub fn secure(host: &str, stream: TcpStream) -> Result<Box<dyn Stream>> {
    use native_tls::{HandshakeError, TlsConnector};
    let connector = TlsConnector::new().map_err(|e| Error::Io(e.to_string()))?;
    match connector.connect(host, stream) {
        Ok(stream) => Ok(Box::new(stream)),
        Err(HandshakeError::WouldBlock(_)) => Err(Error::Io("сервер не ответил вовремя".into())),
        Err(HandshakeError::Failure(error)) => {
            let text = error.to_string();
            Err(if text.to_lowercase().contains("certificate") { Error::Cert } else { Error::Io(text) })
        }
    }
}

#[cfg(windows)]
pub fn secure(host: &str, stream: TcpStream) -> Result<Box<dyn Stream>> {
    use schannel::schannel_cred::{Direction, Protocol, SchannelCred};
    use schannel::tls_stream::{Builder, HandshakeError};
    let acquire = |protocols: &[Protocol]| {
        SchannelCred::builder().enabled_protocols(protocols).acquire(Direction::Outbound)
    };
    // старые Windows 10 не знают TLS 1.3
    let cred = acquire(&[Protocol::Tls12, Protocol::Tls13]).or_else(|_| acquire(&[Protocol::Tls12]))?;
    let mut builder = Builder::new();
    builder.domain(host);
    if let Some(store) = extra_roots() {
        builder.cert_store(store);
    }
    match builder.connect(cred, stream) {
        Ok(stream) => Ok(Box::new(stream)),
        Err(HandshakeError::Interrupted(_)) => Err(Error::Io("сервер не ответил вовремя".into())),
        Err(HandshakeError::Failure(error)) => Err(match error.raw_os_error().map(|code| code as u32) {
            // недоверенный корень, чужое имя, срок действия, отзыв, негодная цепочка
            Some(0x8009_0322 | 0x8009_0325 | 0x8009_0327 | 0x8009_0328 | 0x800B_0101..=0x800B_0114 | 0x8009_2010) => Error::Cert,
            Some(code @ 0x8009_0000..=0x8009_FFFF) => Error::Io(format!("ошибка шифрования {code:X}")),
            _ => error.into(),
        }),
    }
}

pub fn dial(host: &str, port: u16, timeout: Duration) -> Result<Box<dyn Stream>> {
    secure(host, connect(&resolve(host, port)?, timeout)?)
}

#[cfg(all(windows, feature = "fake"))]
fn extra_roots() -> Option<schannel::cert_store::CertStore> {
    let pem = std::fs::read_to_string(std::env::var_os("CODECATCHER_CA")?).ok()?;
    let cert = schannel::cert_context::CertContext::from_pem(&pem).ok()?;
    let mut store = schannel::cert_store::Memory::new().ok()?;
    store.add_encoded_certificate(cert.to_der()).ok()?;
    Some(store.into_store())
}

#[cfg(all(windows, not(feature = "fake")))]
fn extra_roots() -> Option<schannel::cert_store::CertStore> {
    None
}

/// Адрес в открытом интернете, а не в домашней сети и не на этом компьютере.
pub fn is_global(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation() || a == 0 || a >= 224
                || (a == 100 && (64..128).contains(&b)) || (a == 192 && b == 0 && c == 0) || (a == 198 && (b & 0xfe) == 18))
        }
        IpAddr::V6(ip) => {
            if let Some(inner) = ip.to_ipv4_mapped() {
                return is_global(inner.into());
            }
            let s = ip.segments();
            // обычные адреса начинаются с 2 или 3; внутри 2002::/16 и 2001:0::/23 может прятаться что угодно
            (s[0] & 0xe000) == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}
