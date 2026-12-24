//! Package signatures: ed25519 over a `.mpak`'s header, tables and Merkle root.
//!
//! The signed message is a domain tag, the blake3 hash of everything before the data blocks
//! (the header with [`FLAG_SIGNED`] set and its signature field zeroed, the tables, the path
//! table and the padding), and the header's Merkle root over the blocks. The root covers the
//! data and the hash covers the rest, so changing any byte of the file breaks either the
//! signature or the root. The header is hashed as it was read: its reserved bytes past the last
//! known field ([`crate::package::HEADER_FIELDS_END`] to [`crate::package::HEADER_SIZE`]), zero in every package
//! this build writes, are kept and signed (IO-23), so a field a later build adds there is signed
//! too. Every honest package hashes the same message as before IO-23.
//!
//! The reader takes that hash at open from the very bytes it parses (IO-25), so the check never
//! reads the file a second time. Every signed package carries the block hash table: signing
//! refuses one without it, and a verified mount then checks each block against its signed leaf
//! as it reads it instead of hashing the whole package at mount.
//!
//! Keys belong to packaging (`euc_package`): it implements [`PackageSigner`] for its signing
//! key, so secret key files are read in one place. This crate only verifies.

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::package::{PackageHeader, PackageReader, FLAG_BLOCK_LEAVES, FLAG_SIGNED};
use crate::{IoError, SignatureFault};

/// The domain tag at the start of every signed message.
pub const SIGNATURE_DOMAIN: &[u8] = b"euc.mpak signature v1";

/// Something that signs with an ed25519 key: packaging's signing key.
pub trait PackageSigner {
    /// The 32-byte ed25519 public key.
    fn public_key(&self) -> [u8; 32];
    /// The 64-byte ed25519 signature of `message`.
    fn sign(&self, message: &[u8]) -> [u8; 64];
}

/// The signing key [`sign_package`] takes.
pub type SigningKeyRef = dyn PackageSigner;

/// An ed25519 public key a mount trusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyingKey([u8; 32]);

impl VerifyingKey {
    /// Refuses bytes that are not a valid ed25519 point.
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, IoError> {
        ed25519_dalek::VerifyingKey::from_bytes(&bytes)
            .map_err(|_| IoError::Package("not an ed25519 public key".into()))?;
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The key's id: the first 16 hex digits of its blake3, as `euc_package`'s
    /// `PublicKey::key_id` gives. Every message names a key by it (IO-37).
    pub fn id(&self) -> String {
        euc_asset_db::ContentHash::of(&self.0).0[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// [`IoError::Untrusted`]: `package` is not one `key` vouches for.
pub(crate) fn untrusted(package: &str, key: &VerifyingKey, why: SignatureFault) -> IoError {
    IoError::Untrusted {
        package: package.to_string(),
        key: key.id(),
        why,
    }
}

/// The message a package's signature covers: the domain tag, the digest of the header and
/// tables the reader took at open from the bytes it parsed (IO-25), and the Merkle root. Nothing
/// is read from the package again here.
fn message(reader: &PackageReader) -> Result<Vec<u8>, IoError> {
    let prefix = reader
        .signed_prefix()
        .ok_or_else(|| IoError::Package(format!("{}: the package is not signed", reader.name())))?;
    let mut out = SIGNATURE_DOMAIN.to_vec();
    out.extend(prefix);
    out.extend(reader.header().merkle_root);
    Ok(out)
}

/// Signs the package at `path` in place: checks every block and the Merkle root first, then
/// writes the signature and [`FLAG_SIGNED`] into its header. Signing again replaces the
/// signature. The header is written back as it was read, with only the flag and the signature
/// changed, so reserved bytes and flags this build does not know are kept (IO-23).
pub fn sign_package(path: &Path, key: &SigningKeyRef) -> Result<(), IoError> {
    let reader = PackageReader::open_to_sign(path)?;
    // Every signed package carries its block hash table, so a verified mount checks each
    // block as it reads it (IO-25).
    if reader.header().flags & FLAG_BLOCK_LEAVES == 0 {
        return Err(IoError::Package(format!(
            "{}: the package has no block hash table, so it is not signed: re-cook it with block leaves",
            path.display()
        )));
    }
    let check = reader.verify_all()?;
    if !check.ok() {
        return Err(IoError::Package(format!(
            "{}: blocks do not match the Merkle root, so it is not signed",
            path.display()
        )));
    }
    let signature = key.sign(&message(&reader)?);
    let mut header: PackageHeader = reader.header().clone();
    drop(reader);
    header.flags |= FLAG_SIGNED;
    header.signature = signature.to_vec();
    let io = |err: std::io::Error| IoError::Read {
        path: path.display().to_string(),
        message: err.to_string(),
    };
    let mut file = OpenOptions::new().write(true).open(path).map_err(io)?;
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    file.write_all(&header.to_bytes()).map_err(io)?;
    file.sync_all().map_err(io)
}

/// Checks a package's signature with `key`: [`IoError::Untrusted`] when it is unsigned or does
/// not match. It does not look for the block hash table a verified mount also needs
/// ([`crate::Vfs::mount_verified`]).
pub fn verify_package_signature(reader: &PackageReader, key: &VerifyingKey) -> Result<(), IoError> {
    let refused = |why| untrusted(reader.name(), key, why);
    if reader.header().flags & FLAG_SIGNED == 0 {
        return Err(refused(SignatureFault::NotSigned));
    }
    let mismatch = || refused(SignatureFault::Mismatch);
    let signature: [u8; 64] = reader
        .header()
        .signature
        .as_slice()
        .try_into()
        .map_err(|_| mismatch())?;
    let verifying =
        ed25519_dalek::VerifyingKey::from_bytes(key.as_bytes()).map_err(|_| mismatch())?;
    verifying
        .verify_strict(
            &message(reader)?,
            &ed25519_dalek::Signature::from_bytes(&signature),
        )
        .map_err(|_| mismatch())
}
