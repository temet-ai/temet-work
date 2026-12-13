//! The daemon's self-signed certificate, the client's SHA-256 pin and their TLS connections.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{self, WebPkiSupportedAlgorithms, ring};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, Error, ServerConfig, ServerConnection,
    SignatureScheme, StreamOwned,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject};
use sha2::{Digest, Sha256};

use crate::token;

const NAME: &str = "temet-workd";

/// The two PEM files named in `listen`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub certificate: PathBuf,
    pub key: PathBuf,
}

impl Files {
    pub fn beside(token: &Path) -> Self {
        Self {
            certificate: token.with_file_name("tls.crt"),
            key: token.with_file_name("tls.key"),
        }
    }

    pub(crate) fn load(&self) -> Result<(ServerConfig, String), String> {
        let cert = CertificateDer::from_pem_file(&self.certificate)
            .map_err(|e| format!("{}: {e}", self.certificate.display()))?;
        let fingerprint = fingerprint(&cert);
        let file = token::private_file(&self.key, "TLS private key", "temet-work token --tls")?;
        let key = PrivateKeyDer::from_pem_reader(file)
            .map_err(|e| format!("{}: {e}", self.key.display()))?;
        let config = ServerConfig::builder_with_provider(ring::default_provider().into())
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|e| {
                format!(
                    "{} and {}: {e}",
                    self.certificate.display(),
                    self.key.display()
                )
            })?;
        Ok((config, fingerprint))
    }
}

/// Makes the certificate and key beside the TCP token and prints their paths and the fingerprint.
pub fn make(token: &Path, new: bool) -> Result<String, String> {
    let Files { certificate, key } = Files::beside(token);
    let exists = |path: &Path| {
        format!(
            "{} already exists: temet-work token --tls --new replaces both files",
            path.display()
        )
    };
    for path in [&certificate, &key] {
        if path.is_dir() {
            return Err(format!("{} is a directory", path.display()));
        }
        if !new && (path.exists() || path.is_symlink()) {
            return Err(exists(path));
        }
    }
    let pair = rcgen::generate_simple_self_signed(vec![NAME.into()])
        .map_err(|e| format!("cannot make a TLS certificate: {e}"))?;
    let private = token::stage(&key, pair.signing_key.serialize_pem().as_bytes())?;
    let public = token::stage(&certificate, pair.cert.pem().as_bytes())?;
    if private.place(new)? == token::Wrote::There {
        return Err(exists(&key));
    }
    if public.place(new)? == token::Wrote::There {
        return Err(exists(&certificate));
    }
    Ok(format!(
        "SHA-256 fingerprint: {}\n\nlisten = {{ address = \"HOST:PORT\", certificate = {}, key = {} }}",
        fingerprint(pair.cert.der()),
        toml::Value::String(certificate.display().to_string()),
        toml::Value::String(key.display().to_string()),
    ))
}

fn fingerprint(cert: &CertificateDer<'_>) -> String {
    temet_work_core::sender::Digest::from_bytes(&Sha256::digest(cert.as_ref())).0
}

/// The SHA-256 fingerprint of the exact certificate a client will accept.
#[derive(Clone, Debug)]
pub struct Fingerprint(String);

impl Fingerprint {
    pub fn parse(hex: &str) -> Result<Self, String> {
        let hex = hex.trim();
        let digits = hex.replace(':', "");
        if digits.len() != 64
            || !digits.bytes().all(|b| b.is_ascii_hexdigit())
            || (hex.contains(':') && !hex.split(':').all(|pair| pair.len() == 2))
        {
            return Err("the TLS certificate fingerprint takes 64 SHA-256 hex digits".into());
        }
        Ok(Self(digits.to_ascii_lowercase()))
    }

    pub(crate) fn for_client(query: Option<&str>) -> Result<Self, String> {
        if let Some(hex) = query {
            return Self::parse(hex);
        }
        let path = token::path().with_file_name("tls-fingerprint");
        let hex = std::fs::read_to_string(&path).map_err(|e| format!(
            "give the daemon's certificate fingerprint in tcps://HOST:PORT?sha256=HEX or in {}: {e}",
            path.display()
        ))?;
        Self::parse(&hex).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[derive(Debug)]
struct Pinned {
    expected: Fingerprint,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let seen = fingerprint(cert);
        if seen != self.expected.0 {
            return Err(Error::General(format!(
                "the daemon's certificate has SHA-256 fingerprint {seen}, expected {}. Check the fingerprint on the daemon's machine",
                self.expected.0
            )));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Completes the pinned handshake before the caller can write a hello.
pub(crate) fn connect<T: Read + Write>(
    mut socket: T,
    expected: Fingerprint,
) -> io::Result<StreamOwned<ClientConnection, T>> {
    let provider = ring::default_provider();
    let verifier = Pinned {
        expected,
        algorithms: provider.signature_verification_algorithms,
    };
    let config = ClientConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let name = ServerName::try_from(NAME).map_err(io::Error::other)?;
    let mut client = ClientConnection::new(Arc::new(config), name).map_err(io::Error::other)?;
    while client.is_handshaking() {
        client.complete_io(&mut socket)?;
    }
    Ok(StreamOwned::new(client, socket))
}

/// The TLS state shared by a connection's reader and writer.
#[derive(Clone)]
pub(crate) struct Server(Arc<Mutex<ServerConnection>>);

impl Server {
    pub(crate) fn open(files: &Files) -> Result<Self, String> {
        let (config, _) = files.load()?;
        let conn = ServerConnection::new(Arc::new(config)).map_err(|e| e.to_string())?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    fn lock(&self) -> io::Result<std::sync::MutexGuard<'_, ServerConnection>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("TLS connection failed"))
    }

    /// Reads the handshake and application records. Only successful records get a response.
    pub(crate) fn read(
        &self,
        socket: &mut (impl Read + Write),
        out: &mut [u8],
    ) -> io::Result<usize> {
        let mut bytes = [0; 4096];
        loop {
            {
                let mut conn = self.lock()?;
                match conn.reader().read(out) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    read => return read,
                }
            }
            let n = socket.read(&mut bytes)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let mut input = &bytes[..n];
            let mut conn = self.lock()?;
            while !input.is_empty() {
                if conn.read_tls(&mut input)? == 0 {
                    break;
                }
                conn.process_new_packets().map_err(io::Error::other)?;
                drain(&mut conn, socket)?;
            }
        }
    }

    pub(crate) fn write(&self, socket: &mut impl Write, bytes: &[u8]) -> io::Result<usize> {
        let mut conn = self.lock()?;
        let n = conn.writer().write(bytes)?;
        drain(&mut conn, socket)?;
        Ok(n)
    }
}

fn drain(conn: &mut ServerConnection, socket: &mut impl Write) -> io::Result<()> {
    while conn.wants_write() {
        if conn.write_tls(socket)? == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::short_dir;

    struct Wire {
        server: Server,
        input: &'static [u8],
        reads: usize,
        writes: usize,
    }

    impl Read for Wire {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(
                self.server.0.try_lock().is_ok(),
                "socket read blocked the writer"
            );
            self.reads += 1;
            self.input.read(&mut buf[..1])
        }
    }

    impl Write for Wire {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.writes += 1;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_tls_reader_waits_unlocked_and_writes_no_alert_on_a_bad_record() {
        let dir = short_dir::ShortDir::new();
        let path = dir.path().join("token");
        make(&path, false).expect("pair");
        let server = Server::open(&Files::beside(&path)).expect("config");
        let mut wire = Wire {
            server: server.clone(),
            input: &[22, 3, 3, 0, 0],
            reads: 0,
            writes: 0,
        };
        assert!(server.read(&mut wire, &mut [0]).is_err());
        assert_eq!((wire.reads, wire.writes), (5, 0));
    }
}
