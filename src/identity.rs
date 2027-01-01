//! DER certificates and PKCS#8 keys. Never derive Debug or Serialize on this type.
// AeroP/1 uses the same ring provider as Quinn's rustls-ring backend.
#![allow(deprecated)]
use anyhow::Result;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose as Usage, IsCa, Issuer,
    KeyPair,
};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use std::{fs, path::Path, sync::Arc};
#[derive(Clone)]
pub struct Identity {
    pub ca: Vec<u8>,
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}
impl Identity {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref();
        Ok(Self {
            ca: crate::device::bounded(p.join("ca.der"), 65536)?,
            cert: crate::device::bounded(p.join("cert.der"), 65536)?,
            key: crate::device::bounded(p.join("secret.key"), 16384)?,
        })
    }
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let p = path.as_ref();
        let dir = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(p)?;
        fs::write(p.join("ca.der"), &self.ca)?;
        fs::write(p.join("cert.der"), &self.cert)?;
        fs::write(p.join("secret.key"), &self.key)?;
        Ok(())
    }
    fn roots(&self) -> Result<RootCertStore> {
        let mut r = RootCertStore::empty();
        r.add(CertificateDer::from(self.ca.clone()))?;
        Ok(r)
    }
    fn creds(self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (
            vec![self.cert.into()],
            PrivatePkcs8KeyDer::from(self.key).into(),
        )
    }
    pub fn server(self) -> Result<quinn::ServerConfig> {
        self.server_alpn(b"aerop/1")
    }
    pub(crate) fn server_alpn(self, alpn: &[u8]) -> Result<quinn::ServerConfig> {
        let v = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(self.roots()?),
            Arc::new(rustls::crypto::ring::default_provider()),
        )
        .build()?;
        let (c, k) = self.creds();
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(v)
        .with_single_cert(c, k)?;
        tls.alpn_protocols = vec![alpn.to_vec()];
        tls.max_early_data_size = 0;
        Ok(quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(tls)?,
        )))
    }
    pub fn client(self) -> Result<quinn::ClientConfig> {
        self.client_alpn(b"aerop/1")
    }
    pub(crate) fn client_alpn(self, alpn: &[u8]) -> Result<quinn::ClientConfig> {
        let roots = self.roots()?;
        let (c, k) = self.creds();
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_client_auth_cert(c, k)?;
        tls.alpn_protocols = vec![alpn.to_vec()];
        tls.enable_early_data = false;
        Ok(quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(tls)?,
        )))
    }
}
/// Disposable local test CA. Only its public certificate is retained.
pub fn pair(name: &str) -> Result<(Identity, Identity)> {
    let mut p = CertificateParams::new(Vec::new())?;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.distinguished_name
        .push(DnType::CommonName, "AeroP local test CA");
    let key = KeyPair::generate()?;
    let ca = p.self_signed(&key)?.der().to_vec();
    let issuer = Issuer::new(p, key);
    let issue = |name: &str, usage| -> Result<Identity> {
        let mut p = CertificateParams::new(vec![name.to_owned()])?;
        p.distinguished_name.push(DnType::CommonName, name);
        p.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
        p.extended_key_usages = vec![usage];
        let k = KeyPair::generate()?;
        Ok(Identity {
            cert: p.signed_by(&k, &issuer)?.der().to_vec(),
            key: k.serialize_der(),
            ca: ca.clone(),
        })
    };
    Ok((
        issue(name, Usage::ServerAuth)?,
        issue("client.local", Usage::ClientAuth)?,
    ))
}
