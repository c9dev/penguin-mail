//! NTLMv2 sign-in for an HTTP connection (MS-NLMP). Three messages: the
//! client's Negotiate, the server's Challenge, and the client's
//! Authenticate with the NTLMv2 answer, a MIC and, over TLS, a channel
//! binding. HTTP never signs or seals, so no KEY_EXCH is asked for and the
//! exported session key is the session base key.
//!
//! Nothing here logs. `Credentials` hides the password from `Debug`.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use md4::{Digest as _, Md4};
use md5::Md5;
use sha2::{Sha256, Sha384, Sha512};

use crate::EwsError;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

const UNICODE: u32 = 0x1;
const REQUEST_TARGET: u32 = 0x4;
const NTLM: u32 = 0x200;
const ALWAYS_SIGN: u32 = 0x8000;
const EXTENDED_SESSIONSECURITY: u32 = 0x8_0000;
const TARGET_INFO: u32 = 0x80_0000;
const VERSION: u32 = 0x200_0000;
const BITS_128: u32 = 0x2000_0000;
const BITS_56: u32 = 0x8000_0000;
const OFFERED: u32 = UNICODE
    | REQUEST_TARGET
    | NTLM
    | ALWAYS_SIGN
    | EXTENDED_SESSIONSECURITY
    | TARGET_INFO
    | VERSION
    | BITS_128
    | BITS_56;

const AV_EOL: u16 = 0;
const AV_FLAGS: u16 = 6;
const AV_TIMESTAMP: u16 = 7;
const AV_TARGET_NAME: u16 = 9;
const AV_CHANNEL_BINDINGS: u16 = 10;
/// `MsvAvFlags` bit: the Authenticate message carries a MIC.
const AV_FLAG_MIC: u32 = 0x2;

/// Windows 10 build 19041, NTLM revision 15: what the Version field says.
const VERSION_FIELD: [u8; 8] = [10, 0, 0x61, 0x4a, 0, 0, 0, 15];

type HmacMd5 = Hmac<Md5>;

#[derive(Clone)]
pub struct Credentials {
    pub user_name: String,
    pub password: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("user_name", &self.user_name)
            .field("password", &"<hidden>")
            .finish()
    }
}

impl Credentials {
    /// The domain and user a sign-in names. `DOMAIN\user` splits at the
    /// backslash. A `user@domain` form and a bare name give an empty domain
    /// and keep the whole text as the user, as Windows sends a UPN.
    pub fn split(&self) -> (String, String) {
        match self.user_name.split_once('\\') {
            Some((domain, user)) => (domain.to_owned(), user.to_owned()),
            None => (String::new(), self.user_name.clone()),
        }
    }
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub(crate) fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    // HMAC accepts a key of any length.
    let mut mac = HmacMd5::new_from_slice(key).expect("HMAC takes any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// NTOWFv2: HMAC-MD5 keyed by MD4 of the UTF-16LE password, over the
/// upper-cased user and the domain.
pub(crate) fn ntowf_v2(password: &str, user: &str, domain: &str) -> [u8; 16] {
    let nt_hash: [u8; 16] = Md4::digest(utf16le(password)).into();
    hmac_md5(&nt_hash, &[&utf16le(&(user.to_uppercase() + domain))])
}

/// The type 1 message.
pub fn negotiate_message() -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&OFFERED.to_le_bytes());
    // Domain and workstation: empty, with their offset at the end.
    for _ in 0..2 {
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&40u32.to_le_bytes());
    }
    out.extend_from_slice(&VERSION_FIELD);
    out
}

#[derive(Debug, Clone)]
pub struct Challenge {
    pub server_challenge: [u8; 8],
    pub target_info: Vec<u8>,
    pub flags: u32,
    /// The message as received, which the MIC covers.
    pub raw: Vec<u8>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

pub fn parse_challenge(bytes: &[u8]) -> Result<Challenge, EwsError> {
    let bad = |why: &str| EwsError::BadAnswer(format!("NTLM challenge: {why}"));
    if bytes.len() < 32 || &bytes[..8] != SIGNATURE || u32_at(bytes, 8) != Some(2) {
        return Err(bad("not a type 2 message"));
    }
    let flags = u32_at(bytes, 20).ok_or_else(|| bad("short"))?;
    if flags & UNICODE == 0 {
        return Err(bad("the server does not speak Unicode"));
    }
    let server_challenge: [u8; 8] = bytes[24..32].try_into().expect("slice of 8");
    let target_info = if flags & TARGET_INFO != 0 {
        let len = usize::from(u16_at(bytes, 40).ok_or_else(|| bad("short"))?);
        let at = u32_at(bytes, 44).ok_or_else(|| bad("short"))? as usize;
        bytes
            .get(at..at.checked_add(len).ok_or_else(|| bad("bad offset"))?)
            .ok_or_else(|| bad("target info outside the message"))?
            .to_vec()
    } else {
        Vec::new()
    };
    Ok(Challenge {
        server_challenge,
        target_info,
        flags,
        raw: bytes.to_vec(),
    })
}

/// The target info as (id, value) pairs, up to the end marker.
fn av_pairs(info: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut pairs = Vec::new();
    let mut at = 0;
    while let (Some(id), Some(len)) = (u16_at(info, at), u16_at(info, at + 2)) {
        let end = at + 4 + usize::from(len);
        let Some(value) = info.get(at + 4..end) else {
            break;
        };
        if id == AV_EOL {
            break;
        }
        pairs.push((id, value.to_vec()));
        at = end;
    }
    pairs
}

fn av_bytes(pairs: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, value) in pairs {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(value.len() as u16).to_le_bytes());
        out.extend_from_slice(value);
    }
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

/// NTProofStr, the `temp` blob and the session base key (MS-NLMP 3.3.2).
pub(crate) fn v2_response(
    ntowf: &[u8; 16],
    server_challenge: &[u8; 8],
    client_challenge: [u8; 8],
    time: u64,
    server_name: &[u8],
) -> ([u8; 16], Vec<u8>, [u8; 16]) {
    let mut temp = vec![1, 1, 0, 0, 0, 0, 0, 0];
    temp.extend_from_slice(&time.to_le_bytes());
    temp.extend_from_slice(&client_challenge);
    temp.extend_from_slice(&[0; 4]);
    temp.extend_from_slice(server_name);
    temp.extend_from_slice(&[0; 4]);
    let proof = hmac_md5(ntowf, &[server_challenge, &temp]);
    let base_key = hmac_md5(ntowf, &[&proof]);
    (proof, temp, base_key)
}

/// The Authenticate message (type 3) for a challenge. `negotiate` is the
/// type 1 message that was sent. `channel` is the channel binding hash over
/// TLS, and `spn` the service name such as `HTTP/mail.example.com`.
pub fn authenticate_message(
    creds: &Credentials,
    challenge: &Challenge,
    negotiate: &[u8],
    channel: Option<&[u8; 16]>,
    spn: &str,
    client_challenge: [u8; 8],
    timestamp: u64,
) -> Vec<u8> {
    let (domain, user) = creds.split();
    let ntowf = ntowf_v2(&creds.password, &user, &domain);

    let mut pairs = av_pairs(&challenge.target_info);
    let server_time = pairs
        .iter()
        .find(|(id, _)| *id == AV_TIMESTAMP)
        .and_then(|(_, v)| <[u8; 8]>::try_from(v.as_slice()).ok())
        .map(u64::from_le_bytes);
    let flags_at = pairs.iter().position(|(id, _)| *id == AV_FLAGS);
    match flags_at {
        Some(at) => {
            let old = u32::from_le_bytes(pairs[at].1.as_slice().try_into().unwrap_or([0; 4]));
            pairs[at].1 = (old | AV_FLAG_MIC).to_le_bytes().to_vec();
        }
        None => pairs.push((AV_FLAGS, AV_FLAG_MIC.to_le_bytes().to_vec())),
    }
    pairs.retain(|(id, _)| *id != AV_TARGET_NAME && *id != AV_CHANNEL_BINDINGS);
    pairs.push((AV_TARGET_NAME, utf16le(spn)));
    pairs.push((
        AV_CHANNEL_BINDINGS,
        channel.copied().unwrap_or([0; 16]).to_vec(),
    ));
    let server_name = av_bytes(&pairs);

    let (proof, temp, base_key) = v2_response(
        &ntowf,
        &challenge.server_challenge,
        client_challenge,
        server_time.unwrap_or(timestamp),
        &server_name,
    );
    let mut nt_response = proof.to_vec();
    nt_response.extend_from_slice(&temp);
    let lm_response = if server_time.is_some() {
        vec![0; 24]
    } else {
        let mut lm = hmac_md5(&ntowf, &[&challenge.server_challenge, &client_challenge]).to_vec();
        lm.extend_from_slice(&client_challenge);
        lm
    };

    // The fixed header is 88 bytes: through the Version at 64, the MIC at 72.
    let mut out = Vec::with_capacity(88 + nt_response.len() + 128);
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&3u32.to_le_bytes());
    let mut payload = Vec::new();
    let mut field = |out: &mut Vec<u8>, data: &[u8]| {
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&((88 + payload.len()) as u32).to_le_bytes());
        payload.extend_from_slice(data);
    };
    field(&mut out, &lm_response);
    field(&mut out, &nt_response);
    field(&mut out, &utf16le(&domain));
    field(&mut out, &utf16le(&user));
    field(&mut out, &[]); // workstation
    field(&mut out, &[]); // encrypted random session key: no KEY_EXCH
    out.extend_from_slice(&((challenge.flags & OFFERED) | VERSION).to_le_bytes());
    out.extend_from_slice(&VERSION_FIELD);
    out.extend_from_slice(&[0; 16]); // MIC, filled in below
    out.extend_from_slice(&payload);

    let mic = hmac_md5(&base_key, &[negotiate, &challenge.raw, &out]);
    out[72..88].copy_from_slice(&mic);
    out
}

/// The channel binding hash for a certificate (RFC 5929 section 4.1, and
/// the `gss_channel_bindings_struct` of MS-NLMP 2.2.2.1). The certificate
/// hash is SHA-256 unless the certificate's own signature uses SHA-384 or
/// SHA-512.
pub fn channel_binding(server_cert_der: &[u8]) -> [u8; 16] {
    use x509_parser::prelude::{FromDer, X509Certificate};
    let oid = X509Certificate::from_der(server_cert_der)
        .map(|(_, cert)| signature_hash_oid(&cert.signature_algorithm))
        .unwrap_or_default();
    let hash: Vec<u8> = match oid.as_str() {
        // RSA and ECDSA with SHA-384, and the SHA-384 OID itself (RSA-PSS)
        "1.2.840.113549.1.1.12" | "1.2.840.10045.4.3.3" | "2.16.840.1.101.3.4.2.2" => {
            Sha384::digest(server_cert_der).to_vec()
        }
        // RSA and ECDSA with SHA-512, and the SHA-512 OID itself (RSA-PSS)
        "1.2.840.113549.1.1.13" | "1.2.840.10045.4.3.4" | "2.16.840.1.101.3.4.2.3" => {
            Sha512::digest(server_cert_der).to_vec()
        }
        _ => Sha256::digest(server_cert_der).to_vec(),
    };
    channel_binding_struct(&hash)
}

/// The signature algorithm OID, except for RSA-PSS, which names its hash
/// in the parameters: then the hash OID.
fn signature_hash_oid(alg: &x509_parser::x509::AlgorithmIdentifier) -> String {
    use x509_parser::signature_algorithm::SignatureAlgorithm;
    match SignatureAlgorithm::try_from(alg) {
        Ok(SignatureAlgorithm::RSASSA_PSS(params)) => params.hash_algorithm_oid().to_id_string(),
        _ => alg.algorithm.to_id_string(),
    }
}

fn channel_binding_struct(cert_hash: &[u8]) -> [u8; 16] {
    let mut data = b"tls-server-end-point:".to_vec();
    data.extend_from_slice(cert_hash);
    let mut gss = vec![0; 16];
    gss.extend_from_slice(&(data.len() as u32).to_le_bytes());
    gss.extend_from_slice(&data);
    Md5::digest(gss).into()
}

/// The current time as a Windows FILETIME.
pub fn filetime_now() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (now.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(now.subsec_nanos()) / 100
}

#[cfg(test)]
mod tests;
