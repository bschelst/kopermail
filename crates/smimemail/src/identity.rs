// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! My own S/MIME identity: the private key with its certificate (and the chain up),
//! read from a .p12/.pfx file. For keeping it goes to one PEM text (the app puts that
//! in the system keyring, never on disk).

use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rsa::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _};
use rsa::traits::PublicKeyParts as _;
use rsa::{RsaPrivateKey, RsaPublicKey};
use spki::DecodePublicKey as _;
use zeroize::Zeroizing;

use crate::cert;

/// a .p12 bigger than this is no key file
pub const MAX_P12_FILE: usize = 256 * 1024;
/// a broken file can loop in the parser (two certs that issue each other): we wait this long
const P12_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("wrong password (or a broken file)")]
    WrongPassword,
    #[error("{0}")]
    Bad(String),
}

/// My key and certificate. The key bytes are wiped when this goes.
#[derive(Clone)]
pub struct Identity {
    key: Zeroizing<Vec<u8>>,
    /// my certificate, DER
    pub cert: Vec<u8>,
    /// the certificates above it (intermediates, maybe the root), DER
    pub chain: Vec<Vec<u8>>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("cert", &cert::fingerprint(&self.cert))
            .field("chain", &self.chain.len())
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// From a PKCS#8 key and certificates (mine first). The key must belong to the cert.
    pub fn new(key_pkcs8: &[u8], cert_der: Vec<u8>, chain: Vec<Vec<u8>>) -> Result<Identity> {
        let id = Identity {
            key: Zeroizing::new(key_pkcs8.to_vec()),
            cert: cert_der,
            chain,
        };
        let private = id.rsa_key()?;
        let c = cert::parse(&id.cert)?;
        let spki = der::Encode::to_der(&c.tbs_certificate.subject_public_key_info)?;
        let public = RsaPublicKey::from_public_key_der(&spki)
            .context("the certificate has no RSA key (only RSA works for now)")?;
        if public.n() != private.n() || public.e() != private.e() {
            bail!("the key does not belong to the certificate");
        }
        Ok(id)
    }

    pub(crate) fn rsa_key(&self) -> Result<RsaPrivateKey> {
        RsaPrivateKey::from_pkcs8_der(&self.key).context("the private key is no RSA key (only RSA works for now)")
    }

    #[cfg(test)]
    pub(crate) fn key_der(&self) -> &[u8] {
        &self.key
    }

    pub fn info(&self) -> Result<cert::CertInfo> {
        cert::info(&self.cert)
    }

    /// The whole identity as PEM text: key, my cert, then the chain.
    pub fn to_secret(&self) -> Result<Zeroizing<String>> {
        let key = self.rsa_key()?;
        let pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .map_err(|e| anyhow::anyhow!("pem: {e}"))?;
        let mut out = Zeroizing::new(String::with_capacity(pem.len() + 4096));
        out.push_str(&pem);
        out.push_str(&cert::to_pem(&self.cert)?);
        for c in &self.chain {
            out.push_str(&cert::to_pem(c)?);
        }
        Ok(out)
    }

    /// Back from `to_secret`.
    pub fn from_secret(text: &str) -> Result<Identity> {
        let start = text.find("-----BEGIN PRIVATE KEY-----").context("no key in the kept identity")?;
        let end = text.find("-----END PRIVATE KEY-----").context("no key in the kept identity")?;
        let block = text
            .get(start..end + "-----END PRIVATE KEY-----".len())
            .context("a broken kept identity")?;
        let key = RsaPrivateKey::from_pkcs8_pem(block).context("a broken key in the kept identity")?;
        let key_der = key.to_pkcs8_der().map_err(|e| anyhow::anyhow!("pkcs8: {e}"))?;
        let mut certs = cert::read_certs(text.as_bytes())?;
        let mine = certs.remove(0);
        Identity::new(key_der.as_bytes(), mine, certs)
    }
}

/// Read a .p12/.pfx with its password. Wrong password gives `ImportError::WrongPassword`.
pub fn import_p12(data: &[u8], password: &str) -> Result<Identity, ImportError> {
    if data.len() > MAX_P12_FILE {
        return Err(ImportError::Bad("the file is too big for a key file".into()));
    }
    if data.first() != Some(&0x30) {
        return Err(ImportError::Bad("this is no .p12/.pfx file".into()));
    }
    let (tx, rx) = mpsc::channel();
    let (data, password) = (data.to_vec(), Zeroizing::new(password.to_owned()));
    // on its own thread: see P12_TIMEOUT
    std::thread::spawn(move || {
        let out = p12_keystore::KeyStore::from_pkcs12(&data, &password);
        let _ = tx.send(out);
    });
    let store = match rx.recv_timeout(P12_TIMEOUT) {
        Ok(Ok(s)) => s,
        Ok(Err(p12_keystore::error::Error::MacError(_))) => return Err(ImportError::WrongPassword),
        Ok(Err(e)) => {
            // a wrong password on a file without mac shows up as a padding or der error
            let t = e.to_string().to_ascii_lowercase();
            if t.contains("unpad") || t.contains("der") || t.contains("pkcs5") {
                return Err(ImportError::WrongPassword);
            }
            return Err(ImportError::Bad(format!("the file could not be read: {e}")));
        }
        Err(_) => return Err(ImportError::Bad("the file could not be read (it took too long)".into())),
    };
    let Some((_, chain)) = store.private_key_chain() else {
        return Err(ImportError::Bad("there is no private key in the file".into()));
    };
    let mut certs: Vec<Vec<u8>> = chain.chain().iter().map(|c| c.as_der().to_vec()).collect();
    if certs.is_empty() {
        return Err(ImportError::Bad("there is no certificate with the key".into()));
    }
    let mine = certs.remove(0);
    certs.truncate(8);
    Identity::new(chain.key(), mine, certs).map_err(|e| ImportError::Bad(format!("{e:#}")))
}
