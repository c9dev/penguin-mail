use super::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn creds(user_name: &str) -> Credentials {
    Credentials {
        user_name: user_name.into(),
        password: "secret".into(),
    }
}

/// MS-NLMP 4.2.4: user `User`, domain `Domain`, password `Password`.
#[test]
fn ntlmv2_matches_the_spec_vectors() {
    let ntowf = ntowf_v2("Password", "User", "Domain");
    assert_eq!(hex(&ntowf), "0c868a403bfd7a93a3001ef22ef02e3f");
    let name = av_bytes(&[(2, utf16le("Domain")), (1, utf16le("Server"))]);
    let (proof, _, base_key) = v2_response(
        &ntowf,
        &[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef],
        [0xaa; 8],
        0,
        &name,
    );
    assert_eq!(hex(&proof), "68cd0ab851e51c96aabc927bebef6a1c");
    assert_eq!(hex(&base_key), "8de40ccadbc14a82f15cb0ad0de95ca3");
}

#[test]
fn a_user_name_splits_into_domain_and_user() {
    assert_eq!(creds("MY\\test").split(), ("MY".into(), "test".into()));
    assert_eq!(
        creds("test@my.local").split(),
        (String::new(), "test@my.local".into())
    );
    assert_eq!(creds("test").split(), (String::new(), "test".into()));
}

#[test]
fn a_password_outside_ascii_hashes_as_utf16() {
    let password = "Pässwörd€";
    let nt_hash: [u8; 16] = Md4::digest(utf16le(password)).into();
    let want = hmac_md5(&nt_hash, &[&utf16le("TESTMY")]);
    assert_eq!(ntowf_v2(password, "test", "MY"), want);
}

#[test]
fn credentials_hide_the_password_in_debug() {
    let shown = format!("{:?}", creds("MY\\test"));
    assert!(shown.contains("<hidden>"));
    assert!(!shown.contains("secret"));
}

#[test]
fn channel_binding_hashes_the_certificate_with_its_signature_hash() {
    // rcgen 0.14.12 signs by default with P-384 and SHA-384, so ask for P-256.
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let der = rcgen::CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap()
        .der()
        .to_vec();
    // ECDSA over SHA-256, so the certificate hash is SHA-256.
    let mut app = b"tls-server-end-point:".to_vec();
    app.extend_from_slice(&Sha256::digest(&der));
    let mut gss = vec![0; 16];
    gss.extend_from_slice(&(app.len() as u32).to_le_bytes());
    gss.extend_from_slice(&app);
    assert_eq!(app.len(), 21 + 32);
    assert_eq!(channel_binding(&der), <[u8; 16]>::from(Md5::digest(gss)));
}

#[test]
fn an_unreadable_certificate_is_hashed_with_sha256() {
    assert_eq!(
        channel_binding(b"not a certificate"),
        channel_binding_struct(&Sha256::digest(b"not a certificate"))
    );
}

fn field_at(message: &[u8], at: usize) -> Vec<u8> {
    let len = usize::from(u16::from_le_bytes([message[at], message[at + 1]]));
    let off = u32::from_le_bytes(message[at + 4..at + 8].try_into().unwrap()) as usize;
    message[off..off + len].to_vec()
}

fn challenge_with(info: &[u8]) -> Vec<u8> {
    let mut m = b"NTLMSSP\0".to_vec();
    m.extend_from_slice(&2u32.to_le_bytes());
    m.extend_from_slice(&[0, 0, 0, 0, 56, 0, 0, 0]);
    m.extend_from_slice(&OFFERED.to_le_bytes());
    m.extend_from_slice(b"01234567");
    m.extend_from_slice(&[0; 8]);
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&56u32.to_le_bytes());
    m.extend_from_slice(&[0; 8]);
    m.extend_from_slice(info);
    m
}

#[test]
fn the_authenticate_message_carries_the_mic_flag_target_and_channel_binding() {
    let info = av_bytes(&[(2, utf16le("D")), (7, 5u64.to_le_bytes().to_vec())]);
    let challenge = parse_challenge(&challenge_with(&info)).unwrap();
    assert_eq!(challenge.server_challenge, *b"01234567");
    let channel = [7u8; 16];
    let message = authenticate_message(
        &creds("MY\\test"),
        &challenge,
        &negotiate_message(),
        Some(&channel),
        "HTTP/mail.example.com",
        [1; 8],
        99,
    );
    assert_eq!(&message[..12], b"NTLMSSP\0\x03\0\0\0");
    // The server sent a timestamp, so the LM response is empty.
    assert_eq!(field_at(&message, 12), vec![0; 24]);
    let nt = field_at(&message, 20);
    let pairs = av_pairs(&nt[44..]);
    let value = |id: u16| pairs.iter().find(|(i, _)| *i == id).map(|(_, v)| v.clone());
    assert_eq!(value(6), Some(2u32.to_le_bytes().to_vec()));
    assert_eq!(value(9), Some(utf16le("HTTP/mail.example.com")));
    assert_eq!(value(10), Some(channel.to_vec()));
    // The time in the answer is the server's, not ours.
    assert_eq!(&nt[24..32], &5u64.to_le_bytes());
}

#[test]
fn without_a_server_timestamp_the_lm_response_is_filled() {
    let challenge = parse_challenge(&challenge_with(&av_bytes(&[(2, utf16le("D"))]))).unwrap();
    let message = authenticate_message(
        &creds("test"),
        &challenge,
        &negotiate_message(),
        None,
        "HTTP/h",
        [1; 8],
        99,
    );
    let lm = field_at(&message, 12);
    assert_ne!(lm, vec![0; 24]);
    assert_eq!(&lm[16..], &[1; 8]);
}

#[test]
fn a_challenge_that_is_not_type_2_is_refused() {
    assert!(parse_challenge(b"short").is_err());
    assert!(parse_challenge(&negotiate_message()).is_err());
}

#[test]
fn an_rsa_pss_certificate_names_its_hash_in_the_parameters() {
    use x509_parser::prelude::FromDer;
    // rsassaPss with hashAlgorithm [0] { sha384 / sha256 }, hand-built DER.
    let pss = |hash_last: u8| {
        let mut der = vec![
            0x30, 0x1e, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a,
        ];
        der.extend_from_slice(&[0x30, 0x11, 0xa0, 0x0f, 0x30, 0x0d]);
        der.extend_from_slice(&[
            0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, hash_last,
        ]);
        der.extend_from_slice(&[0x05, 0x00]);
        der
    };
    let oid = |der: Vec<u8>| {
        let (_, alg) = x509_parser::x509::AlgorithmIdentifier::from_der(&der).unwrap();
        signature_hash_oid(&alg)
    };
    assert_eq!(oid(pss(0x02)), "2.16.840.1.101.3.4.2.2");
    assert_eq!(oid(pss(0x03)), "2.16.840.1.101.3.4.2.3");
    assert_eq!(oid(pss(0x01)), "2.16.840.1.101.3.4.2.1");
}
