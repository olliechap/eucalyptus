//! Package signatures: ed25519 over a `.mpak`'s header, tables and Merkle root.
//!
//! The signed message is a domain tag, the blake3 hash of everything before the data blocks
//! (the header with [`FLAG_SIGNED`] set and its signature field zeroed, the tables, the path
//! table and the padding), and the header's Merkle root over the blocks. The root covers the
//! data and the hash covers the rest, so changing any byte of the file breaks either the
//! signature or the root. The header is hashed as it was read: its reserved bytes past the last
//! known field ([`crate::package::HEADER_FIELDS_END`] to [`HEADER_SIZE`]), zero in every package
//! this build writes, are kept and signed (IO-23), so a field a later build adds there is signed
//! too. Every honest package hashes the same message as before IO-23.
//!
//! Keys belong to packaging (`euc_package`): it implements [`PackageSigner`] for its signing
//! key, so secret key files are read in one place. This crate only verifies.

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use euc_asset_db::ContentHash;

use crate::package::{PackageHeader, PackageReader, VerifyMode, FLAG_SIGNED, HEADER_SIZE};
use crate::IoError;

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
}

/// The message a package's signature covers. The header is the one the reader parsed, reserved
/// bytes included, re-serialised byte for byte; it is never read again from the file.
fn message(reader: &PackageReader) -> Result<Vec<u8>, IoError> {
    let mut header = reader.header().clone();
    header.flags |= FLAG_SIGNED;
    header.signature = Vec::new();
    let mut prefix = header.to_bytes();
    prefix.extend(reader.bytes_at(HEADER_SIZE, header.data_off - HEADER_SIZE)?);
    let mut out = SIGNATURE_DOMAIN.to_vec();
    out.extend(ContentHash::of(&prefix).0);
    out.extend(header.merkle_root);
    Ok(out)
}

/// Signs the package at `path` in place: checks every block and the Merkle root first, then
/// writes the signature and [`FLAG_SIGNED`] into its header. Signing again replaces the
/// signature. The header is written back as it was read, with only the flag and the signature
/// changed, so reserved bytes and flags this build does not know are kept (IO-23).
pub fn sign_package(path: &Path, key: &SigningKeyRef) -> Result<(), IoError> {
    let reader = PackageReader::open(path, VerifyMode::Never)?;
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

/// Checks a package's signature with `key`. An unsigned package is refused.
pub fn verify_package_signature(reader: &PackageReader, key: &VerifyingKey) -> Result<(), IoError> {
    let bad = |why: &str| IoError::Package(format!("{}: {why}", reader.name()));
    if reader.header().flags & FLAG_SIGNED == 0 {
        return Err(bad("the package is not signed"));
    }
    let signature: [u8; 64] = reader
        .header()
        .signature
        .as_slice()
        .try_into()
        .map_err(|_| bad("the signature field is short"))?;
    let verifying = ed25519_dalek::VerifyingKey::from_bytes(key.as_bytes())
        .map_err(|_| bad("the trusted key does not read"))?;
    verifying
        .verify_strict(
            &message(reader)?,
            &ed25519_dalek::Signature::from_bytes(&signature),
        )
        .map_err(|_| bad("the signature does not match this key and package"))
}
