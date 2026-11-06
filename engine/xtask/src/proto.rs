//! `xtask proto [--check]`: generates `euc_online`'s protobuf wire types from
//! `euc_online/proto/online/*.proto` (ONLN-01; reviews/p3b-crates-tran04-decision.md).
//!
//! `protox` compiles the protos in pure Rust and `prost-build` writes the Rust from the
//! descriptors (`compile_fds`), so no `protoc` and no build script. The output is formatted with
//! the workspace's rustfmt settings and checked in under `euc_online/src/wire/`. Each service
//! method becomes a path constant, so the client's gRPC paths come from the protos too.
//! Messages that hold a token, key, name, platform account, profile bytes or telemetry id get no
//! derived `Debug` ([`REDACTED`]); `euc_online::wire` writes redacting ones by hand (ONLN-02).
//!
//! The services' server traits come from the same descriptors through `tonic-prost-build`,
//! into `euc_online_svc/src/wire/online.rs`, with no client, no transport and every message
//! taken from `euc_online::wire` (`extern_path`), so the messages exist once (ONLN-02).
//!
//! `proto/online/fields.lock` lists every message field and enum value by number. A field
//! number is never reused: `--check` fails when a locked field is gone without its number
//! `reserved`, or when a number now names something else. Writing keeps reserved entries in
//! the lock and adds new ones. `--check` also fails when the generated Rust or the lock is not
//! what the protos give.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The crate whose protos this generates, from the workspace root.
pub const CRATE_DIR: &str = "crates/networking/euc_online";
/// The include root: `import "online/account.proto"` resolves under it.
const PROTO_DIR: &str = "proto";
/// The protos, in the include root.
const PROTO_SUBDIR: &str = "online";
/// The generated Rust, in the crate.
const WIRE_FILE: &str = "src/wire/online.rs";
/// The field lock, in the include root's `online` folder.
const LOCK_FILE: &str = "proto/online/fields.lock";
/// The services' crate and its generated server traits.
pub const SVC_CRATE_DIR: &str = "crates/networking/euc_online_svc";
const SVC_WIRE_FILE: &str = "src/wire/online.rs";

/// Wire messages whose derived `Debug` would print a secret or personal data. Each has a
/// hand-written `Debug` in `euc_online::wire`.
pub const REDACTED: &[&str] = &[
    ".euc.online.v1.LoginRequest",
    ".euc.online.v1.LoginResponse",
    ".euc.online.v1.PlatformLink",
    ".euc.online.v1.PlayerProfile",
    ".euc.online.v1.ProfileBytes",
    ".euc.online.v1.PutProfileBytesRequest",
    ".euc.online.v1.AccountExport",
    ".euc.online.v1.ConnectToken",
    ".euc.online.v1.PartyMember",
    ".euc.online.v1.PartyInvite",
    ".euc.online.v1.Presence",
    ".euc.online.v1.AccountPresence",
    ".euc.online.v1.BlockedAccount",
    ".euc.online.v1.SocialExport",
    ".euc.online.v1.SessionRecord",
];

/// What `run` did.
pub struct Outcome {
    pub files: usize,
    pub lock_entries: usize,
    /// Paths that changed (written) or differ (`--check`).
    pub changed: Vec<PathBuf>,
}

/// Generates the wire code and the lock for the workspace at `root`. With `check`, writes
/// nothing and lists what differs in `changed`.
pub fn run(root: &Path, check: bool) -> Result<Outcome, String> {
    let krate = root.join(CRATE_DIR);
    let include = krate.join(PROTO_DIR);
    let mut protos: Vec<String> = std::fs::read_dir(include.join(PROTO_SUBDIR))
        .map_err(|err| format!("{}: {err}", include.display()))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".proto"))
        .map(|name| format!("{PROTO_SUBDIR}/{name}"))
        .collect();
    protos.sort();
    if protos.is_empty() {
        return Err(format!("no .proto files in {}", include.display()));
    }
    let fds = protox::compile(&protos, [&include]).map_err(|err| format!("protox: {err:?}"))?;

    let current = lock_entries(&fds);
    let lock_path = krate.join(LOCK_FILE);
    let old_lock = std::fs::read_to_string(&lock_path).unwrap_or_default();
    let lock = merge_lock(&parse_lock(&old_lock)?, &current)?;

    let version = prost_build_version(root)?;
    let rust = generate(fds.clone(), &version)?;
    let services = generate_services(fds, &version)?;

    let mut changed = Vec::new();
    for (path, text) in [
        (krate.join(WIRE_FILE), rust),
        (root.join(SVC_CRATE_DIR).join(SVC_WIRE_FILE), services),
        (lock_path, lock.clone()),
    ] {
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        if old == text {
            continue;
        }
        if !check {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
            }
            std::fs::write(&path, text).map_err(|err| format!("{}: {err}", path.display()))?;
        }
        changed.push(path);
    }
    Ok(Outcome {
        files: protos.len(),
        lock_entries: lock.lines().filter(|l| !l.starts_with('#')).count(),
        changed,
    })
}

/// The Rust for every package in `fds`, with the header, formatted by rustfmt.
fn generate(fds: prost_types::FileDescriptorSet, version: &str) -> Result<String, String> {
    let out = std::env::temp_dir().join(format!("euc-xtask-proto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    let result = (|| {
        let mut config = prost_build::Config::new();
        config
            .out_dir(&out)
            .service_generator(Box::new(MethodPaths))
            .skip_debug(REDACTED.iter().copied())
            .protoc_executable("/nonexistent/protoc-is-not-used");
        config
            .compile_fds(fds)
            .map_err(|err| format!("prost-build: {err}"))?;
        read_out(&out)
    })();
    let _ = std::fs::remove_dir_all(&out);
    let body = result?;
    let text = format!(
        "// @generated by xtask proto (prost-build {}); do not edit.\n// Regenerate with `cargo run -p xtask -- proto`.\n\n{body}",
        version
    );
    rustfmt(&text)
}

/// The services' server traits, formatted by rustfmt: no client, no transport, and every
/// message from `euc_online::wire`.
fn generate_services(fds: prost_types::FileDescriptorSet, version: &str) -> Result<String, String> {
    let out = std::env::temp_dir().join(format!("euc-xtask-proto-svc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    let result = (|| {
        let mut config = prost_build::Config::new();
        config.protoc_executable("/nonexistent/protoc-is-not-used");
        tonic_prost_build::configure()
            .build_client(false)
            .build_transport(false)
            .build_server(true)
            .emit_rerun_if_changed(false)
            .extern_path(".euc.online.v1", "::euc_online::wire")
            // Undecodable requests are InvalidArgument, not tonic-prost's Internal (#296
            // review, N1).
            .codec_path("crate::codec::Codec")
            .out_dir(&out)
            .compile_fds_with_config(fds, config)
            .map_err(|err| format!("tonic-prost-build: {err}"))?;
        read_out(&out)
    })();
    let _ = std::fs::remove_dir_all(&out);
    let body = result?;
    let text = format!(
        "// @generated by xtask proto (tonic-prost-build, prost-build {}); do not edit.\n// Regenerate with `cargo run -p xtask -- proto`.\n\n{body}",
        version
    );
    rustfmt(&text)
}

/// Every file a generator wrote to `out`, in name order, concatenated.
fn read_out(out: &Path) -> Result<String, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(out)
        .map_err(|err| err.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let mut body = String::new();
    for file in files {
        body.push_str(&std::fs::read_to_string(&file).map_err(|err| err.to_string())?);
    }
    Ok(body)
}

/// The prost-build version `Cargo.lock` resolves, which is the one linked into this xtask.
fn prost_build_version(root: &Path) -> Result<String, String> {
    let lock = std::fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|err| format!("Cargo.lock: {err}"))?;
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == "name = \"prost-build\""
            && let Some(version) = lines
                .next()
                .and_then(|l| l.strip_prefix("version = \""))
                .and_then(|l| l.strip_suffix('"'))
        {
            return Ok(version.to_string());
        }
    }
    Err("Cargo.lock has no prost-build".into())
}

/// Formats `text` with the workspace's rustfmt settings.
fn rustfmt(text: &str) -> Result<String, String> {
    use std::io::Write;
    let config = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../rustfmt.toml");
    let mut child = std::process::Command::new("rustfmt")
        .args(["--edition", "2024", "--emit", "stdout", "--config-path"])
        .arg(&config)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| format!("rustfmt: {err}"))?;
    child
        .stdin
        .take()
        .ok_or("rustfmt: no stdin")?
        .write_all(text.as_bytes())
        .map_err(|err| format!("rustfmt: {err}"))?;
    let output = child
        .wait_with_output()
        .map_err(|err| format!("rustfmt: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "rustfmt failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| format!("rustfmt: {err}"))
}

/// Writes one module per service with a path constant per method, for example
/// `accounts::LOGIN = "/euc.online.v1.Accounts/Login"`, and whether it streams its response.
struct MethodPaths;

impl prost_build::ServiceGenerator for MethodPaths {
    fn generate(&mut self, service: prost_build::Service, buf: &mut String) {
        use std::fmt::Write;
        let module = snake(&service.name);
        let _ = writeln!(buf, "/// gRPC paths of the `{}` service.", service.name);
        let _ = writeln!(buf, "pub mod {module} {{");
        for method in &service.methods {
            let _ = writeln!(
                buf,
                "    /// `{}`{}.",
                method.proto_name,
                if method.server_streaming {
                    ", streaming its response"
                } else {
                    ""
                }
            );
            let _ = writeln!(
                buf,
                "    pub const {}: &str = \"/{}.{}/{}\";",
                snake(&method.proto_name).to_uppercase(),
                service.package,
                service.proto_name,
                method.proto_name
            );
        }
        let _ = writeln!(buf, "}}");
    }
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// One lock line: `(kind, full type name, number) -> description`, plus whether the number is
/// reserved now.
type LockKey = (String, String, i32);

struct Current {
    entries: BTreeMap<LockKey, String>,
    /// (kind, type) -> reserved numbers, or `None` when the type no longer exists.
    reserved: BTreeMap<(String, String), Vec<(i32, i32)>>,
}

fn lock_entries(fds: &prost_types::FileDescriptorSet) -> Current {
    let mut current = Current {
        entries: BTreeMap::new(),
        reserved: BTreeMap::new(),
    };
    for file in &fds.file {
        let package = file.package();
        for message in &file.message_type {
            lock_message(&mut current, package, message);
        }
        for en in &file.enum_type {
            lock_enum(&mut current, package, en);
        }
    }
    current
}

/// Locks a message's fields under its full name (`package.Outer.Inner`), then its nested
/// messages and enums the same way.
fn lock_message(current: &mut Current, scope: &str, message: &prost_types::DescriptorProto) {
    let name = format!("{scope}.{}", message.name());
    for field in &message.field {
        let ty = if field.type_name().is_empty() {
            field.r#type().as_str_name().to_string()
        } else {
            field.type_name().trim_start_matches('.').to_string()
        };
        let label = if field.label() == prost_types::field_descriptor_proto::Label::Repeated {
            "repeated "
        } else {
            ""
        };
        current.entries.insert(
            ("message".into(), name.clone(), field.number()),
            format!("{} {label}{ty}", field.name()),
        );
    }
    current.reserved.insert(
        ("message".into(), name.clone()),
        message
            .reserved_range
            .iter()
            // Message ranges are end-exclusive.
            .map(|r| (r.start(), r.end() - 1))
            .collect(),
    );
    for nested in &message.nested_type {
        // Map fields' entry types are generated, not written, and change with the map's types.
        if nested.options.as_ref().is_some_and(|o| o.map_entry()) {
            continue;
        }
        lock_message(current, &name, nested);
    }
    for en in &message.enum_type {
        lock_enum(current, &name, en);
    }
}

fn lock_enum(current: &mut Current, scope: &str, en: &prost_types::EnumDescriptorProto) {
    let name = format!("{scope}.{}", en.name());
    for value in &en.value {
        current.entries.insert(
            ("enum".into(), name.clone(), value.number()),
            value.name().to_string(),
        );
    }
    current.reserved.insert(
        ("enum".into(), name),
        en.reserved_range
            .iter()
            // Enum ranges are end-inclusive.
            .map(|r| (r.start(), r.end()))
            .collect(),
    );
}

fn parse_lock(text: &str) -> Result<BTreeMap<LockKey, String>, String> {
    let mut out = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(4, ' ');
        let (Some(kind), Some(ty), Some(number), Some(desc)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("{LOCK_FILE}:{}: malformed line", i + 1));
        };
        let number: i32 = number
            .parse()
            .map_err(|_| format!("{LOCK_FILE}:{}: bad number", i + 1))?;
        out.insert((kind.into(), ty.into(), number), desc.to_string());
    }
    Ok(out)
}

/// The new lock text: every current entry, plus every locked entry whose number is now
/// reserved. Errors name each locked entry that is gone without a reservation or changed.
fn merge_lock(old: &BTreeMap<LockKey, String>, current: &Current) -> Result<String, String> {
    let mut errors = Vec::new();
    let mut lines = BTreeSet::new();
    for ((kind, ty, number), desc) in &current.entries {
        lines.insert(format!("{kind} {ty} {number} {desc}"));
    }
    for (key @ (kind, ty, number), desc) in old {
        let reserved = current
            .reserved
            .get(&(kind.clone(), ty.clone()))
            .is_some_and(|ranges| ranges.iter().any(|(a, b)| a <= number && number <= b));
        match current.entries.get(key) {
            Some(now) if now == desc => {}
            Some(now) => errors.push(format!(
                "{kind} {ty} field {number} was `{desc}` and is now `{now}`: a number is never reused or retyped"
            )),
            None if reserved => {
                lines.insert(format!("{kind} {ty} {number} {desc}"));
            }
            None => errors.push(format!(
                "{kind} {ty} field {number} `{desc}` was removed without `reserved {number};`"
            )),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut text = String::from(
        "# @generated by xtask proto; do not edit. Every message field and enum value ever\n\
         # released, by number. A number here is never reused: remove a field only with\n\
         # `reserved <number>;` in its message.\n",
    );
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current(entries: &[(&str, i32, &str)], reserved: &[(&str, i32, i32)]) -> Current {
        let mut c = Current {
            entries: BTreeMap::new(),
            reserved: BTreeMap::new(),
        };
        for (ty, n, d) in entries {
            c.entries
                .insert(("message".into(), ty.to_string(), *n), d.to_string());
            c.reserved
                .entry(("message".into(), ty.to_string()))
                .or_default();
        }
        for (ty, a, b) in reserved {
            c.reserved
                .entry(("message".into(), ty.to_string()))
                .or_default()
                .push((*a, *b));
        }
        c
    }

    fn lock(entries: &[(&str, i32, &str)]) -> BTreeMap<LockKey, String> {
        entries
            .iter()
            .map(|(ty, n, d)| (("message".into(), ty.to_string(), *n), d.to_string()))
            .collect()
    }

    #[test]
    fn a_removed_field_needs_a_reservation() {
        let old = lock(&[("p.A", 1, "x TYPE_UINT32"), ("p.A", 2, "y TYPE_STRING")]);
        // Field 2 removed with no reservation.
        let err = merge_lock(&old, &current(&[("p.A", 1, "x TYPE_UINT32")], &[])).unwrap_err();
        assert!(err.contains("p.A field 2 `y TYPE_STRING` was removed without `reserved 2;`"));
        // Reserved: the lock keeps it.
        let text = merge_lock(
            &old,
            &current(&[("p.A", 1, "x TYPE_UINT32")], &[("p.A", 2, 2)]),
        )
        .unwrap();
        assert!(text.contains("message p.A 2 y TYPE_STRING\n"));
        // Reused for something else: refused.
        let err = merge_lock(
            &old,
            &current(
                &[("p.A", 1, "x TYPE_UINT32"), ("p.A", 2, "z TYPE_BYTES")],
                &[],
            ),
        )
        .unwrap_err();
        assert!(err.contains("never reused"));
        // New fields join the lock.
        let text = merge_lock(
            &old,
            &current(
                &[
                    ("p.A", 1, "x TYPE_UINT32"),
                    ("p.A", 2, "y TYPE_STRING"),
                    ("p.A", 3, "w TYPE_BOOL"),
                ],
                &[],
            ),
        )
        .unwrap();
        assert!(text.contains("message p.A 3 w TYPE_BOOL\n"));
        assert_eq!(parse_lock(&text).unwrap().len(), 3);
    }

    #[test]
    fn nested_types_are_locked() {
        use prost_types::{
            DescriptorProto, EnumDescriptorProto, EnumValueDescriptorProto, FieldDescriptorProto,
            FileDescriptorProto, FileDescriptorSet,
        };
        let field = |name: &str, number| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            r#type: Some(prost_types::field_descriptor_proto::Type::Uint32 as i32),
            ..Default::default()
        };
        let fds = FileDescriptorSet {
            file: vec![FileDescriptorProto {
                package: Some("p".into()),
                message_type: vec![DescriptorProto {
                    name: Some("A".into()),
                    field: vec![field("x", 1)],
                    nested_type: vec![DescriptorProto {
                        name: Some("Inner".into()),
                        field: vec![field("a", 1)],
                        ..Default::default()
                    }],
                    enum_type: vec![EnumDescriptorProto {
                        name: Some("Kind".into()),
                        value: vec![EnumValueDescriptorProto {
                            name: Some("KIND_UNSPECIFIED".into()),
                            number: Some(0),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        let locked = lock_entries(&fds);
        assert_eq!(
            locked.entries[&("message".into(), "p.A.Inner".into(), 1)],
            "a TYPE_UINT32"
        );
        assert_eq!(
            locked.entries[&("enum".into(), "p.A.Kind".into(), 0)],
            "KIND_UNSPECIFIED"
        );
        // Removing the nested field without a reservation is refused like any other.
        let old: BTreeMap<_, _> = locked.entries.clone();
        let mut without = lock_entries(&fds);
        without
            .entries
            .remove(&("message".into(), "p.A.Inner".into(), 1));
        let err = merge_lock(&old, &without).unwrap_err();
        assert!(err.contains("p.A.Inner field 1"), "{err}");
    }

    #[test]
    fn the_checked_in_wire_code_is_what_the_protos_give() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let outcome = run(&root, true).unwrap();
        assert!(
            outcome.changed.is_empty(),
            "run `cargo run -p xtask -- proto`: {:?} differ",
            outcome.changed
        );
        assert_eq!(outcome.files, 6);
    }

    #[test]
    fn method_paths_are_snake_case_modules() {
        assert_eq!(snake("CreateParty"), "create_party");
        assert_eq!(snake("Accounts"), "accounts");
    }
}
