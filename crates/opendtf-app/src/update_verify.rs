//! Update signatures: every OpenDTF release since 1.4 carries
//! `SHA256SUMS.txt` (the SHA-256 of each file) and `SHA256SUMS.txt.sig`, a
//! [minisign] signature over it made in CI with the project's Ed25519 key.
//! The app embeds the public key (`update-key.pub`) and installs an update
//! only after
//!
//! 1. the signature verifies with that key (prehashed Ed25519 only; legacy
//!    signatures are refused), and its trusted comment names exactly the
//!    release being installed (so a list signed for another release can't
//!    be passed off as this one's), then
//! 2. the downloaded file's SHA-256 equals its line in the signed list.
//!
//! The key is the OpenDTF release signing key (Ed25519, key ID
//! E997351CAA947066). A build whose `update-key.pub` doesn't hold a key
//! (the placeholder it had before the key was made) gets `None` from
//! [`embedded_key`] and never downloads or installs: it only says that a
//! newer release is out.
//!
//! [minisign]: https://jedisct1.github.io/minisign/

use std::io::Read;
use std::path::Path;

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};

/// The project's update signing public key (minisign format).
pub const KEY_FILE: &str = include_str!("../update-key.pub");

/// The signed checksum list's file name on a release.
pub const SUMS_NAME: &str = "SHA256SUMS.txt";
/// Its signature's file name.
pub const SIG_NAME: &str = "SHA256SUMS.txt.sig";

/// The longest checksum list and signature read (they are a few KB).
pub const MAX_SUMS: u64 = 64 << 10;
pub const MAX_SIG: u64 = 4 << 10;

/// Why an update was refused. Every one means "couldn't be verified": the
/// file is deleted and nothing is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    /// No public key in this build.
    NoKey,
    /// The signature is missing, empty or not a minisign signature.
    NoSignature,
    /// Signed by another key.
    WrongKey,
    /// The signature doesn't match the list (tampered, truncated or made
    /// for another file).
    BadSignature,
    /// Signed for another release (its trusted comment).
    WrongRelease,
    /// The signed list doesn't read as `sha256sum` output.
    BadList,
    /// The file isn't in the signed list.
    NotListed(String),
    /// The file's SHA-256 differs from the signed list's.
    Mismatch(String),
    /// The file couldn't be read.
    Unreadable(String),
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Rejected::NoKey => write!(f, "this build has no update signing key"),
            Rejected::NoSignature => write!(f, "the release has no valid signature"),
            Rejected::WrongKey => write!(f, "the release was signed with an unknown key"),
            Rejected::BadSignature => write!(f, "the checksum list's signature doesn't match"),
            Rejected::WrongRelease => write!(f, "the signature is for a different release"),
            Rejected::BadList => write!(f, "the signed checksum list doesn't read"),
            Rejected::NotListed(n) => write!(f, "{n} isn't in the signed checksum list"),
            Rejected::Mismatch(n) => write!(f, "{n}'s checksum doesn't match the signed list"),
            Rejected::Unreadable(e) => write!(f, "couldn't read the download ({e})"),
        }
    }
}

/// A public key file's key, or `None` for anything that isn't one (the
/// placeholder).
pub fn parse_key(text: &str) -> Option<PublicKey> {
    PublicKey::decode(text.trim()).ok()
}

/// The embedded key; `None` if `update-key.pub` holds none, and automatic
/// installs are then impossible.
pub fn embedded_key() -> Option<PublicKey> {
    parse_key(KEY_FILE)
}

/// The trusted comment CI signs with: binds the list to one release tag.
pub fn trusted_comment(tag: &str) -> String {
    format!("opendtf-release {tag} {SUMS_NAME}")
}

/// The signed list: file name → SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sums(Vec<(String, [u8; 32])>);

impl Sums {
    pub fn get(&self, name: &str) -> Option<&[u8; 32]> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, h)| h)
    }

    #[cfg(test)]
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(n, _)| n.as_str())
    }
}

/// `sha256sum` output: `<64 hex>  <name>` (or ` *<name>`) per line. Any
/// line that doesn't read, or a name twice, refuses the whole list.
pub fn parse_sums(text: &str) -> Result<Sums, Rejected> {
    let mut out: Vec<(String, [u8; 32])> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let (hex, rest) = line.split_at_checked(64).ok_or(Rejected::BadList)?;
        let name = rest
            .strip_prefix("  ")
            .or_else(|| rest.strip_prefix(" *"))
            .ok_or(Rejected::BadList)?;
        if name.is_empty() || name.contains(['/', '\\']) || out.iter().any(|(n, _)| n == name) {
            return Err(Rejected::BadList);
        }
        out.push((name.to_string(), from_hex(hex).ok_or(Rejected::BadList)?));
    }
    if out.is_empty() {
        return Err(Rejected::BadList);
    }
    Ok(Sums(out))
}

fn from_hex(s: &str) -> Option<[u8; 32]> {
    let b = s.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        let d = |c: u8| (c as char).to_digit(16);
        *o = (d(b[2 * i])? * 16 + d(b[2 * i + 1])?) as u8;
    }
    Some(out)
}

pub fn to_hex(h: &[u8; 32]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// Check `sig` over `sums` with `key`, for release `tag`, and read the
/// list. Nothing in the list is trusted before this passes.
pub fn verify_sums(
    sums: &[u8],
    sig: &[u8],
    key: Option<&PublicKey>,
    tag: &str,
) -> Result<Sums, Rejected> {
    let key = key.ok_or(Rejected::NoKey)?;
    let sig = std::str::from_utf8(sig).map_err(|_| Rejected::NoSignature)?;
    let sig = Signature::decode(sig.trim()).map_err(|_| Rejected::NoSignature)?;
    key.verify(sums, &sig, false).map_err(|e| match e {
        minisign_verify::Error::UnexpectedKeyId => Rejected::WrongKey,
        _ => Rejected::BadSignature,
    })?;
    if sig.trusted_comment() != trusted_comment(tag) {
        return Err(Rejected::WrongRelease);
    }
    let text = std::str::from_utf8(sums).map_err(|_| Rejected::BadList)?;
    parse_sums(text)
}

/// A file's SHA-256.
pub fn sha256_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// The downloaded `path` is release file `name` as signed.
pub fn check_file(path: &Path, name: &str, sums: &Sums) -> Result<(), Rejected> {
    let want = sums
        .get(name)
        .ok_or_else(|| Rejected::NotListed(name.into()))?;
    let got = sha256_file(path).map_err(|e| Rejected::Unreadable(e.to_string()))?;
    if &got == want {
        Ok(())
    } else {
        Err(Rejected::Mismatch(name.into()))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A throwaway signing key (made fresh for each test run, never saved).
    pub struct TestKey {
        pub pair: minisign::KeyPair,
    }

    impl TestKey {
        pub fn new() -> Self {
            Self {
                pair: minisign::KeyPair::generate_unencrypted_keypair().unwrap(),
            }
        }

        /// The public key file, as `update-key.pub` would hold it.
        pub fn public_file(&self) -> String {
            self.pair.pk.to_box().unwrap().to_string()
        }

        pub fn public(&self) -> PublicKey {
            parse_key(&self.public_file()).expect("a real key reads")
        }

        /// `minisign -S -t "<trusted>"` over `data`.
        pub fn sign_with(&self, data: &[u8], trusted: &str) -> Vec<u8> {
            minisign::sign(
                Some(&self.pair.pk),
                &self.pair.sk,
                std::io::Cursor::new(data),
                Some(trusted),
                Some("signature from the OpenDTF test key"),
            )
            .unwrap()
            .to_string()
            .into_bytes()
        }

        /// As CI signs a release's list.
        pub fn sign(&self, data: &[u8], tag: &str) -> Vec<u8> {
            self.sign_with(data, &trusted_comment(tag))
        }
    }

    pub fn sha256(data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }

    /// `sha256sum` output for these files.
    pub fn sums_for(files: &[(&str, &[u8])]) -> String {
        files
            .iter()
            .map(|(n, d)| format!("{}  {n}\n", to_hex(&sha256(d))))
            .collect()
    }

    const TAG: &str = "v1.4.1";
    const ASSET: &str = "OpenDTF-1.4.1-macos-universal.zip";

    fn temp(tag: &str) -> std::path::PathBuf {
        crate::project::tests::temp_dir(tag)
    }

    /// What `update-key.pub` held before the release key was made.
    const PLACEHOLDER_KEY_FILE: &str = "untrusted comment: OpenDTF update signing key: \
        PLACEHOLDER, not installed yet (see docs/RELEASING.md)\n\
        PLACEHOLDER-REPLACE-WITH-THE-MINISIGN-PUBLIC-KEY-LINE\n";

    /// The release key's ID, as `minisign` prints it.
    const RELEASE_KEY_ID: &str = "E997351CAA947066";

    #[test]
    fn the_placeholder_key_is_no_key_and_refuses_everything() {
        let none = parse_key(PLACEHOLDER_KEY_FILE);
        assert!(none.is_none());
        let k = TestKey::new();
        let sums = sums_for(&[(ASSET, b"app")]);
        let sig = k.sign(sums.as_bytes(), TAG);
        assert_eq!(
            verify_sums(sums.as_bytes(), &sig, none.as_ref(), TAG),
            Err(Rejected::NoKey)
        );
        for junk in ["", "untrusted comment: x\nnot base64!", "RWQ"] {
            assert!(parse_key(junk).is_none(), "{junk:?}");
        }
    }

    #[test]
    fn the_embedded_key_is_the_release_ed25519_key() {
        use base64::Engine;
        assert!(!KEY_FILE.contains("PLACEHOLDER"));
        assert!(embedded_key().is_some(), "update-key.pub reads");
        let mut lines = KEY_FILE.lines();
        assert_eq!(
            lines.next(),
            Some(format!("untrusted comment: minisign public key {RELEASE_KEY_ID}").as_str())
        );
        let raw = base64::engine::general_purpose::STANDARD
            .decode(lines.next().unwrap().trim())
            .unwrap();
        assert_eq!(raw.len(), 42);
        assert_eq!(&raw[..2], b"Ed", "an Ed25519 key");
        // minisign prints the key ID's 8 bytes little-endian.
        let id: String = raw[2..10]
            .iter()
            .rev()
            .map(|b| format!("{b:02X}"))
            .collect();
        assert_eq!(id, RELEASE_KEY_ID);
        // A signature from another key is told apart by its key ID.
        let k = TestKey::new();
        let sums = sums_for(&[(ASSET, b"app")]);
        let sig = k.sign(sums.as_bytes(), TAG);
        assert_eq!(
            verify_sums(sums.as_bytes(), &sig, embedded_key().as_ref(), TAG),
            Err(Rejected::WrongKey)
        );
    }

    #[test]
    fn a_valid_signature_and_matching_file_are_accepted() {
        let k = TestKey::new();
        let asset = b"the new OpenDTF".to_vec();
        let sums = sums_for(&[(ASSET, &asset), ("install.ps1", b"ps")]);
        let sig = k.sign(sums.as_bytes(), TAG);
        let list = verify_sums(sums.as_bytes(), &sig, Some(&k.public()), TAG).unwrap();
        assert_eq!(list.names().collect::<Vec<_>>(), [ASSET, "install.ps1"]);
        let dir = temp("verify-ok");
        let p = dir.join(ASSET);
        std::fs::write(&p, &asset).unwrap();
        assert_eq!(check_file(&p, ASSET, &list), Ok(()));
    }

    #[test]
    fn every_tampering_is_rejected() {
        let k = TestKey::new();
        let other = TestKey::new();
        let asset = b"the new OpenDTF".to_vec();
        let sums = sums_for(&[(ASSET, &asset)]);
        let sig = k.sign(sums.as_bytes(), TAG);
        let key = k.public();
        let check = |s: &[u8], g: &[u8], key: &PublicKey, tag: &str| {
            verify_sums(s, g, Some(key), tag).map(|_| ())
        };
        // Tampered list: another checksum, one byte changed, a line added.
        let evil = sums_for(&[(ASSET, b"malware")]);
        assert_eq!(
            check(evil.as_bytes(), &sig, &key, TAG),
            Err(Rejected::BadSignature)
        );
        let mut flipped = sums.clone().into_bytes();
        flipped[3] ^= 1;
        assert_eq!(
            check(&flipped, &sig, &key, TAG),
            Err(Rejected::BadSignature)
        );
        let added = format!("{sums}{}", sums_for(&[("evil.exe", b"x")]));
        assert_eq!(
            check(added.as_bytes(), &sig, &key, TAG),
            Err(Rejected::BadSignature)
        );
        // Truncated list or signature.
        assert_eq!(
            check(&sums.as_bytes()[..sums.len() - 5], &sig, &key, TAG),
            Err(Rejected::BadSignature)
        );
        let half = &sig[..sig.len() / 2];
        assert!(check(sums.as_bytes(), half, &key, TAG).is_err());
        // Missing or garbage signature.
        assert_eq!(
            check(sums.as_bytes(), b"", &key, TAG),
            Err(Rejected::NoSignature)
        );
        assert_eq!(
            check(sums.as_bytes(), b"<html>Not Found</html>", &key, TAG),
            Err(Rejected::NoSignature)
        );
        // Signed by another key (the wrong key embedded, or a forger's).
        let forged = other.sign(sums.as_bytes(), TAG);
        assert_eq!(
            check(sums.as_bytes(), &forged, &key, TAG),
            Err(Rejected::WrongKey)
        );
        assert_eq!(
            check(sums.as_bytes(), &sig, &other.public(), TAG),
            Err(Rejected::WrongKey)
        );
        // A good signature over a different file.
        let other_file = k.sign(b"some other file", TAG);
        assert_eq!(
            check(sums.as_bytes(), &other_file, &key, TAG),
            Err(Rejected::BadSignature)
        );
        // Signed for another release (an older list replayed).
        let old = k.sign(sums.as_bytes(), "v1.4.0");
        assert_eq!(
            check(sums.as_bytes(), &old, &key, TAG),
            Err(Rejected::WrongRelease)
        );
        let plain = k.sign_with(sums.as_bytes(), "timestamp:1");
        assert_eq!(
            check(sums.as_bytes(), &plain, &key, TAG),
            Err(Rejected::WrongRelease)
        );
        // Tampered or truncated asset against the good list.
        let list = verify_sums(sums.as_bytes(), &sig, Some(&key), TAG).unwrap();
        let dir = temp("verify-bad");
        let p = dir.join(ASSET);
        let mut bad = asset.clone();
        bad[0] ^= 0x20;
        std::fs::write(&p, &bad).unwrap();
        assert_eq!(
            check_file(&p, ASSET, &list),
            Err(Rejected::Mismatch(ASSET.into()))
        );
        std::fs::write(&p, &asset[..asset.len() - 1]).unwrap();
        assert_eq!(
            check_file(&p, ASSET, &list),
            Err(Rejected::Mismatch(ASSET.into()))
        );
        // A file the list doesn't name, or one that's gone.
        assert_eq!(
            check_file(&p, "OpenDTF-9.9.9-x86_64.AppImage", &list),
            Err(Rejected::NotListed("OpenDTF-9.9.9-x86_64.AppImage".into()))
        );
        assert!(matches!(
            check_file(&dir.join("gone"), ASSET, &list),
            Err(Rejected::Unreadable(_))
        ));
    }

    /// CI signs what the app checks: the same file names and trusted
    /// comment, and a stable release can't be published unsigned.
    #[test]
    fn the_release_workflow_signs_what_the_app_verifies() {
        let wf = include_str!("../../../.github/workflows/pipeline.yml");
        assert!(wf.contains("secrets.OPENDTF_UPDATE_SIGNING_KEY"));
        assert!(wf.contains(&format!("-m dist/{SUMS_NAME} -x dist/{SIG_NAME}")));
        assert_eq!(
            trusted_comment("$TAG"),
            "opendtf-release $TAG SHA256SUMS.txt"
        );
        assert!(wf.contains(r#"comment="opendtf-release $TAG SHA256SUMS.txt""#));
        assert!(wf.contains("stable releases must be signed"));
        assert!(wf.contains("minisign -V -p \"$pub\""));
        // The list is made before the signature (it doesn't list itself).
        let sums = wf.find("sha256sum * > SHA256SUMS.txt").unwrap();
        let sign = wf.find("minisign -S").unwrap();
        let publish = wf.find("softprops/action-gh-release").unwrap();
        assert!(sums < sign && sign < publish);
    }

    #[test]
    fn checksum_lists_read_strictly() {
        let h = "a".repeat(64);
        let ok = parse_sums(&format!("{h}  a.zip\r\n{h} *b.exe\n\n")).unwrap();
        assert_eq!(ok.names().collect::<Vec<_>>(), ["a.zip", "b.exe"]);
        for bad in [
            String::new(),
            format!("{h} a.zip"),
            format!("{}  a.zip", "g".repeat(64)),
            format!("{h}  ../a.zip"),
            format!("{h}  a.zip\n{h}  a.zip"),
            "abc  a.zip".to_string(),
        ] {
            assert_eq!(parse_sums(&bad), Err(Rejected::BadList), "{bad:?}");
        }
    }
}
