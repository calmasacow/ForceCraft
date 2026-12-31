//! Certificate revocation checking for TLS peers.
//!
//! ForceCraft supports a local certificate revocation list (CRL) file for
//! client certificates accepted by the server and for upstream certificates
//! trusted by the proxy and broker. OCSP is not implemented: there is no
//! responder request, no cached OCSP response and no claim of OCSP support.
//!
//! A configured CRL is an operator-supplied trust input. The loader validates
//! the list structure with `rustls-webpki`, requires a current `thisUpdate` and
//! `nextUpdate`, requires the CRL issuer to equal the peer certificate issuer,
//! and rejects a leaf whose serial number appears in the list. A positive
//! revocation match is never overridden.
//!
//! Malformed, missing or stale material fails closed by default. The optional
//! override exists for offline and disaster-recovery operation: it logs a
//! warning and permits the connection, but the check still rejects a serial
//! that the usable list marks revoked.

use std::collections::HashSet;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::client::danger::{ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::DistinguishedName;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// Environment variable naming the CRL used for client-certificate checks.
pub const CLIENT_CRL_ENV: &str = "FORCECRAFT_TLS_CLIENT_CRL";
/// Environment variable enabling the optional/offline client-certificate mode.
pub const CLIENT_CRL_OPTIONAL_ENV: &str = "FORCECRAFT_TLS_CLIENT_CRL_OPTIONAL";
/// Environment variable naming the CRL used for proxy/broker upstream peers.
pub const UPSTREAM_CRL_ENV: &str = "FORCECRAFT_SSL_CRL";
/// Environment variable enabling the optional/offline upstream mode.
pub const UPSTREAM_CRL_OPTIONAL_ENV: &str = "FORCECRAFT_SSL_CRL_OPTIONAL";

const RELOAD_INTERVAL: Duration = Duration::from_secs(5);
const CLOCK_SKEW_SECS: u64 = 300;

#[derive(Clone, Debug)]
struct ParsedCrl {
    issuer: Vec<u8>,
    this_update: u64,
    next_update: u64,
    revoked: HashSet<Vec<u8>>,
}

#[derive(Debug)]
struct CrlInner {
    current: Option<ParsedCrl>,
    modified: Option<SystemTime>,
    len: u64,
    checked: Instant,
    last_error: Option<String>,
}

/// A cached, reloadable certificate revocation list.
#[derive(Debug)]
pub struct CrlStore {
    path: PathBuf,
    optional: bool,
    inner: Mutex<CrlInner>,
    warned: Mutex<Option<String>>,
}

impl CrlStore {
    /// Load a CRL file. With `optional` false an absent, empty, malformed or
    /// stale file is an error. With `optional` true that condition is logged
    /// and connections are allowed until a usable list is available.
    pub fn load(path: impl Into<PathBuf>, optional: bool) -> Result<Arc<Self>, String> {
        let path = path.into();
        let now = now_seconds();
        let (current, modified, len, last_error) = match std::fs::metadata(&path) {
            Ok(meta) => match parse_crl_file(&path) {
                Ok(crl) => {
                    if let Some(reason) = freshness_error(&crl, now) {
                        let message = format!("CRL {} is unusable: {reason}", path.display());
                        if optional {
                            eprintln!(
                                "forcecraft: warning: {message}; the optional/offline override is \
                                 active, so peers are allowed until a fresh CRL is available"
                            );
                        } else {
                            return Err(message);
                        }
                    }
                    (Some(crl), meta.modified().ok(), meta.len(), None)
                }
                Err(error) => {
                    let reason = format!("CRL {} is unusable: {error}", path.display());
                    if optional {
                        eprintln!(
                            "forcecraft: warning: {reason}; the optional/offline override is active, \
                             so peers are allowed until a valid CRL is available"
                        );
                        (None, meta.modified().ok(), meta.len(), Some(reason))
                    } else {
                        return Err(reason);
                    }
                }
            },
            Err(error) => {
                let reason = format!("cannot read CRL {}: {error}", path.display());
                if optional {
                    eprintln!(
                        "forcecraft: warning: {reason}; the optional/offline override is active, \
                         so peers are allowed until a valid CRL is available"
                    );
                    (None, None, 0, Some(reason))
                } else {
                    return Err(reason);
                }
            }
        };
        Ok(Arc::new(Self {
            path,
            optional,
            inner: Mutex::new(CrlInner {
                current,
                modified,
                len,
                checked: Instant::now(),
                last_error,
            }),
            warned: Mutex::new(None),
        }))
    }

    /// The configured path, for diagnostics and tests.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Check a DER leaf certificate against the current list.
    pub fn check(&self, leaf_der: &[u8]) -> Result<(), String> {
        self.check_at(leaf_der, now_seconds())
    }

    /// Check at a caller-supplied Unix time. Exposed for deterministic tests.
    pub fn check_at(&self, leaf_der: &[u8], now: u64) -> Result<(), String> {
        let crl = {
            let mut inner = self.lock_inner();
            self.reload_locked(&mut inner);
            match inner.current.clone() {
                Some(crl) => crl,
                None => {
                    let reason = inner
                        .last_error
                        .clone()
                        .unwrap_or_else(|| format!("no CRL is loaded from {}", self.path.display()));
                    drop(inner);
                    return self.policy_failure(reason);
                }
            }
        };

        let (serial, issuer) = certificate_identity(leaf_der)
            .map_err(|error| format!("cannot read the peer certificate: {error}"))?;
        if crl.issuer != issuer {
            return self.policy_failure(format!(
                "the CRL issuer does not match the peer certificate issuer ({})",
                self.path.display()
            ));
        }
        // A positive revocation match wins over the optional override and over
        // list freshness: a stale list can still name a serial that must not be
        // accepted.
        if crl.revoked.contains(&serial) {
            return Err(format!(
                "certificate serial {} is revoked by {}",
                hex_bytes(&serial),
                self.path.display()
            ));
        }
        if let Some(reason) = freshness_error(&crl, now) {
            return self.policy_failure(reason);
        }
        Ok(())
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, CrlInner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        }
    }

    fn reload_locked(&self, inner: &mut CrlInner) {
        if inner.checked.elapsed() < RELOAD_INTERVAL {
            return;
        }
        inner.checked = Instant::now();
        let Ok(meta) = std::fs::metadata(&self.path) else {
            // A transient stat failure is not a reason to discard a list that
            // is still fresh. Once it expires the normal freshness check fails
            // closed. A deleted configured file therefore cannot silently
            // disable revocation checks.
            return;
        };
        let modified = meta.modified().ok();
        if modified == inner.modified && meta.len() == inner.len {
            return;
        }
        match parse_crl_file(&self.path) {
            Ok(crl) => {
                inner.current = Some(crl);
                inner.modified = modified;
                inner.len = meta.len();
                inner.last_error = None;
                self.clear_warning();
            }
            Err(error) => {
                // Keep the last good list: a partially written replacement
                // must not silently turn revocation checking off.
                eprintln!(
                    "forcecraft: cannot reload CRL {}: {error}; keeping the previous list",
                    self.path.display()
                );
                inner.last_error = Some(format!(
                    "CRL {} cannot be reloaded: {error}",
                    self.path.display()
                ));
                inner.modified = modified;
                inner.len = meta.len();
            }
        }
    }

    fn policy_failure(&self, reason: String) -> Result<(), String> {
        if self.optional {
            self.warn_once(&format!(
                "TLS revocation check skipped: {reason}. The optional/offline override is active; \
                 a serial listed by a usable CRL is still rejected"
            ));
            Ok(())
        } else {
            Err(format!("TLS revocation check failed: {reason}"))
        }
    }

    fn warn_once(&self, message: &str) {
        let mut warned = match self.warned.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        if warned.as_deref() != Some(message) {
            eprintln!("forcecraft: warning: {message}");
            *warned = Some(message.to_string());
        }
    }

    fn clear_warning(&self) {
        if let Ok(mut warned) = self.warned.lock() {
            *warned = None;
        }
    }
}

/// Load the client-certificate CRL named by the server environment, if any.
pub fn client_crl_from_env() -> Result<Option<Arc<CrlStore>>, String> {
    let path = std::env::var(CLIENT_CRL_ENV)
        .ok()
        .filter(|value| !value.is_empty());
    let optional = env_flag(CLIENT_CRL_OPTIONAL_ENV);
    load_client_crl(path.as_deref(), optional)
}

fn load_client_crl(path: Option<&str>, optional: bool) -> Result<Option<Arc<CrlStore>>, String> {
    match path {
        Some(path) => {
            let store = CrlStore::load(path, optional)?;
            if optional {
                eprintln!(
                    "forcecraft: warning: {CLIENT_CRL_OPTIONAL_ENV} is set; an absent, stale or \
                     unusable client-certificate CRL is logged and allowed. A serial listed by a \
                     usable CRL is still rejected."
                );
            }
            eprintln!("forcecraft: client-certificate revocation list loaded from {path}");
            Ok(Some(store))
        }
        None => {
            if optional {
                eprintln!(
                    "forcecraft: warning: {CLIENT_CRL_OPTIONAL_ENV} is set but {CLIENT_CRL_ENV} \
                     is empty; client-certificate revocation checking is not configured"
                );
            }
            Ok(None)
        }
    }
}

/// Load an upstream CRL for the proxy/broker, or `None` when no path is set.
pub fn load_upstream_crl(
    path: Option<&str>,
    optional: bool,
) -> Result<Option<Arc<CrlStore>>, String> {
    match path {
        Some(path) => {
            let store = CrlStore::load(path, optional)?;
            if optional {
                eprintln!(
                    "forcecraft: warning: {UPSTREAM_CRL_OPTIONAL_ENV} is set; an absent, stale or \
                     unusable upstream CRL is logged and allowed. A serial listed by a usable CRL \
                     is still rejected."
                );
            }
            eprintln!("forcecraft: upstream revocation list loaded from {path}");
            Ok(Some(store))
        }
        None => {
            if optional {
                eprintln!(
                    "forcecraft: warning: {UPSTREAM_CRL_OPTIONAL_ENV} is set but {UPSTREAM_CRL_ENV} \
                     is empty; upstream revocation checking is not configured"
                );
            }
            Ok(None)
        }
    }
}

/// True when an environment flag is set to an affirmative value.
pub fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// Wrap a rustls client-certificate verifier with the CRL check. The inner
/// verifier still performs chain, name and usage validation; revocation is an
/// additional requirement, never a replacement.
pub fn wrap_client_verifier(
    inner: Arc<dyn ClientCertVerifier>,
    crl: Arc<CrlStore>,
) -> Arc<dyn ClientCertVerifier> {
    Arc::new(CrlClientVerifier { inner, crl })
}

#[derive(Debug)]
struct CrlClientVerifier {
    inner: Arc<dyn ClientCertVerifier>,
    crl: Arc<CrlStore>,
}

impl ClientCertVerifier for CrlClientVerifier {
    fn offer_client_auth(&self) -> bool {
        self.inner.offer_client_auth()
    }

    fn client_auth_mandatory(&self) -> bool {
        self.inner.client_auth_mandatory()
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.inner.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let verified = self
            .inner
            .verify_client_cert(end_entity, intermediates, now)?;
        self.crl
            .check(end_entity.as_ref())
            .map_err(crl_error)?;
        Ok(verified)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }

    fn requires_raw_public_keys(&self) -> bool {
        self.inner.requires_raw_public_keys()
    }
}

/// An upstream verifier that keeps the existing CA/pin behaviour and adds an
/// optional CRL requirement after the chain or pin has been accepted.
#[derive(Debug)]
pub struct CrlServerVerifier {
    inner: Arc<dyn ServerCertVerifier>,
    crl: Arc<CrlStore>,
}

impl CrlServerVerifier {
    pub fn new(inner: Arc<dyn ServerCertVerifier>, crl: Arc<CrlStore>) -> Self {
        Self { inner, crl }
    }
}

impl ServerCertVerifier for CrlServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let verified = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        )?;
        self.crl
            .check(end_entity.as_ref())
            .map_err(crl_error)?;
        Ok(verified)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn crl_error(reason: String) -> rustls::Error {
    let inner: Arc<dyn std::error::Error + Send + Sync> = Arc::new(CrlRejection(reason));
    rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(inner)))
}

#[derive(Debug)]
struct CrlRejection(String);

impl std::fmt::Display for CrlRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for CrlRejection {}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn freshness_error(crl: &ParsedCrl, now: u64) -> Option<String> {
    if now >= crl.next_update {
        return Some(format!(
            "the CRL expired at {} (nextUpdate; install a fresh file)",
            crl.next_update
        ));
    }
    if now.saturating_add(CLOCK_SKEW_SECS) < crl.this_update {
        return Some(format!(
            "the CRL is not valid yet (thisUpdate {}; check the clock or the file)",
            crl.this_update
        ));
    }
    None
}

fn parse_crl_file(path: &Path) -> Result<ParsedCrl, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let der = if bytes.starts_with(b"-----BEGIN") {
        let mut reader = BufReader::new(bytes.as_slice());
        let mut lists = rustls_pemfile::crls(&mut reader);
        match lists.next() {
            Some(Ok(list)) => list.to_vec(),
            Some(Err(error)) => return Err(format!("invalid CRL PEM: {error}")),
            None => return Err("no CRL found in the PEM file".to_string()),
        }
    } else {
        bytes
    };
    parse_crl_der(&der)
}

fn parse_crl_der(der: &[u8]) -> Result<ParsedCrl, String> {
    let list = webpki::BorrowedCertRevocationList::from_der(der)
        .map_err(|error| format!("invalid CRL: {error}"))?;
    let (issuer, this_update, next_update) = crl_metadata(der)?;
    let mut revoked = HashSet::new();
    for entry in &list {
        let entry = entry.map_err(|error| format!("invalid CRL entry: {error}"))?;
        revoked.insert(entry.serial_number.to_vec());
    }
    Ok(ParsedCrl {
        issuer,
        this_update,
        next_update,
        revoked,
    })
}

/// Return `(serial, issuer)` from a DER certificate. Both values are the DER
/// contents used by the CRL comparison, without the enclosing tag and length.
fn certificate_identity(cert: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut outer = DerReader::new(cert);
    let (tag, certificate) = outer.read()?;
    if tag != 0x30 {
        return Err("certificate is not a DER sequence".to_string());
    }
    let mut certificate = DerReader::new(certificate);
    let (tag, tbs) = certificate.read()?;
    if tag != 0x30 {
        return Err("certificate body is not a DER sequence".to_string());
    }
    let mut tbs = DerReader::new(tbs);
    let (first_tag, first) = tbs.read()?;
    let (serial_tag, serial) = if first_tag == 0xa0 {
        tbs.read()?
    } else {
        (first_tag, first)
    };
    if serial_tag != 0x02 {
        return Err("certificate serial is not a DER integer".to_string());
    }
    let (signature_tag, _) = tbs.read()?;
    if signature_tag != 0x30 {
        return Err("certificate signature algorithm is not a DER sequence".to_string());
    }
    let (issuer_tag, issuer) = tbs.read()?;
    if issuer_tag != 0x30 {
        return Err("certificate issuer is not a DER sequence".to_string());
    }
    Ok((serial.to_vec(), issuer.to_vec()))
}

fn crl_metadata(crl: &[u8]) -> Result<(Vec<u8>, u64, u64), String> {
    let mut outer = DerReader::new(crl);
    let (tag, certificate_list) = outer.read()?;
    if tag != 0x30 {
        return Err("CRL is not a DER sequence".to_string());
    }
    let mut certificate_list = DerReader::new(certificate_list);
    let (tag, tbs) = certificate_list.read()?;
    if tag != 0x30 {
        return Err("CRL body is not a DER sequence".to_string());
    }
    let mut tbs = DerReader::new(tbs);
    let (first_tag, _) = tbs.read()?;
    if first_tag == 0x02 {
        let (signature_tag, _) = tbs.read()?;
        if signature_tag != 0x30 {
            return Err("CRL signature algorithm is not a DER sequence".to_string());
        }
    } else if first_tag != 0x30 {
        return Err("CRL signature algorithm is not a DER sequence".to_string());
    }
    let (issuer_tag, issuer) = tbs.read()?;
    if issuer_tag != 0x30 {
        return Err("CRL issuer is not a DER sequence".to_string());
    }
    let (this_tag, this) = tbs.read()?;
    let this_update = parse_asn1_time(this_tag, this)?;
    let (next_tag, next) = tbs.read()?;
    let next_update = parse_asn1_time(next_tag, next)?;
    Ok((issuer.to_vec(), this_update, next_update))
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Result<u64, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "time is not ASCII".to_string())?;
    let (year, month, day, hour, minute, second, zone_index) = match tag {
        0x17 => {
            if text.len() < 11 {
                return Err("UTCTime is too short".to_string());
            }
            let year = two_digits(text.as_bytes(), 0)? as i64;
            let year = if year >= 50 { 1900 + year } else { 2000 + year };
            let month = two_digits(text.as_bytes(), 2)?;
            let day = two_digits(text.as_bytes(), 4)?;
            let hour = two_digits(text.as_bytes(), 6)?;
            let minute = two_digits(text.as_bytes(), 8)?;
            let mut index = 10;
            let second = if text.as_bytes().get(index).is_some_and(u8::is_ascii_digit)
                && text.as_bytes().get(index + 1).is_some_and(u8::is_ascii_digit)
            {
                let value = two_digits(text.as_bytes(), index)?;
                index += 2;
                value
            } else {
                0
            };
            (year, month, day, hour, minute, second, index)
        }
        0x18 => {
            if text.len() < 10 {
                return Err("GeneralizedTime is too short".to_string());
            }
            let year = four_digits(text.as_bytes(), 0)? as i64;
            let month = two_digits(text.as_bytes(), 4)?;
            let day = two_digits(text.as_bytes(), 6)?;
            let hour = two_digits(text.as_bytes(), 8)?;
            let mut index = 10;
            let minute = if text.as_bytes().get(index).is_some_and(u8::is_ascii_digit) {
                let value = two_digits(text.as_bytes(), index)?;
                index += 2;
                value
            } else {
                0
            };
            let second = if text.as_bytes().get(index).is_some_and(u8::is_ascii_digit) {
                let value = two_digits(text.as_bytes(), index)?;
                index += 2;
                value
            } else {
                0
            };
            if text.as_bytes().get(index) == Some(&b'.') {
                index += 1;
                while text.as_bytes().get(index).is_some_and(u8::is_ascii_digit) {
                    index += 1;
                }
            }
            (year, month, day, hour, minute, second, index)
        }
        _ => return Err("unsupported ASN.1 time tag".to_string()),
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return Err("ASN.1 time field is out of range".to_string());
    }
    let zone = &text.as_bytes()[zone_index..];
    let offset = match zone {
        b"Z" => 0i64,
        [sign @ (b'+' | b'-'), hour_a, hour_b, minute_a, minute_b] => {
            let zone_hour = two_digits(&[*hour_a, *hour_b], 0)? as i64;
            let zone_minute = two_digits(&[*minute_a, *minute_b], 0)? as i64;
            let value = zone_hour * 3600 + zone_minute * 60;
            if *sign == b'-' {
                -value
            } else {
                value
            }
        }
        _ => return Err("ASN.1 time has no supported timezone".to_string()),
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour as i64 * 3_600 + minute as i64 * 60 + second as i64
        - offset;
    if seconds < 0 {
        return Err("ASN.1 time is before the Unix epoch".to_string());
    }
    Ok(seconds as u64)
}

fn two_digits(bytes: &[u8], index: usize) -> Result<u32, String> {
    if index + 2 > bytes.len()
        || !bytes[index].is_ascii_digit()
        || !bytes[index + 1].is_ascii_digit()
    {
        return Err("ASN.1 time has a malformed digit field".to_string());
    }
    Ok(((bytes[index] - b'0') as u32) * 10 + (bytes[index + 1] - b'0') as u32)
}

fn four_digits(bytes: &[u8], index: usize) -> Result<u32, String> {
    Ok(two_digits(bytes, index)? * 100 + two_digits(bytes, index + 2)?)
}

pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 {
        month as i64 - 3
    } else {
        month as i64 + 9
    };
    let day_of_year = (153 * month_prime + 2) / 5 + day as i64 - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn hex_bytes(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

struct DerReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> DerReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn read(&mut self) -> Result<(u8, &'a [u8]), String> {
        if self.position >= self.data.len() {
            return Err("truncated DER tag".to_string());
        }
        let tag = self.data[self.position];
        self.position += 1;
        if self.position >= self.data.len() {
            return Err("truncated DER length".to_string());
        }
        let first = self.data[self.position];
        self.position += 1;
        let length = if first & 0x80 == 0 {
            first as usize
        } else {
            let count = (first & 0x7f) as usize;
            if count == 0 || count > 4 {
                return Err("unsupported DER length".to_string());
            }
            if self.position + count > self.data.len() {
                return Err("truncated DER length".to_string());
            }
            let mut length = 0usize;
            for _ in 0..count {
                length = (length << 8) | self.data[self.position] as usize;
                self.position += 1;
            }
            length
        };
        if self.position + length > self.data.len() {
            return Err("truncated DER value".to_string());
        }
        let value = &self.data[self.position..self.position + length];
        self.position += length;
        Ok((tag, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestPki {
        dir: PathBuf,
        name: String,
    }

    impl Drop for TestPki {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl TestPki {
        fn new(name: &str) -> Option<Self> {
            if !openssl_available() {
                eprintln!(
                    "skipping {name}: openssl is not available; CRL generation needs a local \
                     OpenSSL command-line tool"
                );
                return None;
            }
            let dir = std::env::temp_dir().join(format!(
                "forcecraft-crl-{}-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed),
                name
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create CRL test directory");
            let pki = Self {
                dir,
                name: name.to_string(),
            };
            pki.init().unwrap_or_else(|error| {
                panic!("{name}: local CA setup failed: {error}");
            });
            Some(pki)
        }

        fn init(&self) -> Result<(), String> {
            fs::create_dir_all(self.dir.join("newcerts"))
                .map_err(|error| format!("create newcerts: {error}"))?;
            fs::write(self.dir.join("index.txt"), b"")
                .map_err(|error| format!("write index: {error}"))?;
            fs::write(self.dir.join("serial"), b"1000\n")
                .map_err(|error| format!("write serial: {error}"))?;
            fs::write(self.dir.join("crlnumber"), b"1000\n")
                .map_err(|error| format!("write crlnumber: {error}"))?;
            fs::write(self.dir.join("ca.cnf"), self.ca_config())
                .map_err(|error| format!("write CA config: {error}"))?;
            self.run(
                "openssl",
                &[
                    "req",
                    "-x509",
                    "-newkey",
                    "rsa:2048",
                    "-nodes",
                    "-keyout",
                    "ca.key",
                    "-out",
                    "ca.pem",
                    "-days",
                    "2",
                    "-subj",
                    &format!("/CN=ForceCraft CRL Test CA {}", self.name),
                ],
            )
        }

        fn ca_config(&self) -> String {
            let dir = self.dir.display();
            format!(
                "[ ca ]\n\
                 default_ca = CA_default\n\
                 \n\
                 [ CA_default ]\n\
                 dir = {dir}\n\
                 database = {dir}/index.txt\n\
                 new_certs_dir = {dir}/newcerts\n\
                 certificate = {dir}/ca.pem\n\
                 private_key = {dir}/ca.key\n\
                 serial = {dir}/serial\n\
                 crlnumber = {dir}/crlnumber\n\
                 default_md = sha256\n\
                 default_days = 2\n\
                 default_crl_days = 2\n\
                 policy = policy_any\n\
                 unique_subject = no\n\
                 \n\
                 [ policy_any ]\n\
                 commonName = supplied\n"
            )
        }

        fn issue_leaf(&self, name: &str) -> Vec<u8> {
            self.run(
                "openssl",
                &[
                    "req",
                    "-newkey",
                    "rsa:2048",
                    "-nodes",
                    "-keyout",
                    &format!("{name}.key"),
                    "-out",
                    &format!("{name}.csr"),
                    "-subj",
                    &format!("/CN={name}"),
                ],
            )
            .unwrap_or_else(|error| panic!("{name}: leaf request failed: {error}"));
            self.run(
                "openssl",
                &[
                    "ca",
                    "-batch",
                    "-config",
                    "ca.cnf",
                    "-in",
                    &format!("{name}.csr"),
                    "-out",
                    &format!("{name}.pem"),
                    "-notext",
                ],
            )
            .unwrap_or_else(|error| panic!("{name}: leaf signing failed: {error}"));
            self.run(
                "openssl",
                &[
                    "x509",
                    "-in",
                    &format!("{name}.pem"),
                    "-outform",
                    "DER",
                    "-out",
                    &format!("{name}.der"),
                ],
            )
            .unwrap_or_else(|error| panic!("{name}: leaf DER conversion failed: {error}"));
            fs::read(self.dir.join(format!("{name}.der"))).expect("read leaf DER")
        }

        fn revoke(&self, name: &str) {
            self.run(
                "openssl",
                &[
                    "ca",
                    "-batch",
                    "-config",
                    "ca.cnf",
                    "-revoke",
                    &format!("{name}.pem"),
                ],
            )
            .unwrap_or_else(|error| panic!("{name}: revocation failed: {error}"));
        }

        fn crl(&self, name: &str, stale: bool) -> PathBuf {
            let path = format!("{name}.crl.pem");
            let mut args = vec![
                "ca".to_string(),
                "-batch".to_string(),
                "-config".to_string(),
                "ca.cnf".to_string(),
                "-gencrl".to_string(),
                "-out".to_string(),
                path.clone(),
            ];
            if stale {
                args.extend([
                    "-crl_lastupdate".to_string(),
                    "20200101000000Z".to_string(),
                    "-crl_nextupdate".to_string(),
                    "20200102000000Z".to_string(),
                ]);
            }
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            self.run("openssl", &refs)
                .unwrap_or_else(|error| panic!("{name}: CRL generation failed: {error}"));
            self.dir.join(path)
        }

        fn run(&self, program: &str, args: &[&str]) -> Result<(), String> {
            let output = Command::new(program)
                .args(args)
                .current_dir(&self.dir)
                .output()
                .map_err(|error| format!("run {program}: {error}"))?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "{program} {} failed with {}: {}",
                    args.join(" "),
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ))
            }
        }
    }

    fn read_pem_cert(path: &Path) -> CertificateDer<'static> {
        let bytes = fs::read(path).expect("read PEM certificate");
        let mut reader = BufReader::new(bytes.as_slice());
        let cert = rustls_pemfile::certs(&mut reader)
            .next()
            .expect("certificate in PEM file")
            .expect("parse PEM certificate");
        cert
    }

    fn openssl_available() -> bool {
        Command::new("openssl")
            .arg("version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn revoked_leaf_is_rejected_and_good_leaf_is_accepted() {
        let Some(pki) = TestPki::new("revoked") else {
            return;
        };
        let revoked = pki.issue_leaf("revoked-leaf");
        let good = pki.issue_leaf("good-leaf");
        pki.revoke("revoked-leaf");
        let crl = pki.crl("current", false);
        let store = CrlStore::load(&crl, false).expect("load current CRL");

        let error = store.check(&revoked).expect_err("revoked leaf must fail");
        assert!(error.contains("revoked"), "unexpected error: {error}");
        store.check(&good).expect("good leaf must pass");
    }

    #[test]
    fn client_verifier_wrapper_rejects_revoked_leaf() {
        let Some(pki) = TestPki::new("verifier") else {
            return;
        };
        let revoked = pki.issue_leaf("verifier-revoked");
        let good = pki.issue_leaf("verifier-good");
        pki.revoke("verifier-revoked");
        let crl = pki.crl("verifier", false);
        let store = CrlStore::load(&crl, false).expect("load verifier CRL");

        let ca = read_pem_cert(&pki.dir.join("ca.pem"));
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca).expect("add test CA");
        let inner = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .expect("build client verifier");
        let verifier = wrap_client_verifier(inner, store);

        let now = rustls::pki_types::UnixTime::now();
        let revoked_der = CertificateDer::from(revoked);
        let error = verifier
            .verify_client_cert(&revoked_der, &[], now)
            .expect_err("wrapper must reject a revoked client certificate");
        assert!(
            format!("{error}").contains("revoked") || format!("{error:?}").contains("revoked"),
            "unexpected error: {error}"
        );
        let good_der = CertificateDer::from(good);
        verifier
            .verify_client_cert(&good_der, &[], now)
            .expect("wrapper must accept a good client certificate");
    }

    #[test]
    fn crl_from_another_issuer_fails_closed() {
        let Some(first) = TestPki::new("issuer-a") else {
            return;
        };
        let Some(second) = TestPki::new("issuer-b") else {
            return;
        };
        let leaf = second.issue_leaf("other-issuer-leaf");
        let crl = first.crl("issuer", false);
        let store = CrlStore::load(&crl, false).expect("load CRL from the first CA");
        let error = store
            .check(&leaf)
            .expect_err("a CRL from another issuer must not authorise this leaf");
        assert!(error.contains("issuer"), "unexpected error: {error}");

        let optional = CrlStore::load(&crl, true).expect("load other-issuer CRL in optional mode");
        optional
            .check(&leaf)
            .expect("optional mode permits an unlisted peer from another issuer");
    }

    #[test]
    fn stale_crl_fails_closed_and_optional_mode_is_explicit() {
        let Some(pki) = TestPki::new("stale") else {
            return;
        };
        let leaf = pki.issue_leaf("stale-leaf");
        let fresh = pki.crl("fresh", false);
        let stale = pki.crl("stale", true);

        let error = CrlStore::load(&stale, false).expect_err("stale CRL must fail closed at load");
        assert!(
            error.contains("expired") || error.contains("nextUpdate"),
            "unexpected error: {error}"
        );

        let optional = CrlStore::load(&stale, true).expect("load stale CRL in optional mode");
        optional
            .check_at(&leaf, now_seconds())
            .expect("optional mode permits a stale list");

        // A list that was fresh at load still fails closed once it expires, so a
        // long-running server cannot keep using it indefinitely.
        let store = CrlStore::load(&fresh, false).expect("load fresh CRL");
        let error = store
            .check_at(&leaf, now_seconds() + 10 * 365 * 86_400)
            .expect_err("a list that has since expired must fail closed");
        assert!(
            error.contains("expired") || error.contains("nextUpdate"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn optional_mode_still_rejects_a_listed_serial() {
        let Some(pki) = TestPki::new("optional-revoked") else {
            return;
        };
        let leaf = pki.issue_leaf("listed-leaf");
        pki.revoke("listed-leaf");
        let crl = pki.crl("optional", false);
        let store = CrlStore::load(&crl, true).expect("load CRL in optional mode");
        let error = store
            .check(&leaf)
            .expect_err("a listed serial must fail even in optional mode");
        assert!(error.contains("revoked"), "unexpected error: {error}");
    }

    #[test]
    fn malformed_crl_fails_closed_and_optional_mode_is_explicit() {
        let dir = std::env::temp_dir().join(format!(
            "forcecraft-crl-malformed-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create malformed CRL directory");
        let path = dir.join("bad.pem");
        fs::write(&path, b"this is not a certificate revocation list\n").expect("write bad CRL");

        let error = CrlStore::load(&path, false).expect_err("malformed CRL must fail closed");
        assert!(
            error.contains("unusable") || error.contains("invalid") || error.contains("no CRL"),
            "unexpected error: {error}"
        );
        CrlStore::load(&path, true).expect("optional mode accepts a malformed list with a warning");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_crl_fails_closed_and_optional_mode_is_explicit() {
        let path = std::env::temp_dir().join(format!(
            "forcecraft-crl-missing-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_file(&path);
        let error = CrlStore::load(&path, false).expect_err("missing CRL must fail closed");
        assert!(error.contains("cannot read"), "unexpected error: {error}");
        CrlStore::load(&path, true).expect("optional mode accepts a missing list with a warning");
    }

    #[test]
    fn asn1_time_parser_accepts_utc_and_generalized_forms() {
        assert_eq!(parse_asn1_time(0x17, b"240101000000Z").unwrap(), 1_704_067_200);
        assert_eq!(
            parse_asn1_time(0x18, b"20240101000000Z").unwrap(),
            1_704_067_200
        );
        assert_eq!(
            parse_asn1_time(0x17, b"240101010000+0100").unwrap(),
            1_704_067_200
        );
    }
}
