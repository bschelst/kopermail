// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The self signed certificate of the gateway. kopermail pins its sha-256, so no CA and
//! no host name is needed; a new certificate means a new fingerprint in kopermail.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

use crate::config::Paths;

/// Make the certificate and key when there are none. True when they were made now.
pub fn ensure_cert(paths: &Paths, extra_names: &[String]) -> Result<bool> {
    if paths.cert().is_file() && paths.key().is_file() {
        return Ok(false);
    }
    let mut names = vec!["kopermail-gateway".to_owned(), "localhost".to_owned()];
    names.extend(extra_names.iter().cloned());
    let certified =
        rcgen::generate_simple_self_signed(names).context("cannot make the certificate")?;
    // the key first: a cert without its key is useless, a key without cert is made again
    crate::files::write_private(&paths.key(), certified.key_pair.serialize_pem().as_bytes())?;
    crate::files::write_private(&paths.cert(), certified.cert.pem().as_bytes())?;
    Ok(true)
}

fn load_cert(path: &Path) -> Result<CertificateDer<'static>> {
    CertificateDer::from_pem_file(path)
        .with_context(|| format!("cannot read the certificate {}", path.display()))
}

/// "AB:CD:..." to paste in kopermail.
pub fn fingerprint(paths: &Paths) -> Result<String> {
    let cert = load_cert(&paths.cert())?;
    Ok(session::remote::fingerprint(cert.as_ref()))
}

/// The text for connection.txt: what goes in Settings > Gateway in kopermail.
pub fn details_text(listen: &str, fingerprint: &str) -> String {
    let mut text = format!(
        "In kopermail, Settings > Gateway:\n\n  Address:      {listen}\n  Fingerprint:  {fingerprint}\n  User, password: as made with `kopermail-gateway user add`\n"
    );
    if listen.starts_with("127.") || listen.starts_with("[::1]") || listen.starts_with("localhost")
    {
        text.push_str(
            "\nNote: this address only works on this machine. For kopermail on a other one,\nset `listen` in gateway.toml to the ip of this machine (the host-only one of a vm).\n",
        );
    }
    text
}

/// Write connection.txt, the tray shows it; Ok(path).
pub fn write_details(paths: &Paths, listen: &str) -> Result<std::path::PathBuf> {
    let text = details_text(listen, &fingerprint(paths)?);
    let path = paths.details();
    crate::files::write_private(&path, text.as_bytes())?;
    Ok(path)
}

pub fn server_config(paths: &Paths) -> Result<Arc<ServerConfig>> {
    let cert = load_cert(&paths.cert())?;
    let key = PrivateKeyDer::from_pem_file(paths.key())
        .with_context(|| format!("cannot read the key {}", paths.key().display()))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("certificate and key do not match")?;
    Ok(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_once_then_kept() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        assert!(ensure_cert(&paths, &["192.168.122.10".into()]).unwrap());
        let fp = fingerprint(&paths).unwrap();
        assert!(!ensure_cert(&paths, &[]).unwrap());
        assert_eq!(fingerprint(&paths).unwrap(), fp);
        server_config(&paths).unwrap();
        assert!(session::remote::parse_fingerprint(&fp).is_some());
    }
}
